# PR23: memory lifetime experiment (PR22 / VODKA 0.7.6)

Base: `8f41c279ed1f591b2ac1690cfd6f118f870fd9fd`. No PR21 RT experiments restored. No shader, HLE or requested mip-level changes. Default-off controls; this is not a proven leak fix.

## Standing descriptors: audit only

`LARP_SWEEP_STALE_KEPT`: unset/0 = disabled; audit = read-only. Legacy 1/on also means audit, with a warning. Reclamation is deliberately unavailable: an idle queue does not prove that recorded or future bindless command lists cannot read an expired descriptor. No new descriptor invalidation path is called.

The audit tracks exact released SRV index/generation keys (bounded 65,536 history), samples published ordinary non-buffer 2D SRV slots with a retained resource, and never changes a descriptor or releases a COM reference. Registry ownership and actual future usage are not determined; observations may include legitimate retained textures or miss some stale slots. Non-AMD title slots only. One heap per idle frame in round-robin order; at most 4096 slots globally per pass, 64-key history batches, nonblocking history/heap/slot/kept locks and cooperative 250-us deadline (not a hard real-time guarantee). Logs cumulative scanned, candidate_observations, busy, total_us, max_us and cleared_slots=0. Not unique resources or reclaimed bytes. Inspired by MiniXS #695's reported approach, not a verbatim port.

## Unused texture cache

`LARP_PRESSURE_KEPT_MIPS=1`: for nonzero effective budgets below 10 GiB, enter pressure mode within 256 MiB of target; remain until more than 512 MiB of headroom. Limit unused kept mips to 64 MiB during pressure. Explicit `LARP_KEPT_MIPS_MB` always wins. Existing oldest-first eviction/retirement, no live mip downgrade. Logs pressure transitions, limit and cache bytes dropped at transition (not actual freed VRAM). More reloads can cost frametime; upstream streaming pressure and heap compaction stay unchanged.

## A/B protocol

Use identical build, graphics settings, warmed cache, resolution, driver, power and route. Clear old test overrides, including LARP_KEPT_MIPS_MB. Do not set debug-layer flags to 0 (some switches test presence).
A: both switches 0. B: sweep 0, pressure 1. C: sweep audit, pressure 0. Repeat each at least twice for 30 min: 5 min idle, 10 min driving, 5 min other districts, 5 min return, 5 min idle. Record DXGI used/budget, dedicated/shared memory, RAM/commit, RT memory, kept/heap telemetry, pressure transitions, audit timing and observations, average/1%/0.1% FPS, P99 frametime and defects. Audit is diagnostic only. Reject visible regressions or reproducible worse lows. Restart with flags 0 to revert to control. No merge to main.

Policy unit tests run in Windows CI; GPU behavior and memory trends require hardware validation. Future reclaim requires a proven descriptor lifetime protocol, not merely a longer delay or a fence for submitted work.
