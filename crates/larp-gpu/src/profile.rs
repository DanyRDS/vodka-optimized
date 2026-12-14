//! Opt-in benchmark collection. The render and flight threads only offer
//! bounded messages; the worker owns the session, aggregation and disk I/O.

mod report;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode { Off, Standard, Advanced }

impl Mode {
    pub fn from_env() -> Self {
        match std::env::var("LARP_PROFILE").as_deref() {
            Ok("standard") => Self::Standard,
            Ok("advanced") => Self::Advanced,
            _ => Self::Off,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Standard => "standard",
            Self::Advanced => "advanced",
        }
    }
}

pub struct Metadata {
    pub recording_priority: fn() -> Option<bool>,
    pub upstream: &'static str,
    pub build: &'static str,
    pub commit: Option<&'static str>,
    pub game: Option<&'static str>,
    pub console: &'static str,
}

struct Runtime {
    recording_priority: fn() -> Option<bool>,
    mode: Mode,
    sender: SyncSender<Event>,
    key: i32,
    // A key release (or lost focus) rearms the edge.
    down: AtomicBool,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static PHASE: AtomicU8 = AtomicU8::new(0);
static TOGGLE: AtomicBool = AtomicBool::new(false);
static ACTIVE: Mutex<Option<Arc<Capture>>> = Mutex::new(None);
static RECORDING: AtomicBool = AtomicBool::new(false);
static HEAPS: AtomicUsize = AtomicUsize::new(0);
const MAX_HEAPS: usize = 256;
const MAILBOX: usize = 256;

#[derive(Clone, Copy)]
struct Options {
    mode: Mode,
    duration: Duration,
    warmup: Duration,
    every: u64,
    seed: u64,
}

fn number(key: &str, default: u64, min: u64, max: u64) -> u64 {
    std::env::var(key).ok().and_then(|s| s.parse::<u64>().ok())
        .filter(|v| (min..=max).contains(v)).unwrap_or(default)
}

pub fn configure(mode: Mode, profile: PathBuf, metadata: Metadata) {
    if mode == Mode::Off || RUNTIME.get().is_some() {
        return;
    }
    let options = Options {
        mode,
        duration: Duration::from_secs(number("LARP_PROFILE_SECONDS", 60, 1, 300)),
        warmup: Duration::from_secs(number("LARP_PROFILE_WARMUP", 5, 0, 60)),
        every: number("LARP_PROFILE_SAMPLE_EVERY", 4, 1, 128),
        seed: number("LARP_PROFILE_SEED", 0x56_4f_44_4b_41, 0, u64::MAX),
    };
    let key = 0x70 + number("LARP_PROFILE_KEY", 11, 1, 12) as i32 - 1;
    let (sender, receiver) = mpsc::sync_channel(MAILBOX);
    let recording_priority = metadata.recording_priority;
    let worker = std::thread::Builder::new().name("vodka-profile-export".into())
        .spawn(move || worker(receiver, profile, metadata, options));
    if let Err(error) = worker {
        tracing::warn!("performance profiler could not start: {error}");
        return;
    }
    let _ = RUNTIME.set(Runtime { mode, sender, key, recording_priority, down: AtomicBool::new(false) });
}

#[inline]
pub(crate) fn advanced() -> bool {
    RUNTIME.get().is_some_and(|profile| profile.mode == Mode::Advanced)
}

pub(crate) fn status() -> Option<&'static str> {
    RUNTIME.get()?;
    Some(match PHASE.load(Relaxed) {
        1 => "Warming up",
        2 => "Recording",
        3 => "Saving",
        4 => "Saved",
        5 => "Save failed",
        6 => "Saved without GPU samples",
        _ => "Ready",
    })
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
}

pub(crate) fn frame(now: Instant, foreground: impl FnOnce() -> bool) {
    let Some(runtime) = RUNTIME.get() else { return };
    // SAFETY: queries global keyboard state without consuming the key.
    let pressed = |key| unsafe { GetAsyncKeyState(key) } < 0;
    let down = pressed(0x11) && pressed(0x10) && pressed(runtime.key) && foreground();
    if down && !runtime.down.swap(down, Relaxed) {
        TOGGLE.store(true, Relaxed);
        let _ = runtime.sender.try_send(Event::Wake);
    } else if !down {
        runtime.down.store(false, Relaxed);
    }
    if let Some(capture) = current_at(now) {
        let _ = capture.update(|c| {
            let seq = c.rendered;
            c.rendered += 1;
            if !offer(Event::Frame { session: capture.id, seq, now }) {
                c.lost += 1;
            }
        });
    }
}

pub(crate) fn generated(count: u64) {
    if !recording() { return; }
    if let Some(capture) = current_at(Instant::now()) {
        let _ = capture.update(|c| *c.generated.get_or_insert(0) += count);
    }
}

pub(crate) fn present_interval(interval: u32) {
    if !recording() { return; }
    if let Some(capture) = current_at(Instant::now()) {
        let _ = capture.update(|c| c.present_interval = Some(interval));
    }
}

pub(crate) fn recording() -> bool {
    RECORDING.load(Acquire)
}

pub(crate) fn gpu_session() -> bool {
    advanced() && recording()
}

fn current_at(at: Instant) -> Option<Arc<Capture>> {
    if !recording() {
        return None;
    }
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|capture| at >= capture.started).cloned()
}

fn sample(seed: u64, sequence: u64, every: u64) -> bool {
    // SplitMix64's counter mixer avoids phase-lock with periodic workloads.
    let mut x = seed.wrapping_add(sequence.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (x ^ (x >> 31)) % every == 0
}

pub(crate) struct Selection {
    capture: Arc<Capture>,
    pub(crate) selected: bool,
}

pub(crate) fn select_list() -> Option<Selection> {
    if !advanced() {
        return None;
    }
    select_recording()
}

fn select_recording() -> Option<Selection> {
    let capture = current_at(Instant::now())?;
    let selected = capture.update(|c| {
        let selected = sample(capture.seed, c.seen, capture.every);
        c.seen += 1;
        c.sampled += u64::from(selected);
        selected
    })?;
    Some(Selection { capture, selected })
}

impl Selection {
    pub(crate) fn missed_query(&self) {
        let _ = self.capture.update(|c| c.failed += 1);
    }

    pub(crate) fn full_mark(&self) {
        let _ = self.capture.update(|c| c.full += 1);
    }

    pub(crate) fn landed(
        self, queue: usize, read: impl FnOnce() -> Option<(u64, Vec<GpuSpan>, usize)>,
    ) {
        // Readback construction runs outside the short session accounting lock.
        let data = if self.selected && self.capture.open.load(Acquire) { read() } else { None };
        let _ = self.capture.update(|c| {
            let Some(coverage) = c.queues.get_mut(queue) else { return };
            coverage.eligible_landed += 1;
            coverage.selected_landed += u64::from(self.selected);
            if let Some((hz, spans, unavailable)) = data {
                coverage.completed += 1;
                coverage.spans_completed += spans.len() as u64 + unavailable as u64;
                c.landed += 1;
                if !offer(Event::Gpu { session: self.capture.id, queue, hz, spans, unavailable }) {
                    coverage.mailbox_lost += 1;
                    c.lost += 1;
                }
            }
        });
    }
}

pub(crate) struct QuerySlot;

impl QuerySlot {
    pub(crate) fn take() -> Option<Self> {
        HEAPS.fetch_update(Relaxed, Relaxed, |count| (count < MAX_HEAPS).then_some(count + 1)).ok()?;
        Some(Self)
    }
}

impl Drop for QuerySlot {
    fn drop(&mut self) { HEAPS.fetch_sub(1, Relaxed); }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Label {
    pub(crate) category: &'static str,
    pub(crate) pipeline: Option<u64>,
    pub(crate) shaders: Option<std::sync::Arc<str>>,
    pub(crate) rt_evidence: bool,
}

impl Label {
    pub(crate) const fn own(name: &'static str) -> Self {
        Self { category: name, pipeline: None, shaders: None, rt_evidence: false }
    }

    pub(crate) fn pipeline(pipeline: &crate::pipeline::host::HostPipeline) -> Self {
        use std::sync::Arc;
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = *pipeline.profile_id.get_or_init(|| NEXT.fetch_add(1, Relaxed));
        let shaders = pipeline.profile_shaders.get_or_init(|| {
            let stages = pipeline.stages.iter().take(8).map(|stage| {
                let hash = &stage.shader.hash;
                let hash = if hash.len() <= 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    hash.as_str()
                } else {
                    "unknown"
                };
                let origin = if stage.profile_replaced { "replacement" } else { "original" };
                format!("{}:{hash}:{origin}", stage.shader.stage)
            }).collect::<Vec<_>>();
            Arc::<str>::from(stages.join(" "))
        });
        Self {
            category: if pipeline.compute { "compute pipeline" } else if pipeline.mesh { "mesh pipeline" } else { "raster pipeline" },
            pipeline: Some(id),
            shaders: Some(shaders.clone()),
            rt_evidence: pipeline.stages.iter().any(|s| s.walks_listed || s.heap_structures),
        }
    }
}

pub(crate) struct GpuSpan {
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) label: Label,
}

pub(crate) struct Window {
    pub(crate) now: Instant,
    pub(crate) seconds: f64,
    pub(crate) frames: u64,
    pub(crate) prep_ms: f64,
    pub(crate) wait_ms: f64,
    pub(crate) copied_bytes: u64,
    pub(crate) queued_busy: Option<f64>,
    pub(crate) dimensions: Option<[u32; 4]>,
    pub(crate) present_interval: Option<u32>,
}

struct Memory {
    sampled_at: Instant,
    effective: report::Effective,
    shared: Option<(u64, u64)>,
    budget: Option<u64>,
    usage: Option<u64>,
    free_heaps: u64,
    streamed_free: u64,
    pressure: u32,
    pools: Vec<(&'static str, u64, u64)>,
    process_working_set: Option<u64>,
}

fn working_set() -> Option<u64> {
    use windows_sys::Win32::System::{ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS}, Threading::GetCurrentProcess};
    // SAFETY: output points to a valid counters struct; this reads our own process.
    unsafe {
        let mut info: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        info.cb = std::mem::size_of_val(&info) as u32;
        let size = info.cb;
        (K32GetProcessMemoryInfo(GetCurrentProcess(), &mut info, size) != 0)
            .then_some(info.WorkingSetSize as u64)
    }
}

pub(crate) fn window(mut values: Window) {
    if let Some(capture) = current_at(values.now) {
        let _ = capture.update(|c| {
            values.present_interval = c.present_interval;
            if !offer(Event::Window { session: capture.id, values }) {
                c.lost += 1;
            }
        });
    }
}

fn observed_recording_priority() -> Option<bool> {
    (RUNTIME.get()?.recording_priority)()
}

fn sample_memory(present_interval: Option<u32>) -> Memory {
    let sampled_at = Instant::now();
    let [local, shared] = crate::host::host().map_or([None, None], |host| host.profile_video_memory());
    let account = crate::hostmem::now();
    Memory {
        sampled_at,
        effective: report::Effective::sample(present_interval),
        shared,
        budget: local.map(|(budget, _)| budget),
        usage: local.map(|(_, usage)| usage),
        free_heaps: account.free[0],
        streamed_free: account.streamed_free,
        pressure: crate::cardmem::pressure_level(),
        pools: crate::hostmem::POOLS.iter().zip(account.pools)
            .map(|(pool, [local, nonlocal])| (pool.name(), local, nonlocal)).collect(),
        process_working_set: working_set(),
    }
}

enum Event {
    Wake,
    Frame { session: u64, seq: u64, now: Instant },
    Gpu { session: u64, queue: usize, hz: u64, spans: Vec<GpuSpan>, unavailable: usize },
    Window { session: u64, values: Window },
}

fn offer(event: Event) -> bool {
    RUNTIME.get().is_some_and(|runtime| runtime.sender.try_send(event).is_ok())
}

#[derive(Default)]
struct QueueCoverage {
    eligible_landed: u64,
    selected_landed: u64,
    completed: u64,
    spans_completed: u64,
    mailbox_lost: u64,
}

#[derive(Default)]
struct Counters {
    lost: u64,
    seen: u64,
    sampled: u64,
    landed: u64,
    full: u64,
    failed: u64,
    generated: Option<u64>,
    rendered: u64,
    queues: [QueueCoverage; 2],
    present_interval: Option<u32>,
}

struct Capture {
    id: u64,
    started: Instant,
    seed: u64,
    every: u64,
    open: AtomicBool,
    counters: Mutex<Option<Counters>>,
}

impl Capture {
    fn new(id: u64, started: Instant, options: Options) -> Self {
        Self { id, started, seed: options.seed, every: options.every, open: AtomicBool::new(true),
            counters: Mutex::new(Some(Counters::default())) }
    }

    fn update<T>(&self, f: impl FnOnce(&mut Counters) -> T) -> Option<T> {
        self.counters.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(f)
    }

    fn seal(&self) -> Counters {
        self.open.store(false, Release);
        self.counters.lock().unwrap_or_else(|e| e.into_inner()).take().expect("active capture")
    }
}

fn worker(receiver: Receiver<Event>, root: PathBuf, metadata: Metadata, options: Options) {
    let (mut warm, mut active, mut id) = (None, None::<report::Session>, 0);
    loop {
        let interval = if warm.is_none() && active.is_none() { 1000 } else { 20 };
        let message = receiver.recv_timeout(Duration::from_millis(interval));
        let now = Instant::now();
        let toggle = TOGGLE.swap(false, Relaxed);
        if let Some(session) = active.as_mut() {
            if let Ok(event) = message {
                session.add(event);
            }
            if toggle || now.duration_since(session.start) >= options.duration {
                RECORDING.store(false, Release);
                let capture = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).take().expect("active capture");
                let counters = capture.seal();
                PHASE.store(3, Relaxed);
                let mut done = active.take().expect("active session");
                // Already offered events may still be in the bounded mailbox.
                // Never wait for additional GPU work to arrive.
                for event in receiver.try_iter().take(MAILBOX) {
                    done.add(event);
                }
                let no_gpu = options.mode == Mode::Advanced && !done.has_usable_gpu();
                match done.save(&root, &metadata, options, now, toggle, counters) {
                    Ok(()) => {
                        PHASE.store(if no_gpu { 6 } else { 4 }, Relaxed);
                        if no_gpu {
                            tracing::warn!("advanced benchmark saved without usable GPU samples; see gpu_sampling in summary.json");
                        } else {
                            tracing::info!("performance benchmark saved in the Optimized profile");
                        }
                    }
                    Err(_) => {
                        PHASE.store(5, Relaxed);
                        tracing::warn!("performance benchmark could not be saved in the Optimized profile");
                    }
                }
            }
        } else if toggle {
            if warm.take().is_some() {
                PHASE.store(0, Relaxed);
            } else {
                warm = Some(now + options.warmup);
                PHASE.store(1, Relaxed);
            }
        } else if warm.is_some_and(|until| now >= until) {
            warm = None;
            id += 1;
            active = Some(report::Session::new(id, now));
            *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(Capture::new(id, now, options)));
            RECORDING.store(true, Release);
            PHASE.store(2, Relaxed);
        }
    }
}

#[test]
fn off_does_not_initialize_a_recorder() {
    configure(Mode::Off, PathBuf::new(), Metadata {
        recording_priority: || None, upstream: "0.7.1", build: "test", commit: None, game: None, console: "series-x",
    });
    assert!(RUNTIME.get().is_none());
    assert!(!advanced());
    assert!(!gpu_session());
    assert!(!recording());
}

#[test]
fn seeded_sampling_covers_interleaved_repeating_categories() {
    let every = 4;
    let n = 16_384;
    let picks = |seed| {
        let mut buckets = [0; 4];
        for sequence in 0..n {
            if sample(seed, sequence, every) {
                buckets[(sequence % 4) as usize] += 1;
            }
        }
        buckets
    };
    assert_eq!(picks(9), picks(9));
    assert_ne!(picks(9), picks(10));
    assert!(picks(9).iter().all(|&count| (900..1150).contains(&count)));
}

#[test]
fn sealed_capture_cannot_update_a_later_session() {
    let options = Options { mode: Mode::Advanced, duration: Duration::ZERO,
        warmup: Duration::ZERO, every: 1, seed: 7 };
    let old = Arc::new(Capture::new(1, Instant::now(), options));
    assert!(old.update(|c| c.rendered += 1).is_some());
    let counts = old.seal();
    let new = Capture::new(2, Instant::now(), options);
    let stale = Selection { capture: old.clone(), selected: true };
    stale.missed_query();
    stale.full_mark();
    stale.landed(0, || panic!("sealed capture must not read"));
    assert!(old.update(|c| c.lost += 1).is_none());
    assert_eq!(counts.rendered, 1);
    assert_eq!(new.seal().queues[0].eligible_landed, 0);
}

#[test]
fn query_slot_can_be_released_and_acquired_after_saturation() {
    let mut full = (0..MAX_HEAPS).map(|_| QuerySlot::take().unwrap()).collect::<Vec<_>>();
    assert!(QuerySlot::take().is_none());
    drop(full.pop());
    let another_category = QuerySlot::take();
    assert!(another_category.is_some());
    drop(another_category);
    drop(full);
    assert_eq!(HEAPS.load(Relaxed), 0);
}

#[test]
#[ignore = "synthetic measurement, run alone so it owns the active profile"]
fn synthetic_recording_selection_overhead() {
    use std::hint::black_box;
    use std::sync::Barrier;

    fn elapsed(workers: usize, collect: bool) -> Duration {
        const ATTEMPTS: usize = 100_000;
        let gate = Barrier::new(workers + 1);
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..workers).map(|_| scope.spawn(|| {
                gate.wait();
                for sequence in 0..ATTEMPTS {
                    if collect {
                        let item = black_box(select_recording()).expect("active profiler");
                        black_box(item.selected);
                    } else {
                        black_box(sequence);
                    }
                }
            })).collect();
            let start = Instant::now();
            gate.wait();
            for thread in threads {
                thread.join().unwrap();
            }
            start.elapsed()
        })
    }

    let options = Options {
        mode: Mode::Advanced, duration: Duration::ZERO, warmup: Duration::ZERO, every: 4, seed: 42,
    };
    for workers in [1, 4] {
        let capture = Arc::new(Capture::new(1, Instant::now(), options));
        assert!(ACTIVE.lock().unwrap().replace(capture.clone()).is_none());
        RECORDING.store(true, Release);
        let control = elapsed(workers, false);
        let measured = elapsed(workers, true);
        RECORDING.store(false, Release);
        assert!(ACTIVE.lock().unwrap().take().is_some());
        assert_eq!(capture.seal().seen, (workers * 100_000) as u64);
        let ns = |elapsed: Duration| elapsed.as_secs_f64() * 1e9 / (workers * 100_000) as f64;
        println!("recording selection ({workers} workers): control {:.1} ns/list, ADVANCED {:.1} ns/list",
            ns(control), ns(measured));
    }
}
