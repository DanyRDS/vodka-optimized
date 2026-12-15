# RT allocation and ownership experiments (combined PR15/16)

Independent opt-in switches, all default off:
- LARP_RT_RECORDING_DEDUP=1: retain one prior reference per unique build in each recording; remove prior references duplicated by the recording's own writes at attachment. No change to lifetime of unique generations, replay, pending rollback or GPU fences. Existing command-list binding dedup is already by Arc identity; do not shorten its lifetime without proof of replay safety.
- LARP_RT_SLAB_SIZE_CLASSES=1: new small slabs 1 MiB for requests <=64 KiB and 2 MiB for <=256 KiB; otherwise original 4 MiB or dedicated allocation. Existing slabs are still eligible under the selected placement policy; this is adaptive backing size, not strict segregated pools or relocation.
- LARP_RT_LOCK_PROFILE=1 with advanced/standard RT memory profiling: cumulative acquisition count, total and maximum nanoseconds for SLABS, POOL, MAP read/write and HEAP_SLOTS. Includes scheduling and uncontended acquisition overhead; not hold duration. Compare interval deltas; instrumentation can perturb FPS.

Test one flag at a time, other RT experiments off. No forced release, GPU address relocation, age-based generation eviction, or graphics changes. Dedup reduces redundant CPU ownership, not necessarily VRAM, since unique references remain. No claim that a leak is fixed. Windows compilation and visual validation required.
