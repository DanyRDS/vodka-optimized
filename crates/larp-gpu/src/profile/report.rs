use super::*;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const SCHEMA: u32 = 3;
const MAX_FRAMES: usize = 360_000;
const MAX_WINDOWS: usize = 320;
const MAX_LABELS: usize = 16_384;
// Limit disjoint ranges, not raw samples. Adjacent/overlapping ranges merge.
const MAX_INTERVALS: usize = 262_144;
const LONG_MS: f64 = 50.0;

#[derive(Default)]
struct Aggregate {
    count: u64,
    ms: f64,
    max: f64,
}

impl Aggregate {
    fn push(&mut self, ms: f64) {
        self.count += 1;
        self.ms += ms;
        self.max = self.max.max(ms);
    }
}

#[derive(Default)]
struct Queue {
    hz: Option<u64>,
    intervals: BTreeMap<u64, u64>,
    union_truncated: bool,
    label_overflow: u64,
    signature_overflow: u64,
    signatures: BTreeMap<Label, Aggregate>,
    categories: BTreeMap<&'static str, Aggregate>,
    labels: BTreeMap<Label, Aggregate>,
    duration: Aggregate,
    delivered: u64,
    spans_delivered: u64,
}

impl Queue {
    fn add(&mut self, hz: u64, span: GpuSpan) -> bool {
        if hz == 0 || span.start == 0 || span.end < span.start || self.hz.is_some_and(|old| old != hz) {
            return false;
        }
        self.hz = Some(hz);
        let ms = (span.end - span.start) as f64 * 1000.0 / hz as f64;
        self.add_interval(span.start, span.end);
        self.duration.push(ms);
        self.categories.entry(span.label.category).or_default().push(ms);
        if span.label.pipeline.is_some() {
            let mut signature = span.label.clone();
            signature.pipeline = None;
            if self.signatures.len() < MAX_LABELS || self.signatures.contains_key(&signature) {
                self.signatures.entry(signature).or_default().push(ms);
            } else { self.signature_overflow += 1; }
            if self.labels.len() < MAX_LABELS || self.labels.contains_key(&span.label) {
                self.labels.entry(span.label).or_default().push(ms);
            } else { self.label_overflow += 1; }
        }
        true
    }

    fn add_interval(&mut self, mut start: u64, mut end: u64) {
        if self.union_truncated || start == end { return; }
        if let Some((&a, &b)) = self.intervals.range(..=start).next_back() {
            if b >= start {
                self.intervals.remove(&a);
                start = a;
                end = end.max(b);
            }
        }
        while let Some((&a, &b)) = self.intervals.range(start..=end).next() {
            self.intervals.remove(&a);
            end = end.max(b);
        }
        if self.intervals.len() >= MAX_INTERVALS {
            self.union_truncated = true;
            self.intervals.clear();
            return;
        }
        self.intervals.insert(start, end);
    }

    fn union_ms(&mut self) -> Option<f64> {
        let hz = self.hz?;
        if self.union_truncated { return None; }
        let ticks = self.intervals.iter().fold(0u64, |total, (&a, &b)| total.saturating_add(b - a));
        Some(ticks as f64 * 1000.0 / hz as f64)
    }

    fn rank(&self, rt_only: bool) -> Vec<(&Label, &Aggregate)> {
        let mut rows: Vec<_> = self.labels.iter().filter(|(label, _)| !rt_only || label.rt_evidence).collect();
        rows.sort_by(|(a, x), (b, y)| y.ms.total_cmp(&x.ms).then(a.cmp(b)));
        rows.truncate(100);
        rows
    }
}

pub(super) struct Session {
    pub(super) start: Instant,
    id: u64,
    last: Option<(u64, Instant)>,
    frames: Vec<(u64, f64, f64)>,
    windows: Vec<(Window, Memory)>,
    queues: [Queue; 2],
    discarded_frames: u64,
    unavailable_gpu: u64,
}

impl Session {
    pub(super) fn new(id: u64, start: Instant) -> Self {
        Self {
            start, id, last: None, frames: Vec::new(), windows: Vec::new(),
            queues: Default::default(), discarded_frames: 0, unavailable_gpu: 0,
        }
    }

    pub(super) fn has_usable_gpu(&self) -> bool {
        self.queues.iter().any(|queue| queue.duration.count != 0)
    }

    pub(super) fn add(&mut self, event: Event) {
        match event {
            Event::Frame { session, seq, now } if session == self.id => {
                let previous = self.last.replace((seq, now));
                if let Some((before, last)) = previous {
                    if seq == before + 1 && now > last && self.frames.len() < MAX_FRAMES {
                        self.frames.push((seq, (now - self.start).as_secs_f64(), (now - last).as_secs_f64() * 1e3));
                    } else {
                        self.discarded_frames += seq.saturating_sub(before).max(1);
                    }
                }
            }
            Event::Gpu { session, queue, hz, spans, unavailable } if session == self.id => {
                self.unavailable_gpu += unavailable as u64;
                if let Some(q) = self.queues.get_mut(queue) {
                    q.delivered += 1;
                    q.spans_delivered += spans.len() as u64 + unavailable as u64;
                    for span in spans {
                        if !q.add(hz, span) {
                            self.unavailable_gpu += 1;
                        }
                    }
                } else {
                    self.unavailable_gpu += spans.len() as u64;
                }
            }
            Event::Window { session, values } if session == self.id && self.windows.len() < MAX_WINDOWS => {
                if values.now.duration_since(self.start).as_secs_f64() >= values.seconds {
                    let memory = sample_memory(values.present_interval);
                    self.windows.push((values, memory));
                }
            }
            _ => {}
        }
    }

    pub(super) fn save(
        mut self, root: &Path, metadata: &Metadata, options: Options, now: Instant,
        stopped_early: bool, counts: Counters,
    ) -> io::Result<()> {
        let folder = private_folder(root).map_err(|e| io::Error::new(e.kind(), format!("opening the benchmark profile: {e}")))?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let name = format!("{stamp}-{}-{}", std::process::id(), self.id);
        let session = folder.join(name);
        fs::create_dir(&session)?;
        let output = |name| File::create(session.join(name)).map(BufWriter::new);

        let mut file = output("frames.csv")?;
        writeln!(file, "rendered_sequence,elapsed_seconds,frame_time_ms")?;
        for &(seq, seconds, ms) in &self.frames {
            writeln!(file, "{seq},{seconds:.6},{ms:.6}")?;
        }
        file.flush()?;

        let mut passes = output("gpu-passes.csv")?;
        let mut hotspots = output("shader-hotspots.csv")?;
        let mut signatures = output("shader-signatures.csv")?;
        writeln!(signatures, "queue,rank,category,scope,shader_stage_hash_origin,rt_binding_evidence,samples,total_ms,mean_sample_ms,max_sample_ms")?;
        writeln!(passes, "queue,category,samples,total_ms,mean_sample_ms,max_sample_ms")?;
        writeln!(hotspots, "queue,ranking,rank,top20,operation,pipeline_id,shader_stage_hash_origin,rt_binding_evidence,calls,samples,total_ms,mean_sample_ms,max_sample_ms,share_of_measured_queue_percent,dispatch_groups,shader_stage_ms")?;
        let queues = ["direct", "compute"];
        for (name, queue) in queues.into_iter().zip(&self.queues) {
            for (category, stats) in &queue.categories {
                writeln!(passes, "{name},{},{},{:.6},{:.6},{:.6}",
                    csv(category), stats.count, stats.ms, stats.ms / stats.count as f64, stats.max)?;
            }
            let write_rank = |file: &mut BufWriter<File>, group: &str, ranked: Vec<(&Label, &Aggregate)>| -> io::Result<()> {
                for (index, (label, stats)) in ranked.into_iter().enumerate() {
                    let share = if queue.duration.ms > 0.0 {
                        Some(100.0 * stats.ms / queue.duration.ms)
                    } else { None };
                    writeln!(file, "{name},{group},{},{},{},{},{},{},,{},{:.6},{:.6},{:.6},{},,",
                        index + 1, index < 20, csv(label.category), label.pipeline.unwrap_or_default(),
                        csv(label.shaders.as_deref().unwrap_or_default()), label.rt_evidence, stats.count, stats.ms,
                        stats.ms / stats.count as f64, stats.max, float(share, ""))?;
                }
                Ok(())
            };
            write_rank(&mut hotspots, "all", queue.rank(false))?;
            write_rank(&mut hotspots, "rt-binding", queue.rank(true))?;
            let mut ranked: Vec<_> = queue.signatures.iter().collect();
            ranked.sort_by(|(a, x), (b, y)| y.ms.total_cmp(&x.ms).then(a.cmp(b)));
            for (index, (label, stats)) in ranked.into_iter().take(100).enumerate() {
                writeln!(signatures, "{name},{},{},{},{},{},{},{:.6},{:.6},{:.6}", index + 1,
                    csv(label.category), csv(label.scope.unwrap_or("")), csv(label.shaders.as_deref().unwrap_or("")),
                    label.rt_evidence, stats.count, stats.ms, stats.ms / stats.count as f64, stats.max)?;
            }
        }
        passes.flush()?;
        hotspots.flush()?;
        signatures.flush()?;

        let (enabled, lost, mut dispatches) = crate::draw::dispatch_cpu_snapshot();
        let mut dispatch_cpu = output("dispatch-cpu.csv")?;
        writeln!(dispatch_cpu, "kind,phase,shaders,sampled_calls,total_ns,max_ns,failed_calls,enabled,lost_updates")?;
        dispatches.sort_by(|a, b| b.3.total_ns.cmp(&a.3.total_ns));
        if dispatches.is_empty() {
            writeln!(dispatch_cpu, ",,,0,0,0,0,{},{}", u8::from(enabled), lost)?;
        }
        for (kind, phase, shaders, stat) in dispatches {
            writeln!(dispatch_cpu, "{},{},{},{},{},{},{},{},{}", kind,
                phase, csv(&shaders), stat.count, stat.total_ns, stat.max_ns, stat.failed, u8::from(enabled), lost)?;
        }
        dispatch_cpu.flush()?;
        let (hits, misses) = crate::host::root_refresh_stats();
        let mut root_refresh = output("root-refresh.csv")?;
        writeln!(root_refresh, "metric,value")?;
        writeln!(root_refresh, "hits,{hits}\nmisses,{misses}")?;
        root_refresh.flush()?;
        let mut cpu = output("cpu-timing.csv")?;
        let mut memory = output("memory.csv")?;
        let mut rt_memory = output("rt-memory.csv")?;
        writeln!(rt_memory, "elapsed_seconds,metric,value,unit,source")?;
        writeln!(cpu, "elapsed_seconds,window_seconds,rendered_frames,submit_preparation_ms_per_frame,submit_gpu_wait_ms_per_frame,title_upload_bytes,gpu_queued_busy_percent")?;
        writeln!(memory, "elapsed_seconds,metric,pool,value,unit,source")?;
        for (window, sample) in &self.windows {
            let elapsed = (window.now - self.start).as_secs_f64();
            writeln!(cpu, "{elapsed:.6},{:.6},{},{:.6},{:.6},{},{}",
                window.seconds, window.frames, window.prep_ms, window.wait_ms, window.copied_bytes,
                float(window.queued_busy, ""))?;
            let elapsed = (sample.sampled_at - self.start).as_secs_f64();
            for (key, val, unit, source) in [
                ("budget", sample.budget, "bytes", "dxgi_local"),
                ("usage", sample.usage, "bytes", "dxgi_local"),
                ("budget_headroom", sample.budget.zip(sample.usage).map(|(b, u)| b.saturating_sub(u)), "bytes", "dxgi_local"),
                ("budget", sample.shared.map(|(budget, _)| budget), "bytes", "dxgi_nonlocal"),
                ("usage", sample.shared.map(|(_, usage)| usage), "bytes", "dxgi_nonlocal"),
                ("free_in_heaps", Some(sample.free_heaps), "bytes", "internal_account"),
                ("free_in_streamed_heaps", Some(sample.streamed_free), "bytes", "internal_account"),
                ("streaming_pressure", Some(u64::from(sample.pressure)), "level", "internal_account"),
                ("working_set", sample.process_working_set, "bytes", "windows_process"),
            ] {
                writeln!(memory, "{elapsed:.6},{key},,{},{unit},{source}", optional(val, ""))?;
            }
            for &(metric, value, unit) in &sample.rt_memory {
                writeln!(rt_memory, "{elapsed:.6},{metric},{value},{unit},rt_registry")?;
            }
            writeln!(rt_memory, "{elapsed:.6},rt_memory_enabled,{},bool,config", u8::from(sample.rt_sparse.is_some()))?;
            for (class, values) in sample.rt_sparse.into_iter().flat_map(|values| ["positions", "structures"].into_iter().zip(values)) {
                for ((metric, unit), value) in [
                    ("reserved", "bytes"), ("held", "bytes"), ("mapped", "chunks"),
                    ("buffers", "count"), ("whole_fallback_total", "count"), ("refused_total", "count"),
                ].into_iter().zip(values) {
                    writeln!(rt_memory, "{elapsed:.6},{class}_{metric},{value},{unit},sparse_account")?;
                }
            }
            for &(pool, local, pc) in &sample.pools {
                writeln!(memory, "{elapsed:.6},tracked_local,{},{local},bytes,internal_account", csv(pool))?;
                writeln!(memory, "{elapsed:.6},tracked_pc,{},{pc},bytes,internal_account", csv(pool))?;
            }
        }
        cpu.flush()?;
        memory.flush()?;
        rt_memory.flush()?;
        let mut threads = output("cpu-threads.csv")?;
        writeln!(threads, "elapsed_seconds,interval_seconds,thread_id,cpu_ms,percent_of_one_logical_cpu")?;
        for pair in self.windows.windows(2) {
            let (a, b) = (&pair[0].1, &pair[1].1);
            let (Some(before), Some(after)) = (&a.threads, &b.threads) else { continue; };
            let elapsed = (b.sampled_at - a.sampled_at).as_secs_f64();
            if elapsed <= 0.0 { continue; }
            let index: BTreeMap<_, _> = before.iter().map(|t| ((t.id, t.created), t.ticks)).collect();
            for t in after {
                if let Some(&old) = index.get(&(t.id, t.created)) && let Some(delta) = t.ticks.checked_sub(old) {
                    let ms = delta as f64 / 10_000.0;
                    writeln!(threads, "{:.6},{elapsed:.6},{},{ms:.6},{:.6}", (b.sampled_at - self.start).as_secs_f64(), t.id, ms / (elapsed * 10.0))?;
                }
            }
        }
        threads.flush()?;

        let stats = FrameStats::new(self.frames.iter().map(|&(_, _, ms)| ms).collect());
        let vram = self.windows.iter().filter_map(|(_, m)| m.usage).max();
        let peak_process_ram = self.windows.iter().filter_map(|(_, m)| m.process_working_set).max();
        let duration = (now - self.start).as_secs_f64();
        let display = self.windows.iter().rev().find_map(|(w, _)| w.dimensions);
        let gpu_ms = self.queues.each_mut().map(Queue::union_ms);
        let clocks = self.queues.each_ref().map(|q| q.hz);
        let busy = weighted(&self.windows, |w| w.queued_busy);
        let cpu_prep = weighted(&self.windows, |w| Some(w.prep_ms));
        let mut header = output("summary.json")?;
        writeln!(header, "{{")?;
        writeln!(header, "  \"schema_version\": {SCHEMA},")?;
        writeln!(header, "  \"mode\": {},", json(options.mode.name()))?;
        writeln!(header, "  \"upstream_version\": {}, \"build_id\": {}, \"commit_sha\": {},",
            json(metadata.upstream), json(metadata.build), string_or_null(metadata.commit))?;
        writeln!(header, "  \"game_version\": {}, \"console_preset\": {},",
            string_or_null(metadata.game), json(metadata.console))?;
        let adapter = if self.windows.is_empty() { None } else { crate::host::host().and_then(|host| host.profile_adapter()) };
        let (cpu, installed_ram) = machine();
        writeln!(header, "  \"gpu\": {}, \"cpu\": {}, \"installed_ram_bytes\": {}, \"dedicated_vram_bytes\": {},",
            string_or_null(adapter.as_ref().map(|(name, _)| name.as_str())),
            string_or_null(cpu.as_deref()), optional(installed_ram, "null"),
            optional(adapter.map(|(_, bytes)| bytes), "null"))?;
        let driver = if self.windows.is_empty() { None } else {
            crate::host::host().and_then(|host| host.profile_driver_version())
        };
        writeln!(header, "  \"gpu_driver_version\": {}, \"gpu_driver_version_source\": {},",
            string_or_null(driver.as_deref()), string_or_null(driver.as_ref().map(|_| "dxgi_umd")))?;
        writeln!(header, "  \"requested_settings\": {{\"frame_generation\": {}, \"vsync\": {}, \"fps_cap\": {}, \"upscaler\": {}, \"upscaler_scale\": {}, \"dlss_preset\": {}, \"ray_reconstruction\": {}, \"rr_preset\": {}, \"rt\": {}, \"dlss_int8\": {}, \"dlss_int8_frame_generation\": {}, \"performance_flags\": {}}},",
            requested("LARP_FRAME_GENERATION", &["off", "auto", "2x", "3x", "4x"]),
            requested("LARP_VSYNC", &["0", "1", "on", "off", "true", "false"]), rate_requested(),
            requested("LARP_UPSCALER", &["auto", "native", "dlss", "fsr", "xess", "off"]),
            scale_requested(),
            preset_requested("LARP_DLSS_PRESET"),
            requested("LARP_RR", &["0", "1", "on", "off", "true", "false"]),
            preset_requested("LARP_RR_PRESET"),
            requested("LARP_RT", &["hardware", "off"]),
            dlss_int8_requested(),
            requested("LARP_DLSS_INT8_FG", &["0", "1"]),
            flags_json(requested_flags()))?;
        let first = self.windows.first().map(|(_, m)| &m.effective);
        let last = self.windows.last().map(|(_, m)| &m.effective);
        let changes = self.windows.windows(2).filter(|pair| pair[0].1.effective != pair[1].1.effective).count();
        writeln!(header, "  \"effective_settings\": {{\"first\": {}, \"last\": {}, \"sampled_changes\": {changes}}},",
            first.map_or_else(|| "null".into(), Effective::json),
            last.map_or_else(|| "null".into(), Effective::json))?;
        // Only validated, bounded enum values and boolean presence are exported.
        writeln!(header, "  \"diagnostics\": {{\"tracy_build\": {}, \"card_times_requested\": {}, \"thin_trace_requested\": {}}},",
            larp_tracy::ON, env_enabled("LARP_CARD_TIMES"), env_enabled("LARP_THIN_TRACE_MS"))?;
        writeln!(header, "  \"internal_resolution\": {}, \"output_resolution\": {},",
            display.map_or_else(|| "null".into(), |[w,h,_,_]| format!("[{w},{h}]")),
            display.map_or_else(|| "null".into(), |[_,_,w,h]| format!("[{w},{h}]")))?;
        writeln!(header, "  \"duration_seconds\": {duration:.6}, \"warmup_seconds\": {}, \"stopped_early\": {stopped_early},",
            options.warmup.as_secs())?;
        writeln!(header, "  \"rendered_frames_seen\": {}, \"rendered_frame_intervals\": {}, \"generated_frames_reported_by_streamline\": {},",
            counts.rendered, stats.count, optional(counts.generated, "null"))?;
        writeln!(header, "  \"missing_frame_intervals\": {}, \"messages_lost\": {}, \"unavailable_gpu_samples\": {},",
            self.discarded_frames, counts.lost, self.unavailable_gpu)?;
        writeln!(header, "  \"profile_data_incomplete\": {}, \"sampled_gpu_covers_all_work\": false,",
            counts.lost > 0 || counts.failed > 0 || counts.full > 0 || self.unavailable_gpu > 0 ||
            self.queues.iter().any(|q| q.union_truncated || q.label_overflow > 0 || q.signature_overflow > 0) ||
            self.discarded_frames > 0 || stats.count == 0 || (options.mode == Mode::Advanced && (counts.sampled == 0 || counts.sampled != counts.landed || self.queues.iter().all(|q| q.duration.count == 0))))?;
        writeln!(header, "  \"gpu_discarded_selected_recordings\": {{\"reset_or_dropped\": {}, \"folded\": {}, \"empty\": {}, \"synchronous_layer\": {}}},",
            counts.discards[0], counts.discards[1], counts.discards[2], counts.discards[3])?;
        let queue_mode = crate::host::host().map(|_| if crate::queues::one() { "single-direct" } else if crate::queues::async_compute() { "direct-and-compute" } else { "two-direct" });
        writeln!(header, "  \"host_queue_mode\": {}, \"cpu_thread_snapshots\": {},", string_or_null(queue_mode), self.windows.iter().filter(|(_, m)| m.threads.is_some()).count())?;
        let every = (options.mode == Mode::Advanced).then_some(options.every);
        let coverage = (counts.seen != 0).then(|| counts.landed as f64 / counts.seen as f64);
        let advanced = options.mode == Mode::Advanced;
        let usable = self.queues.iter().map(|q| q.duration.count).sum::<u64>();
        let diagnosis = if !advanced { "disabled" }
            else if usable > 0 { "usable_samples" }
            else if counts.sampled == 0 { "no_recordings_selected" }
            else if counts.landed == 0 { "no_timestamp_readbacks_completed" }
            else if self.queues.iter().all(|q| q.delivered == 0) { "no_readbacks_delivered" }
            else { "no_valid_timestamp_spans" };
        writeln!(header, "  \"gpu_sampling\": {{\"sample_one_in\": {}, \"seed\": {}, \"diagnosis\": {}, \"eligible_recordings\": {}, \"selected_recordings\": {}, \"completed_readbacks\": {}, \"completed_fraction_of_eligible\": {}, \"selected_without_completed_readback\": {}, \"full_recordings\": {}, \"query_allocation_failures\": {}, \"queues\": {{",
            optional(every, "null"), string_or_null(advanced.then(|| options.seed.to_string()).as_deref()),
            json(diagnosis), counts.seen, counts.sampled, counts.landed, float(coverage, "null"),
            counts.sampled.saturating_sub(counts.landed), counts.full, counts.failed)?;
        for ((name, observed), collected) in queues.into_iter().zip(&counts.queues).zip(&self.queues) {
            let fraction = (observed.eligible_landed > 0).then(|| observed.selected_landed as f64 / observed.eligible_landed as f64);
            writeln!(header, "    \"{name}\": {{\"eligible_landed\": {}, \"selected_landed\": {}, \"selected_fraction\": {}, \"completed_readbacks\": {}, \"delivered_readbacks\": {}, \"mailbox_lost_readbacks\": {}, \"completed_spans\": {}, \"delivered_spans\": {}, \"usable_spans\": {}}},",
                observed.eligible_landed, observed.selected_landed, float(fraction, "null"),
                observed.completed, collected.delivered, observed.mailbox_lost,
                observed.spans_completed, collected.spans_delivered, collected.duration.count)?;
        }
        writeln!(header, "    \"copy\": null}}}},")?;
        writeln!(header, "  \"gpu_aggregation\": {{\"direct\": {{\"union_truncated\": {}, \"pipeline_overflow_samples\": {}, \"signature_overflow_samples\": {}}}, \"compute\": {{\"union_truncated\": {}, \"pipeline_overflow_samples\": {}, \"signature_overflow_samples\": {}}}}},",
            self.queues[0].union_truncated, self.queues[0].label_overflow, self.queues[0].signature_overflow,
            self.queues[1].union_truncated, self.queues[1].label_overflow, self.queues[1].signature_overflow)?;
        writeln!(header, "  \"gpu_queue_sample_union_ms\": {{\"direct\": {}, \"compute\": {}, \"copy\": null}},",
            float(gpu_ms[0], "null"), float(gpu_ms[1], "null"))?;
        writeln!(header, "  \"gpu_queue_timestamp_hz\": {{\"direct\": {}, \"compute\": {}, \"copy\": null}},",
            optional(clocks[0], "null"), optional(clocks[1], "null"))?;
        writeln!(header, "  \"gpu_queued_busy_percent\": {}, \"cpu_submission_preparation_ms_per_frame\": {}, \"vram_sampled_peak_bytes\": {}, \"process_working_set_sampled_peak_bytes\": {},",
            float(busy, "null"), float(cpu_prep, "null"), optional(vram, "null"), optional(peak_process_ram, "null"))?;
        stats.write(&mut header)?;
        writeln!(header, "}}")?;
        header.flush()?;

        let mut reasons = output("bottlenecks.json")?;
        self.analyze(&mut reasons, &stats, counts.lost == 0 && self.discarded_frames == 0)?;
        reasons.flush()?;
        drop((file, passes, hotspots, signatures, cpu, memory, threads, header, reasons));
        // Publish the completed session by creating a marker. Directory
        // renames can be denied on Windows even in a writable profile.
        File::create_new(session.join("COMPLETE")).map(drop)
    }

    fn analyze(&self, out: &mut impl Write, stats: &FrameStats, frames_complete: bool) -> io::Result<()> {
        let near = self.windows.iter().filter(|(_, m)| {
            m.usage.zip(m.budget).is_some_and(|(usage, budget)| budget > 0 && usage as f64 / budget as f64 >= 0.95)
                && m.pressure > 0
        }).count();
        let median = stats.percentile(0.5).filter(|_| frames_complete && stats.count >= 120 && self.windows.len() >= 3);
        let busy = weighted(&self.windows, |w| w.queued_busy);
        let prep = weighted(&self.windows, |w| Some(w.prep_ms));
        let wait = weighted(&self.windows, |w| Some(w.wait_ms));
        let consistent = median.zip(busy).zip(prep.zip(wait));
        let gpu = consistent.is_some_and(|((ms, busy), (prep, wait))| {
            busy >= 95.0 && prep < ms * 0.25 && wait > ms * 0.25 && near == 0
        });
        let cpu = consistent.is_some_and(|((ms, busy), (prep, wait))| {
            busy <= 75.0 && prep > ms * 0.50 && wait < ms * 0.15 && near == 0
        });
        let cap = std::env::var("LARP_FRAME_RATE").ok().and_then(|value| value.parse::<u32>().ok()).filter(|&n| n > 0);
        let paced = consistent.zip(cap).is_some_and(|(((ms, busy), (prep, _)), cap)| {
            (1000.0 / ms / f64::from(cap) - 1.0).abs() < 0.03 && busy < 80.0 && prep < ms * 0.50
                && stats.percentile(0.95).is_some_and(|p95| p95 < ms * 1.10)
        });
        writeln!(out, "{{\"schema_version\":{SCHEMA},\"findings\":[")?;
        let rows = [
            ("VRAM-bound", if near >= 3 { "low" } else { "insufficient" },
                if near >= 3 { "At least three sampled windows had both near-budget DXGI usage and streaming pressure. Check for a change in frame times when reducing memory demand." }
                else { "No sustained combination of near-budget DXGI usage and streaming pressure was measured." }),
            ("GPU-bound", if gpu { "low" } else { "insufficient" },
                if gpu { "Queues nearly always had work, submission preparation was a small part of a frame, and the CPU spent time waiting for the GPU. Validate with a lower internal resolution." }
                else { "Queued work, CPU preparation and waits do not jointly support this hypothesis." }),
            ("CPU-bound", if cpu { "low" } else { "insufficient" },
                if cpu { "Submission preparation was large while queue occupancy and CPU-side GPU waits were low. Inspect per-thread zones to confirm the critical path." }
                else { "CPU preparation, queue occupancy and waits do not jointly support this hypothesis." }),
            ("frame-rate-limited", if paced { "low" } else { "insufficient" },
                if paced { "The median tracks the requested cap, frame times are clustered and the observed submission cost leaves headroom. Repeat with a different cap to confirm." }
                else { "No confirmed pacing decision or consistent match to the requested cap was observed." }),
            ("shader compilation", "insufficient", "Correlate pipeline and shader zones with long frames in Tracy."),
            ("streaming", "insufficient", "Pressure and copied bytes do not measure the streaming critical path."),
            ("synchronization", "insufficient", "CPU-side waits do not identify a GPU or cross-thread dependency without a timeline."),
            ("CPU contention", "insufficient", "The aggregate report does not measure mutex owners or runnable delay."),
            ("RT-related", "insufficient", "RT-marked queue spans alone cannot establish impact on the frame critical path."),
        ];
        for (index, (kind, confidence, explanation)) in rows.into_iter().enumerate() {
            let comma = if index == 0 { "" } else { "," };
            writeln!(out, "{comma}{{\"kind\":{},\"confidence\":{},\"explanation\":{}}}",
                json(kind), json(confidence), json(explanation))?;
        }
        writeln!(out, "]}}")
    }
}

fn weighted(windows: &[(Window, Memory)], sample: impl Fn(&Window) -> Option<f64>) -> Option<f64> {
    let (total, weight) = windows.iter().filter_map(|(window, _)| sample(window).map(|v| (v, window.frames as f64)))
        .fold((0.0, 0.0), |(sum, weight), (value, n)| (sum + value * n, weight + n));
    (weight > 0.0).then(|| total / weight)
}

struct FrameStats {
    count: usize,
    sorted: Vec<f64>,
}

impl FrameStats {
    fn new(mut samples: Vec<f64>) -> Self {
        samples.retain(|ms| ms.is_finite() && *ms > 0.0);
        samples.sort_by(f64::total_cmp);
        Self { count: samples.len(), sorted: samples }
    }

    fn percentile(&self, p: f64) -> Option<f64> {
        if self.count == 0 { return None; }
        let rank = p * (self.count - 1) as f64;
        let lower = rank.floor() as usize;
        let upper = rank.ceil() as usize;
        Some(self.sorted[lower] + (rank - lower as f64) * (self.sorted[upper] - self.sorted[lower]))
    }

    fn low(&self, fraction: f64) -> Option<f64> {
        if self.count == 0 { return None; }
        let count = (self.count as f64 * fraction).ceil() as usize;
        let worst = &self.sorted[self.count - count..];
        Some(1000.0 * count as f64 / worst.iter().sum::<f64>())
    }

    fn write(&self, file: &mut impl Write) -> io::Result<()> {
        let mean = (self.count > 0).then(|| self.sorted.iter().sum::<f64>() / self.count as f64);
        let median = self.percentile(0.5);
        writeln!(file, "  \"frames\": {{")?;
        for (label, value) in [
            ("average_rendered_fps", mean.map(|ms| 1000.0 / ms)),
            ("median_fps", median.map(|ms| 1000.0 / ms)),
            ("one_percent_low_fps", self.low(0.01)),
            ("point_one_percent_low_fps", self.low(0.001)),
            ("average_ms", mean), ("median_ms", median), ("p95_ms", self.percentile(0.95)),
            ("p99_ms", self.percentile(0.99)), ("p999_ms", self.percentile(0.999)),
            ("max_ms", self.sorted.last().copied()),
        ] {
            writeln!(file, "    \"{label}\": {},", float(value, "null"))?;
        }
        writeln!(file, "    \"long_frames_over_50ms\": {}", self.sorted.iter().filter(|&&ms| ms > LONG_MS).count())?;
        writeln!(file, "  }}")
    }
}

fn private_folder(root: &Path) -> io::Result<PathBuf> {
    let allowed = root.file_name().and_then(|s| s.to_str()).is_some_and(|name| {
        matches!(name, "app.danyrds.vodka.optimized" | "vodka-optimized-state" | "vodka-optimized")
    });
    if !allowed || !root.is_absolute() {
        return Err(io::Error::other("invalid Optimized profile"));
    }
    let target = root.join("benchmarks");
    // Only the Optimized profile and its output tree must be unlinked.
    // Windows manages the ancestors of LocalAppData and may restrict access.
    for path in [root, target.as_path()] {
        let info = match fs::symlink_metadata(path) {
            Ok(info) => info,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        #[cfg(windows)]
        let reparse = {
            use std::os::windows::fs::MetadataExt;
            info.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let reparse = false;
        if !info.is_dir() || info.is_symlink() || reparse {
            return Err(io::Error::other("linked or invalid benchmark directory"));
        }
    }
    fs::create_dir_all(&target)?;
    Ok(target)
}

fn optional(n: Option<u64>, missing: &str) -> String {
    n.map_or_else(|| missing.to_owned(), |value| value.to_string())
}

fn float(n: Option<f64>, missing: &str) -> String {
    n.filter(|x| x.is_finite()).map_or_else(|| missing.to_owned(), |value| format!("{value:.6}"))
}

fn json(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn string_or_null(s: Option<&str>) -> String {
    s.map_or_else(|| "null".into(), json)
}

fn csv(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

#[derive(PartialEq)]
pub(super) struct Effective {
    upscaler: Option<(&'static str, f32, Option<u32>)>,
    rr: Option<bool>,
    rr_preset: Option<u64>,
    texture_drop: u32,
    texture_hooked: bool,
    population: Option<[f32; 5]>,
    int8_proxy: Option<(&'static str, &'static str, bool)>,
    fg: Option<(&'static str, Option<u32>)>,
    rt: Option<&'static str>,
    interval_us: Option<u64>,
    sync_interval: Option<u32>,
    flags: Vec<(&'static str, Flag)>,
}

impl Effective {
    pub(super) fn sample(sync_interval: Option<u32>) -> Self {
        let fg = crate::xefg::status().map(|(_, each)| ("XeSS FG", Some(each)))
            .or_else(|| crate::dlssfg::running().map(|generator| {
                let extra = crate::dlssfg::generated_each();
                (generator.name(), (extra > 0).then_some(extra.saturating_add(1)))
            }));
        let rr = crate::rr::profile_taken();
        Self {
            upscaler: crate::dlss::profile_taken(), rr, fg, rt: crate::rt::profile_mode(),
            rr_preset: rr.filter(|on| *on).map(|_| u64::from(crate::rr::preset())),
            texture_drop: crate::cardmem::texture_drop(),
            texture_hooked: crate::cardmem::texture_drop_status().is_empty(),
            population: RUNTIME.get().map(|runtime| (runtime.population)()),
            int8_proxy: crate::streamline::profile_int8(),
            interval_us: crate::frame::profile_interval_us(), sync_interval,
            flags: effective_flags(),
        }
    }

    fn json(&self) -> String {
        let (upscaler, scale, preset) = self.upscaler.map_or((None, None, None), |(name, scale, preset)| {
            (Some(name), Some(f64::from(scale)), preset.map(u64::from))
        });
        let (fg, multiplier) = self.fg.unzip();
        let population = self.population.map_or_else(|| "null".into(), |[crowd, traffic, ec, et, cap]| {
            format!("{{\"crowd_requested\":{},\"traffic_requested\":{},\"crowd_effective\":{},\"traffic_effective\":{},\"crowd_cap_effective\":{}}}",
                float(Some(f64::from(crowd)), "null"), float(Some(f64::from(traffic)), "null"), float(Some(f64::from(ec)), "null"), float(Some(f64::from(et)), "null"), float(Some(f64::from(cap)), "null"))
        });
        let hz = self.interval_us.filter(|&interval| interval > 0).map(|interval| 1_000_000.0 / interval as f64);
        let int8 = self.int8_proxy.map_or_else(|| "null".to_owned(), |(sr, rr, fg)| {
            format!("{{\"sr_mode\":{},\"rr_mode\":{},\"frame_generation_configured\":{fg}}}", json(sr), json(rr))
        });
        format!("{{\"upscaler\":{},\"render_scale\":{},\"dlss_configured_preset\":{},\"ray_reconstruction_last_evaluation\":{},\"rr_configured_preset\":{},\"frame_generation\":{},\"fg_multiplier\":{},\"rt\":{},\"fps_cap_hz\":{},\"frame_interval_us\":{},\"present_sync_interval\":{},\"dlss_int8_proxy\":{},\"texture_drop_levels\":{},\"texture_hooked\":{},\"population\":{},\"performance_flags\":{}}}",
            string_or_null(upscaler), float(scale, "null"), optional(preset, "null"),
            bool_or_null(self.rr), optional(self.rr_preset, "null"), string_or_null(fg),
            optional(multiplier.flatten().map(u64::from), "null"), string_or_null(self.rt),
            float(hz, "null"), optional(self.interval_us, "null"), optional(self.sync_interval.map(u64::from), "null"),
            int8, self.texture_drop, self.texture_hooked, population, flags_json(self.flags.iter().copied()))
    }
}

fn dlss_int8_requested() -> String {
    let Some(value) = std::env::var("LARP_DLSS_INT8").ok() else { return "null".into() };
    match crate::streamline::dlss_int8_modes(&value) {
        Ok(None) => json("off"),
        Ok(Some((mode, _))) => json(mode),
        Err(()) => "null".into(),
    }
}

fn bool_or_null(state: Option<bool>) -> &'static str {
    match state {
        Some(true) => "true",
        Some(false) => "false",
        None => "null",
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Flag {
    Bool(Option<bool>),
    Number(Option<u64>),
    Mode(Option<&'static str>),
}

const EXTRA_FLAGS: [&str; 7] = [
    "LARP_RECORD_PRIORITY",
    "LARP_TEXTURE_AT_CACHE",
    "LARP_RT_FAST_TRACE",
    "LARP_TEX_BLOCK_MB",
    "LARP_SEND_AS_PREPARED",
    "LARP_SEND_AS_PREPARED_PARTS",
    "LARP_SEND_AS_PREPARED_MIN_WEIGHT",
];

fn requested_extra_flag(key: &str, raw: Option<&str>) -> Flag {
    let raw = raw.map(str::trim);
    match key {
        "LARP_RECORD_PRIORITY" | "LARP_TEXTURE_AT_CACHE" => Flag::Bool(raw.map(|value| {
            value == "1" || value.eq_ignore_ascii_case("on") || value.eq_ignore_ascii_case("true")
        })),
        "LARP_RT_FAST_TRACE" => Flag::Mode(raw.map(|value| match value {
            "0" | "off" => "off",
            "all" | "blas" => "all",
            _ => "top",
        })),
        "LARP_SEND_AS_PREPARED" => Flag::Mode(raw.map(|value| match value.to_ascii_lowercase().as_str() {
            "0" | "off" => "off",
            "report" => "report",
            _ => "live",
        })),
        _ => {
            let number = raw.and_then(|value| value.parse::<u64>().ok());
            Flag::Number(if key == "LARP_TEX_BLOCK_MB" {
                number.filter(|mb| (8..=256).contains(mb))
            } else {
                number
            })
        }
    }
}

fn boolean_flags() -> impl Iterator<Item = (&'static str, Option<bool>)> {
    crate::perf_flags::profile_flags().into_iter()
        .chain(crate::draw::profile_flags())
        .chain(crate::host::profile_flags())
}

fn requested_flags() -> impl Iterator<Item = (&'static str, Flag)> {
    boolean_flags().map(|(key, _)| {
        let value = std::env::var(key).ok();
        (key, Flag::Bool(value.map(|v| {
            let v = v.trim().to_ascii_lowercase();
            !matches!(v.as_str(), "0" | "off")
                && !(v == "false" && !crate::perf_flags::profile_flags().iter().any(|&(name, _)| name == key))
        })))
    }).chain(EXTRA_FLAGS.into_iter().map(|key| {
        (key, requested_extra_flag(key, std::env::var(key).ok().as_deref()))
    }))
}

fn effective_flags() -> Vec<(&'static str, Flag)> {
    let (send, parts, weight) = crate::host::sendprep::profile_settings();
    let values = [
        Flag::Bool(observed_recording_priority()),
        Flag::Bool(crate::resource::profile_texture_at_cache()),
        Flag::Mode(crate::rt::profile_fast_trace()),
        Flag::Number(crate::texheap::profile_block_mb()),
        Flag::Mode(send),
        Flag::Number(parts),
        Flag::Number(weight),
    ];
    boolean_flags().map(|(key, state)| (key, Flag::Bool(state)))
        .chain(EXTRA_FLAGS.into_iter().zip(values)).collect()
}

fn flags_json(flags: impl IntoIterator<Item = (&'static str, Flag)>) -> String {
    let entries: Vec<_> = flags.into_iter().map(|(key, flag)| {
        let value = match flag {
            Flag::Bool(state) => bool_or_null(state).to_owned(),
            Flag::Number(value) => optional(value, "null"),
            Flag::Mode(mode) => string_or_null(mode),
        };
        format!("{}:{}", json(key), value)
    }).collect();
    format!("{{{}}}", entries.join(","))
}

fn scale_requested() -> String {
    let raw = std::env::var("LARP_UPSCALER_SCALE").ok();
    if let Some(scale) = raw.as_deref().and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|&scale| (0.0..=2.0).contains(&scale) && scale > 0.0)
    {
        return float(Some(scale), "null");
    }
    requested("LARP_UPSCALER_SCALE", &["quality", "balanced", "performance", "ultra-performance", "native", "dlaa"])
}

fn preset_requested(key: &str) -> String {
    let value = std::env::var(key).unwrap_or_default().trim().to_ascii_uppercase();
    if value == "DEFAULT" || (value.len() == 1 && value.bytes().all(|b| b.is_ascii_uppercase()))
        || value.parse::<u32>().is_ok() {
        json(&value)
    } else {
        "null".into()
    }
}

fn requested(key: &str, allowed: &[&str]) -> String {
    std::env::var(key).ok().and_then(|value| {
        let value = value.trim().to_ascii_lowercase();
        allowed.contains(&value.as_str()).then(|| json(&value))
    })
        .unwrap_or_else(|| "null".into())
}

fn rate_requested() -> String {
    optional(std::env::var("LARP_FRAME_RATE").ok().and_then(|value| value.parse::<u64>().ok()), "null")
}

fn machine() -> (Option<String>, Option<u64>) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: this reads the machine's memory totals into the stated structure.
    let ram = unsafe {
        let mut info: MEMORYSTATUSEX = std::mem::zeroed();
        info.dwLength = std::mem::size_of_val(&info) as u32;
        (GlobalMemoryStatusEx(&mut info) != 0).then_some(info.ullTotalPhys)
    };
    #[cfg(target_arch = "x86_64")]
    let cpu = {
        use std::arch::x86_64::__cpuid;
        if __cpuid(0x8000_0000).eax >= 0x8000_0004 {
            let mut bytes = Vec::with_capacity(48);
            for leaf in 0x8000_0002..=0x8000_0004 {
                let id = __cpuid(leaf);
                for part in [id.eax, id.ebx, id.ecx, id.edx] {
                    bytes.extend(part.to_le_bytes());
                }
            }
            let brand = String::from_utf8_lossy(&bytes);
            let name = brand.trim_matches(|c: char| c == '\0' || c.is_whitespace());
            (!name.is_empty()).then(|| name.to_owned())
        } else { None }
    };
    #[cfg(not(target_arch = "x86_64"))]
    let cpu = None;
    (cpu, ram)
}

fn env_enabled(name: &str) -> bool {
    std::env::var(name).ok().is_some_and(|v| !v.is_empty() && v != "0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lows_average_the_slowest_intervals_and_are_not_inverse_p99() {
        let mut input = vec![10.0; 98];
        input.extend([25.0, 100.0]);
        let stats = FrameStats::new(input);
        assert_eq!(stats.percentile(0.5), Some(10.0));
        assert_eq!(stats.low(0.01), Some(10.0));
        assert_eq!(stats.low(0.001), Some(10.0));
        assert!(stats.percentile(0.99).unwrap() < 30.0);
        assert_eq!(FrameStats::new(vec![]).low(0.01), None);
    }

    #[test]
    fn low_fps_averages_ceil_count_of_slowest_intervals() {
        for (count, one_percent_ms, tenth_percent_ms) in [
            (101, 150.0, 90.0),
            (1000, 280.0, 90.0),
            (1001, 290.0, 150.0),
            (2001, 390.0, 200.0),
        ] {
            let mut samples = vec![10.0; count - 4];
            samples.extend([90.0, 60.0, 50.0, 20.0]);
            let stats = FrameStats::new(samples);
            let one = (count as f64 / 100.0).ceil();
            let tenth = (count as f64 / 1000.0).ceil();
            assert_eq!(stats.low(0.01), Some(1000.0 * one / one_percent_ms), "{count} intervals");
            assert_eq!(stats.low(0.001), Some(1000.0 * tenth / tenth_percent_ms), "{count} intervals");
        }
    }

    #[test]
    fn performance_flags_keep_boolean_enum_and_numeric_semantics() {
        let flags = [
            ("LARP_RECORD_PRIORITY", Some("false")),
            ("LARP_TEXTURE_AT_CACHE", Some(" TRUE ")),
            ("LARP_RT_FAST_TRACE", Some("blas")),
            ("LARP_TEX_BLOCK_MB", Some("257")),
            ("LARP_SEND_AS_PREPARED", Some("REPORT")),
            ("LARP_SEND_AS_PREPARED_PARTS", Some("5")),
            ("LARP_SEND_AS_PREPARED_MIN_WEIGHT", Some("1024")),
        ];
        let output = flags_json(flags.map(|(key, raw)| (key, requested_extra_flag(key, raw))));
        assert_eq!(output, concat!("{\"LARP_RECORD_PRIORITY\":false,",
            "\"LARP_TEXTURE_AT_CACHE\":true,\"LARP_RT_FAST_TRACE\":\"all\",",
            "\"LARP_TEX_BLOCK_MB\":null,\"LARP_SEND_AS_PREPARED\":\"report\",",
            "\"LARP_SEND_AS_PREPARED_PARTS\":5,\"LARP_SEND_AS_PREPARED_MIN_WEIGHT\":1024}"));
    }

    fn span(start: u64, end: u64, id: u64) -> GpuSpan {
        GpuSpan { start, end, label: Label { pipeline: Some(id), ..Label::own("compute pipeline") } }
    }

    #[test]
    fn queue_union_deduplicates_overlaps_without_adding_other_queue_time() {
        let mut direct = Queue::default();
        let mut compute = Queue::default();
        assert!(direct.add(1000, span(10, 40, 1)));
        assert!(direct.add(1000, span(25, 50, 2)));
        assert!(compute.add(2000, span(20, 80, 1)));
        assert_eq!(direct.union_ms(), Some(40.0));
        assert_eq!(compute.union_ms(), Some(30.0));
        assert!(!direct.add(0, span(50, 60, 3)));
        assert!(!direct.add(1000, span(60, 50, 3)));
        assert_eq!(direct.rank(false)[0].0.pipeline, Some(1));
    }

    #[test]
    fn millions_of_adjacent_samples_keep_exact_union_and_out_of_order_merges() {
        let mut queue = Queue::default();
        for i in 0..3_900_000u64 {
            assert!(queue.add(1000, span(i + 10, i + 11, 1)));
        }
        assert_eq!(queue.intervals.len(), 1);
        assert_eq!(queue.union_ms(), Some(3_900_000.0));
        queue.add(1000, span(1, 5, 1));
        queue.add(1000, span(5, 10, 1));
        assert_eq!(queue.intervals.len(), 1);
        assert_eq!(queue.union_ms(), Some(3_900_009.0));
        assert!(!queue.union_truncated);
    }

    #[test]
    fn missed_frames_and_previous_sessions_cannot_create_long_frame_samples() {
        let start = Instant::now();
        let mut session = Session::new(3, start);
        for (id, seq, ms) in [(3, 1, 10), (3, 3, 120), (2, 1, 125), (3, 4, 135)] {
            session.add(Event::Frame { session: id, seq, now: start + Duration::from_millis(ms) });
        }
        assert_eq!(session.frames.len(), 1);
        assert_eq!(session.frames[0].2, 15.0);
        assert_eq!(session.discarded_frames, 2);
    }

    #[test]
    fn bounds_queue_cardinality_and_mailbox_storage() {
        let mut queue = Queue::default();
        for id in 0..MAX_LABELS as u64 {
            assert!(queue.add(1000, span(10, 20, id)));
        }
        assert!(queue.add(1000, span(10, 20, u64::MAX)));
        assert_eq!(queue.label_overflow, 1);
        assert_eq!(queue.duration.count, MAX_LABELS as u64 + 1);
        assert_eq!(queue.labels.len(), MAX_LABELS);
        assert_eq!(queue.rank(false).len(), 100);
        let (tx, _rx) = mpsc::sync_channel(1);
        assert!(tx.try_send(Event::Wake).is_ok());
        assert!(matches!(tx.try_send(Event::Wake), Err(mpsc::TrySendError::Full(_))));
    }

    #[test]
    fn empty_early_stop_exports_versioned_missing_values_and_csv_headers() {
        let suffix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let temp = std::env::temp_dir().join(format!("vodka-profiler-test-{}-{suffix}", std::process::id()));
        let root = temp.join("app.danyrds.vodka.optimized");
        let start = Instant::now();
        let options = Options {
            mode: Mode::Advanced, duration: Duration::from_secs(30), warmup: Duration::ZERO, every: 4, seed: 42,
        };
        let build = Metadata { recording_priority: || None, population: || [1.0; 5], upstream: "0.7.1", build: "test", commit: None, game: None, console: "series-x" };
        Session::new(1, start).save(&root, &build, options, start, true, Counters::default()).unwrap();
        let folder = fs::read_dir(root.join("benchmarks")).unwrap().next().unwrap().unwrap().path();
        let summary = fs::read_to_string(folder.join("summary.json")).unwrap();
        assert!(summary.contains("\"schema_version\": 3"));
        assert!(summary.contains("\"stopped_early\": true"));
        assert!(summary.contains("\"profile_data_incomplete\": true"));
        assert!(summary.contains("\"average_rendered_fps\": null"));
        // Windows supplies installed RAM even though no process sample was taken.
        let installed = machine().1.expect("Windows installed memory");
        assert!(summary.contains(&format!("\"installed_ram_bytes\": {installed},")));
        assert!(summary.contains("\"process_working_set_sampled_peak_bytes\": null"));
        assert!(summary.contains("\"copy\": null"));
        assert!(summary.contains("\"seed\": \"42\""));
        assert!(summary.contains("\"diagnosis\": \"no_recordings_selected\""));
        assert_eq!(fs::read_to_string(folder.join("frames.csv")).unwrap().trim(),
            "rendered_sequence,elapsed_seconds,frame_time_ms");
        assert!(folder.join("COMPLETE").is_file());
        assert!(folder.join("bottlenecks.json").is_file());
        assert!(folder.join("shader-hotspots.csv").is_file());
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn escaping_and_profile_path_rejection() {
        assert_eq!(json("quote\" and\n\\path"), "\"quote\\\" and\\u000a\\\\path\"");
        assert_eq!(csv("value,\""), "\"value,\"\"\"");
        assert!(private_folder(Path::new("app.skuza.vodka")).is_err());
        assert!(private_folder(&std::env::temp_dir().join("larp")).is_err());
    }
}
