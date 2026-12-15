# VODKA Optimized performance profiling

The benchmark measures title frames that reach VODKA's existing F9 frame meter. Generated frames are excluded. Turn Frame Generation off for performance comparisons. The reports diagnose broad patterns and point to parts of the pipeline to investigate.

## Run a benchmark

1. In the Windows launcher, open **Settings → Game & Paths** and select **STANDARD** or **ADVANCED** plus a duration of 30, 60, 120 or 300 seconds. Start the game.
2. Load the scene and press **Ctrl+Shift+F11** while the game window has focus. F9 shows warmup, recording, saving and the result. The default warmup is five seconds. Press the same chord to stop early or cancel warmup.
3. Wait for **Saved** before closing the game. Open **Open benchmark reports** from the same settings page. The report folder is `benchmarks` in the Optimized profile, independent of custom data or cache locations. Portable Optimized uses the profile alongside its executables when its marker is present. The native Linux launcher stores reports in the `vodka-optimized` XDG configuration directory; the runner maps that directory into the guest.

The chord is distinct from standalone VODKA keys such as F9 and F10. A custom game binding or external software may claim any chord. The profiler reads the key state without consuming it and checks the game window's focus.

| Variable | Values |
| --- | --- |
| `LARP_PROFILE` | `off` (default), `standard`, `advanced`. An explicit shell value takes precedence over the launcher. |
| `LARP_PROFILE_SECONDS` | 1–300 (default 60). An explicit shell value takes precedence over the launcher. |
| `LARP_PROFILE_WARMUP` | 0–60 seconds (default 5) |
| `LARP_PROFILE_KEY` | Function key number 1–12 (default 11), with Ctrl+Shift still required |
| `LARP_PROFILE_SEED` | Decimal unsigned 64-bit seed, default 370697063233. The seed is exported as a string to preserve all 64 bits. |
| `LARP_PROFILE_SAMPLE_EVERY` | In Advanced, pseudorandom selection with probability approximately 1/N for N = 1–128 (default 4) |

## Modes and collection

- **OFF** starts no profiler worker, allocates no profiler GPU queries and produces no report. Independent upstream flags still enable their own diagnostics when explicitly set.
- **STANDARD** sends the existing frame-meter ticks and completed one-second CPU/VRAM windows to a bounded background recorder. CPU preparation and CPU-side waits for GPU completion are separate metrics. Queue occupancy comes from the existing card clock, which estimates whether VODKA had work queued. It is distinct from hardware utilization.
- **ADVANCED** also samples VODKA's existing D3D12 card zones. Sampling selects host recordings before their first sampled mark. Selected title and layer recordings lease the same type of timestamp/readback resource from a shared pool. A layer lease returns at its existing completion fence. A title lease returns when the host recording is released or reset after completion, so a previously sampled pipeline or dormant list cannot reserve the heap permanently. A saturated pool drops the current attempt and counts it. Copy queue support and GPU synchronization are unchanged. The profiler caps its own allocated timestamp heaps at 256 and marks per ordinary recording at 255. Existing `LARP_CARD_TIMES` or Tracy flags can independently enable additional timing. Results are read at the existing completed-flight landing, independently of the render thread. Synchronous submissions without a landing and work still pending at stop are outside the report. Overflowed trailing spans are dropped rather than attributed to the last valid mark.

Direct and host compute have independent timestamp clocks. The latter is a second Direct queue when true asynchronous compute is off, and can be absent in single-queue mode. The exporter converts ticks using each queue's reported frequency, computes interval unions separately, and never adds those unions as frame time. Copy-queue timestamps are unavailable. The upstream code documents a vkd3d-proton compatibility issue with the required Copy query heap. Existing upload and copy counters provide other evidence about transfers.

GPU marks group adjacent activity by kind or pipeline. A timed interval can include following clears, barriers, copies and queue stalls. The shader list identifies the translated programs bound to a group, including replacement origin. It does not attribute an entire draw to a pixel, vertex or mesh stage. Pipeline IDs are local to one process. Untyped marks are `Unknown`. The available labels include raster, mesh and compute pipelines, known DLSS and XeSS labels from the call sites, texture and buffer uploads, resource and mip copies, and the layer's mixed RT structure-build and input-copy spans when those marks are observed. RT binding evidence on a shader is separate from a pass label. GI, reflections, shadows, AS build versus update, and exact individual calls, dispatch groups and shader-stage timings are unavailable when the existing trace cannot identify them.

## Report files

Schema version 3 is in both JSON documents. Empty CSV cells and JSON `null` mean that a measurement was unavailable. CSV headers identify units. The exporter creates a `COMPLETE` marker after it flushes and closes all report files. Ignore any session without that marker. A forcibly terminated process can leave an incomplete directory.

| File | Contents |
| --- | --- |
| `summary.json` | Build identity, game version when recognized, CPU/GPU, configured rendering hints, duration, frame-time statistics, sampled RAM/VRAM peaks, timestamp frequencies and observation counts |
| `frames.csv` | Contiguous rendered intervals with sequence, elapsed seconds and frame milliseconds |
| `gpu-passes.csv` | Aggregated mark categories per queue, with number of samples, summed, mean and longest span |
| `shader-hotspots.csv` | Top 100 identified pipeline groups per queue, plus a separate RT-binding ranking, marked Top 20, with shader identities, RT binding evidence and measured queue share |
| `cpu-timing.csv` | One-second submission preparation and wait averages, uploaded title bytes and queued-work estimate |
| `memory.csv` | DXGI local and non-local budget and usage, process working set, internal pool accounting, free heap bytes and streaming pressure |
| `bottlenecks.json` | Findings with evidence and confidence or insufficient-data explanations |

Frame time is elapsed wall time between adjacent title meter frames. Gaps with lost samples are excluded from percentiles. Average rendered FPS is 1000 divided by the arithmetic mean frame time in milliseconds. Median FPS is 1000 divided by median frame time. Percentiles linearly interpolate between adjacent sorted samples at index `(n−1) × p`. The 1% low and 0.1% low invert the mean of the slowest ceiling of 1% and 0.1% of frame intervals. They are distinct from inverse P99 and P99.9. A long frame exceeds 50 ms. Peaks are maxima of sampled windows. Pipeline share divides summed measured spans by all valid measured spans on that queue, independently of the interval union.

The analyzer reports low-confidence candidates only where signals agree. Near-budget VRAM needs recurring streaming pressure. CPU and GPU candidates need at least three windows of queue occupancy, submission preparation and CPU-side GPU waits. A pacing candidate also needs a requested numeric cap and tightly clustered measured frame times.

The recorder distinguishes selected recordings, completed readbacks, readbacks received by the exporter, and mailbox losses. F9 also reports when a saved ADVANCED session has no usable GPU samples. The summary diagnoses sessions with no selected recordings, no completed readbacks, no delivered readbacks, or no valid timestamp spans. Queue coverage is based on the actual queue after landing; selections that never reached an observed landing have no queue assignment. GPU spans from a closed capture cannot update following captures or their counters. Sampling is deterministic for identical seed and order of eligible recordings. Thread scheduling can change that order between runs. Selection ratios are reported separately for each observed host queue. It does not measure the percentage of GPU commands or render time observed. Extra frames tracked by Streamline's existing counter (which can estimate during re-arm) have their own counter when available. A generated-frame count for other providers cannot be inferred by multiplying rendered FPS.

DXGI budget and usage are OS measurements sampled on the recorder worker. Pool bytes and free heap bytes are internal accounting and may omit driver memory or include shared allocation classes. They do not assign driver-private bytes to particular shaders, PSOs or render targets. The report separates allowlisted environment requests from the first and last sampled effective state. It exports the last applied upscaler and scale, initialized DLSS/RR presets, last SR/RR evaluation, active FG provider and multiplier when observed, initialized RT mode, the layer's observed frame interval and native Present sync interval, and resolved performance switches when they have been initialized. DXGI UMD version is reported for the adapter used by the host when available. These samples do not assert which internal model a driver selected or the display's actual refresh cadence. Exact fragmentation, residency timelines, output dimensions outside dispatch telemetry, cross-queue critical paths and Intel P/E migration histories can still be unavailable. The profiler does not change affinity or priority.

## Existing instruments and build types

| Instrument | Availability and purpose |
| --- | --- |
| `LARP_CARD_TIMES`, F9, card zones and frame waits | Normal Windows release. `perf_flags.rs` contains independent runtime experiment switches, which the recorder leaves untouched. Upstream clock and frame-wait reports provide GPU queue spans and additional context. |
| `LARP_THIN_TRACE_MS` | Normal release. Slow submission/recording diagnostics, not a frame CPU utilization measure. |
| Tracy | Cargo feature `tracy`. See the existing submit zones, descriptor/pipeline instrumentation, queue waits and render worker zones. Analyze per-thread timing and contention there rather than summing elapsed worker times. |
| GPU Replay | Cargo feature `replay`. Use [GPU Replay](gpu-replay.md) for supported workloads and controlled shader comparisons. Replay can hold game-derived captures. Keep them outside the repository. |
| CPU Replay | Use [CPU Replay](cpu-replay.md) for the descriptor workload and capture prerequisites. A replay microbenchmark does not stand in for game FPS. |
| `LARP_GPU_TIMING` | Cargo feature `diagnostics`. Its synchronous per-list timing changes submission behavior. Use it for targeted debugging rather than live benchmark comparisons. |

Build a local diagnostic ZIP with `scripts/build-release.ps1 -SkipInstaller -IncludeD3D12Runtime -ProfilerTools`. The Windows Actions workflow offers the voluntary **Include Tracy and replay tools** manual input. The PR build and the default portable ZIP omit those features. The diagnostic environment and flight timings can change performance, so compare changes with matching modes and feature sets.

## Compare runs

For OFF, STANDARD and ADVANCED overhead tests use the same game scene, route, preset, driver, resolution, graphics settings, build and power mode. Disable Frame Generation and any FPS cap unless the cap itself is the subject of the test. Use the same warmup and interval, repeat in alternating order, and retain the existing F9 or a consistent external rendered-frame measurement of OFF. Compare rendered FPS, frame times, memory and visual output. Report confidence and missing data. The STANDARD overhead target is 1–2%, pending measurement on representative hardware.

### Performance flags and recording lock checks

The flag fields retain their types. Requested values come from the environment; an unset or invalid numeric override is `null`. Effective values are observed only once the corresponding runtime policy has initialized.

| Flag | Report semantics |
| --- | --- |
| `LARP_RECORD_PRIORITY`, `LARP_TEXTURE_AT_CACHE` | Opt-in booleans. The recording-priority value describes the enabled policy, not whether any individual OS priority change succeeded. |
| `LARP_RT_FAST_TRACE` | `off`, `top` (TLAS only), or `all` (includes eligible BLAS without update). |
| `LARP_TEX_BLOCK_MB` | Allocator block size in MiB. Requested override must be 8–256. |
| `LARP_SEND_AS_PREPARED` | `off`, `report`, or `live`. Report mode measures a plan without changing when groups are sent. |
| `LARP_SEND_AS_PREPARED_PARTS` | Requested number of groups; the effective limit is clamped to 2–3 and can default by CPU thread count. |
| `LARP_SEND_AS_PREPARED_MIN_WEIGHT` | Minimum split weight, in recorded steps and 64 KiB units; the default depends on CPU thread count. |

The Windows CI lock probe runs the actual ADVANCED recording-selection path with one and four producers. It reports elapsed nanoseconds per synthetic list alongside a control loop, with no timing threshold. It covers the active-session lookup, reference count, session accounting lock and sampler. Selection runs at the first mark of each eligible recording. Later draw/dispatch marks reuse that selection and the existing per-list lock. The separate heap pool is used for sampled recordings and recycling. The probe does not exercise D3D12 query overhead or measure game FPS.

For the hardware pass, use the same scene and seed for successive captures and confirm that F9 and report files agree. Exercise a short session stopped manually, back-to-back captures, and a busy scene with rapid pipeline changes. Compare the documented OFF, STANDARD and ADVANCED runs with Frame Generation off and inspect lost samples and coverage alongside timings.

### Settings added for 0.7.3

The v2 report adds the requested DLSS INT8 mode and FG override. A successfully loaded INT8 proxy reports its SR and RR modes and configured FG switch in `effective_settings.dlss_int8_proxy`. Actual FG status and multiplier come from the existing runtime probes.

Requested and effective values are also recorded for the bundle, array-view, depth/twin and padded-resource switches. An effective flag remains null until the associated path reads it. This reports the active switch value, independently of whether a particular draw can use that path.

## Schema 3: hardware-run follow-up

ADVANCED no longer enables legacy promoted descriptor counters. Unsampled lists skip timestamp-only barrier flushes; actual marks still flush required barriers. Selection uses per-thread capture references and a sealed atomic count. GPU frequency is cached per host queue. No new waits or rendering changes are intended.

The exporter merges adjacent and overlapping intervals online per queue. The limit is 262144 **disjoint** ranges per queue, not raw timestamps. If exceeded, the union is null and `gpu_aggregation.*.union_truncated` is true; category totals remain usable. Pipeline and shader-signature limits are 16384 distinct groups each; their overflow counters are separate from invalid spans. `shader-signatures.csv` groups across process-local PSOs by shader stage, hash, translation variant and observed title scope; it does not establish shader semantics or individual stage time. RT evidence includes native structure-root bindings. `gpu_discarded_selected_recordings` distinguishes empty/folded/reset/synchronous layer recordings from delivered samples; selected but pending or otherwise unobserved work can remain unaccounted. `host_queue_mode` records whether title compute work is routed to a single Direct, two Direct or true Compute queues.

ADVANCED additionally samples cumulative Windows thread CPU time on the export worker. `cpu-threads.csv` reports differences for matching thread ID and creation timestamp, as a percentage of one logical CPU, not logical-core residency, P/E migration or scheduler wait. Short-lived, inaccessible and failed snapshots can be missing; `cpu_thread_snapshots` reports the count of collected snapshots. Effective settings include texture detail and whether the hook is active, requested/effective crowd and traffic scales, and the RR preset captured at sample time. Texture streaming pressure can still change actual per-resource mips. Shader code, cache formats, pipeline keys and quality defaults are unchanged.

Hardware follow-up: repeat OFF/STANDARD/ADVANCED and validate queue coverage, disjoint-range truncation, signature coverage, CPU snapshots and overhead. Investigate heavy compute and mesh+pixel signatures from actual captures; do not assume their rendering pass or rewrite the shaders without validated evidence.
