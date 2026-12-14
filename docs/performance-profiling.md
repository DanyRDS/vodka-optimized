# VODKA Optimized performance profiling

The benchmark measures title frames that reach VODKA's existing F9 frame meter. Generated frames are excluded. Turn Frame Generation off for performance comparisons. The reports diagnose broad patterns and point to parts of the pipeline to investigate.

## Run a benchmark

1. In the Windows launcher, open **Settings → Game & Paths** and select **STANDARD** or **ADVANCED** plus a duration of 30, 60, 120 or 300 seconds. Start the game.
2. Load the scene and press **Ctrl+Shift+F11** while the game window has focus. F9 shows warmup, recording, saving and the result. The default warmup is five seconds. Press the same chord to stop early or cancel warmup.
3. Wait for **Saved** before closing the game. Open **Open benchmark reports** from the same settings page. The report folder is `benchmarks` in the Optimized profile, independent of custom data or cache locations. Portable Optimized uses the profile alongside its executables when its marker is present.

The chord is distinct from standalone VODKA keys such as F9 and F10. A custom game binding or external software may claim any chord. The profiler reads the key state without consuming it and checks the game window's focus.

| Variable | Values |
| --- | --- |
| `LARP_PROFILE` | `off` (default), `standard`, `advanced`. An explicit shell value takes precedence over the launcher. |
| `LARP_PROFILE_SECONDS` | 1–300 (default 60). An explicit shell value takes precedence over the launcher. |
| `LARP_PROFILE_WARMUP` | 0–60 seconds (default 5) |
| `LARP_PROFILE_KEY` | Function key number 1–12 (default 11), with Ctrl+Shift still required |
| `LARP_PROFILE_SAMPLE_EVERY` | In Advanced, select one in 1–128 marked recordings (default one in four) |

## Modes and collection

- **OFF** starts no profiler worker, allocates no profiler GPU queries and produces no report. Independent upstream flags still enable their own diagnostics when explicitly set.
- **STANDARD** sends the existing frame-meter ticks and completed one-second CPU/VRAM windows to a bounded background recorder. CPU preparation and CPU-side waits for GPU completion are separate metrics. Queue occupancy comes from the existing card clock, which estimates whether VODKA had work queued. It is distinct from hardware utilization.
- **ADVANCED** also samples VODKA's existing D3D12 card zones. Sampling selects host recordings before their first sampled mark. Each sampled recording reuses the host list's timestamp/readback resources. The profiler caps its own allocated timestamp heaps at 256 and marks per ordinary recording at 255. Existing `LARP_CARD_TIMES` or Tracy flags can independently enable additional timing. Results are read at the existing completed-flight landing, independently of the render thread. Synchronous submissions without a landing and work still pending at stop are outside the report. Overflowed trailing spans are dropped rather than attributed to the last valid mark.

Direct and host compute have independent timestamp clocks. The latter is a second Direct queue when true asynchronous compute is off, and can be absent in single-queue mode. The exporter converts ticks using each queue's reported frequency, computes interval unions separately, and never adds those unions as frame time. Copy-queue timestamps are unavailable. The upstream code documents a vkd3d-proton compatibility issue with the required Copy query heap. Existing upload and copy counters provide other evidence about transfers.

GPU marks group adjacent activity by kind or pipeline. A timed interval can include following clears, barriers, copies and queue stalls. The shader list identifies the translated programs bound to a group, including replacement origin. It does not attribute an entire draw to a pixel, vertex or mesh stage. Pipeline IDs are local to one process. Untyped marks are `Unknown`. The available labels include raster, mesh and compute pipelines, known DLSS and XeSS labels from the call sites, texture and buffer uploads, resource and mip copies, and the layer's mixed RT structure-build and input-copy spans when those marks are observed. RT binding evidence on a shader is separate from a pass label. GI, reflections, shadows, AS build versus update, and exact individual calls, dispatch groups and shader-stage timings are unavailable when the existing trace cannot identify them.

## Report files

The schema version is in both JSON documents. Empty CSV cells and JSON `null` mean that a measurement was unavailable. CSV headers identify units. The exporter creates a `COMPLETE` marker after it flushes and closes all report files. Ignore any session without that marker. A forcibly terminated process can leave an incomplete directory.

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

The recorder counts full mailboxes, invalid timings, missing frame intervals, full query lists, allocation failures and recorded versus landed lists. The landed fraction measures sampled recordings only relative to eligible marked recordings. It does not measure the percentage of GPU commands or render time observed. Streamline's reported extra frames have their own counter when available. A generated-frame count for other providers cannot be inferred by multiplying rendered FPS.

DXGI budget and usage are OS measurements sampled on the recorder worker. Pool bytes and free heap bytes are internal accounting and may omit driver memory or include shared allocation classes. They do not assign driver-private bytes to particular shaders, PSOs or render targets. Exact fragmentation, residency event timelines, effective frame limit, driver version, output dimensions outside available dispatch telemetry, cross-queue critical paths and Intel P/E migration histories can be unavailable. The profiler does not change affinity or priority.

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
