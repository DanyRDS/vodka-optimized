# PR23: memory lifetime experiment (PR22 / VODKA 0.7.6)

Base: `8f41c279ed1f591b2ac1690cfd6f118f870fd9fd`. No PR21 RT algorithms restored. No changes to graphics settings, shader translation, requested mip levels, or launcher paths. Default-off experiments; do not mistake this for a proven leak fix.

## Standing descriptors

`LARP_SWEEP_STALE_KEPT`: unset/0 = unchanged; audit = scan only; 1 = experimental reclaim.
Inspired by MiniXS #695's reported standing-slot sweep; independently adapted to the PR22 descriptor implementation, not a verbatim upstream port. Only exact index/generation keys recorded when an ordinary shader-resource view's owner is destroyed are eligible. Bounded 65,536-key history; capacity eviction is a false negative. NVIDIA/non-AMD title slots only, matching ordinary 2D shape, no registry holds or address-only/dynamic slots. Recheck key under the existing made stripe, verify expiry and retained resource; reuse clear_stale and upstream retirement. At most one pass per title frame at a naturally idle submission boundary; no additional GPU wait. Each heap scans up to 1/64 of its slots (max 4096) and clears at most 16 per pass. The title may intentionally read stale data even after resource release, and queued-but-not-yet-submitted command lists can name a slot; consequently reclaim is experimental, OFF by default, and must pass rendering/long-run tests before promotion. Audit cannot demonstrate visual safety. Counters are cumulative observations/slots, NOT unique resources or reclaimed bytes.

## Unused texture cache

`LARP_PRESSURE_KEPT_MIPS=1`: when effective budget is nonzero and below 10 GiB, and use is within 256 MiB of target or higher, cap unused kept mips at 64 MiB. Otherwise preserve upstream policy. An explicit `LARP_KEPT_MIPS_MB` always wins. Existing eviction/retirement, no live mip downgrade introduced. More reloads can cost frametime. Independently off by default. Upstream streaming pressure behavior is unchanged.

## A/B protocol

Use separate PowerShell sessions; same full portable build, settings, warmed cache, resolution, driver, CPU/GPU power and route. Remove older test overrides, including LARP_KEPT_MIPS_MB. Do not set debug-layer flags to 0: some switches test presence.

A: both switches 0. B: sweep audit, pressure 0. C: sweep 1, pressure 0 (only after inspecting B and accepting experimental visual risk). D: sweep 0, pressure 1. Repeat each at least twice for 25–30 min: 5 min idle, 10 min driving, 5 min different districts, 5 min return, 5 min idle. Keep CapFrameX captures and runtime logs. Compare DXGI used/budget, per-process dedicated/shared, RAM/commit, RT memory and existing pool/kept/compaction summary, cumulative standing-descriptor observations and cleared slots, avg/1%/0.1% FPS, P99 frametime, stutters and visual defects. A cleared slot is not guaranteed to free VRAM. If audit reports no eligible slots, do not assume this is the cause. Reject any visible regression or reproducible worse lows. Re-enable default-off by restarting with flags 0.

Policy unit tests run in portable CI; actual GPU behavior and memory trend require real hardware. No changes to main.
