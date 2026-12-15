# Urban phase 2: RT and geometry

The first optimized Performance city captures reported 27.33 rendered FPS
with hardware RT and 40.86 with RT Off; mean DXGI local usage 7284 vs 6431 MiB.
Different routes/traffic and lighting prevent an exact causal comparison.
RT Off is a diagnostic mode (empty TLAS, missing shadows/reflections), not
the intended optimization target. Keep hardware RT for the main A/B test.

## 1. Sparse retention under pressure

LARP_SPARSE_PRESSURE_TRIM=0 restores the original two-second grace.
The existing frame budget sample enables early reclaim at 256 MiB above
a valid budget and disables it below 128 MiB (unknown budget disables).
Only mapped zero-user chunks with the matching idle timestamp can be
unmapped after one second. Extra work is limited to 16 MiB and 256 idle
entries once per frame; normal two-second and dead-buffer paths remain.
No changes to mapping order, queue waits, live spans or fence retirement.
Counters report scheduled early-unmap bytes, not actual DXGI savings.
Earlier unmaps can increase mapping churn; actual savings depend on heap
occupancy, so do not assume 400-600 MiB is recoverable.

## 2. Exact prebuild cache

LARP_RT_PREBUILD_CACHE=0 restores all driver queries. Both guest prebuild
and job sizing use a 512-slot per-thread, process-local size cache. Key
includes effective flags, TLAS/BLAS, actual counts, geometry order, types
(triangles only), flags, formats, counts, stride and address presence.
Large (>16 geometry) and unsupported cases bypass; zero results are not
cached. Full key equality prevents false hits even on hash collisions.
Driver calls happen without cache borrow; sizes only, no AS reuse or
changes to build flags. Existing single READY device scopes the cache.

## Validation

Standalone policy tests plus the normal portable build, no full CI matrix.
V3 summary.json gains cumulative process counters for hits/misses/bypasses
and early unmaps by pool. Use a process restart for independent A/B runs;
these totals include activity before the recording, not only its interval.
Repeat the same warmed city route at DLSS Performance, RT Hardware, FG Off
with both flags on/off; isolate each if there is a regression. Compare
1% low, P99, DXGI budget, CPU preparation and visual correctness. No
performance gain claimed until tested.
