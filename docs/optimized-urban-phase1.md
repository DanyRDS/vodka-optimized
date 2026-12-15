# Optimized: urban performance pass 1

## Measured baseline (V3, build 59cc2a6efc1b)

Series S preset, RTX 4070 Laptop, i7-13650HX, 32 GB RAM,
2560×1440 output, texture detail -2, hardware RT, crowd 75%, traffic 100%.
No active frame generation was reported in the two city samples.

| Dense city sample | DLSS Quality, night | DLSS Performance, day |
|---|---:|---:|
| Rendered FPS | 21.24 | 26.12 |
| 1% low FPS | 10.76 | 14.09 |
| P99 frame time, ms | 82.71 | 64.95 |
| GPU submission preparation, ms/frame | 9.61 | 12.32 |
| Mean DXGI local usage, MiB | 7569 | 7423 |
| Mean DXGI local budget, MiB | 6970 | 6992 |
| Streaming pressure | 4/4 | 4/4 |

Different time of day/route and incomplete GPU operation coverage preclude
causal performance claims. Local usage was over budget for all sampled
windows in both dense city recordings. The placed-texture identity cache was
observed off. The following changes are hypotheses, not measured gains.

## Priorities and independent rollback

| Priority | Change | Complexity | Rollback environment variable |
|---|---|---|---|
| 1 | Shorten retention of already idle local shadow windows, only at >=256 MiB over budget, to at most five seconds | Low/medium | LARP_SHADOW_PRESSURE_TRIM=0 |
| 2 | Skip shadow promotion candidate scans when placement room is zero; prune dead weak entries every 32 frames | Low | LARP_PLACE_ZERO_ROOM_SKIP=0 |
| 3 | Default on the existing bounded per-thread placed-texture identity cache (no new GPU objects or references) | Low | LARP_TEXTURE_AT_CACHE=0 |

Preserve all original reference checks, frame-age checks, retirement fences,
copy-back and burial lag. Detailed placement diagnostics keep their original
scan path. Unknown memory budget or normal pressure retains the original
idle policy. Earlier reclamation may increase future recreation/PCIe traffic;
the identity cache may increase host RAM slightly. Neither change directly
reduces live geometry, live RT resources or texture resolution.

All three switches are default on in the experimental Optimized build.
Set each to 0 in the launcher process environment to disable it, restart
the launcher and game, and confirm requested/effective flags in summary.json.
The old path remains available without rebuilding.

## Validation

Run the standalone Rust policy tests (no D3D12 device or full Cargo test suite)
and the verified portable Windows build. The existing GPU unit/integration
tests can be selected manually when needed. No full matrix for this PR.

Benchmark 2–3 repeated runs of the same dense-city route, at the same time
of day, FG off, hardware RT, DLSS Performance, same graphics and driver;
warm the shader cache first. Compare flags off versus on, then isolate any
regression one flag at a time. Record mean rendered FPS, 1% low, P99,
percentage of frames over 50 ms, DXGI local usage/budget, process RAM and
submission preparation. Also check for rendering artifacts, crashes and
new asset-loading stalls. Do not claim improvements before this test.

Next candidates, not part of this PR: actual live title memory copy lifetime
and geometry/RT residency investigation; repeated heavy compute signatures;
command preparation attribution. Do not change aliasing, barrier/fence
rules, RT pool capacity or replacement shaders without evidence.
