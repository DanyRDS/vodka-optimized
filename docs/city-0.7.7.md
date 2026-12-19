# VODKA Optimized 0.7.7 city comparison

Use commit `49f680b66430c0bb65d57dc665e71ddb5b254965` in this PR as the control. Its engine, HLE, translator and shader replacements match upstream `6a4f304a73eb`, except for Optimized build identity and private paths. Build both revisions locally with the same Windows toolchain and `./scripts/build-release.ps1 -SkipInstaller -IncludeD3D12Runtime`. The earlier PR22 workflow pins 0.7.6, so its source checks cannot package the new control commit. The PR head workflow pins this combined build instead.

## Included changes

| Upstream contribution | What to check |
| --- | --- |
| [Finesse9x, 4270](https://github.com/skuza-oss/vodka/pull/4270) | Subrender scheduling, recording priority, shadow refresh and scratch reuse. Set both `LARP_SUBRENDER_FAST_POP=0` and `LARP_SUBRENDER_A2_FIRST=0` to restore just the two scheduling defaults. |
| [ESPNex, 4266](https://github.com/skuza-oss/vodka/pull/4266) | By default, texture growth checks exclude copy slab growth since the last budget sample. Set `LARP_COPY_SLAB_PRICE=1` to restore 0.7.7 pricing. Monitor local headroom and late textures. |
| [HombaGay420, 3999](https://github.com/skuza-oss/vodka/pull/3999) | Keep an SRV slot per fed range per command list even on front-cache collisions. Watch dynamic descriptor peaks and dropped draws. |
| [QuantumOracle, 4088](https://github.com/skuza-oss/vodka/pull/4088) | Skip registry locking on definite misses. Check texture reuse, release and camera cuts. |

Restart between changes. The switches above are partial comparisons. Use the control for a full rollback. The four ports are separate commits for bisecting. No PR23 memory experiments or changes to image quality are included on top of 0.7.7.

## Measurement

1. Use separate Optimized folders with copied settings and the same save. Record the build IDs, laptop power mode, clocks, driver and settings. Allow both shader and pipeline caches to warm after moving from 0.7.6.
2. Keep the same camera, city route, time of day and traffic. Use 2560×1440, DLSS Performance, hardware RT, RR off and frame generation off for the initial comparison. Do not change the worker count between runs.
3. Capture three matched 120-second runs per build in alternating order with CapFrameX. Compare rendered FPS, 1% low, p99 frame time and counts above 50 and 100 ms. Keep the same definition of 1% low.
4. Drive for at least 15 minutes per build. Record local VRAM budget and usage, texture pop-in, missing draws, lights, reflections and any recurring 30–60 second stalls. Flag regressions even when average FPS improves.
