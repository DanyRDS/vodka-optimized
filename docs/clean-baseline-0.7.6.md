# PR22 — clean 0.7.6 control build

Upstream release: v0.7.6, commit `0f331e0875b1fec4acfb663a098a4d4bd7bc0fdc`. Parent: PR21 `0e08752646ec51e0110c861dda5b9f515d3bffda`.

## Scope

Restore entire upstream larp-gpu and larp-hle trees and apps/larp/src/run.rs by Git object identity; shader translator and replacements also exactly match upstream. No RT allocation, ownership, prebuild cache, decode, root refresh, bind cache, profiler, memory policy, input-hook or shader changes remain in those trees. Upstream 0.7.6 optimizations are retained. Keep Optimized core path isolation, launcher, settings/import/update infrastructure, RT switch, build identity and verified portable packaging. No new graphics quality reductions. The launcher no longer offers in-game benchmark mode/duration selection; old reports remain accessible. Old configuration keys are retained for compatibility but have no in-game recorder to activate.

No isolated, reproducible positive non-RT optimization result was established: PR7 documentation explicitly calls the three policies hypotheses; Root Refresh was not exercised in the reported counters; PR8 mixed FPS/low results are not sufficient. Therefore none of the fork-specific performance experiments is enabled or retained in the engine in this control build. This avoids misattributing a result to an untested optimization. Preserve PR21 as the research branch. No automatic merge or main release.

## Test

Use the full portable package, not an executable mixed with an older shader package. Close the previous game/launcher; use the same settings, console preset, resolution, texture detail, render scale, RT hardware, RR off, FG off, frame warp off, identical traffic/crowd, frame limit and worker settings as original 0.7.6. Match warmed cache conditions without overwriting either profile. Use a fresh PowerShell session without custom LARP tuning overrides. Capture both versions with CapFrameX (same route and duration, at least three repetitions); F9 is available for the same internal memory counters in both. Record RT, dedicated VRAM, shared memory, RAM, FPS, 1%/0.1% lows, P99 and artifacts. If the difference remains, compare launcher settings, runtimes, shader package and cache rather than editing RT lifetime rules.

CI checks pinned Git object IDs for the restored source trees, then builds the portable Windows package and runs the existing launcher RT regression test. Source identity is not a guarantee of identical binary code, settings, runtime behavior or measured performance. Windows build and GPU testing pending at PR creation.
