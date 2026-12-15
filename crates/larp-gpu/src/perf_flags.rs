//! Environment-variable feature flags for GPU CPU-overhead optimizations.
//! Every optimization defaults to ON; set `<FLAG>=0` or `<FLAG>=off` to
//! disable it for A/B testing without rebuilding.

use std::sync::OnceLock;

static LARP_UPLOAD_ARENA_SHARED: OnceLock<bool> = OnceLock::new();
static LARP_HEAP_GROW_ONE: OnceLock<bool> = OnceLock::new();
static LARP_ASYNC_RESIDENT: OnceLock<bool> = OnceLock::new();
static LARP_UPLOAD_ARENA_AHEAD: OnceLock<bool> = OnceLock::new();
static LARP_UPLOAD_HEAP_RETAIN: OnceLock<bool> = OnceLock::new();
static LARP_SHADOW_PRESSURE_TRIM: OnceLock<bool> = OnceLock::new();
static LARP_PLACE_ZERO_ROOM_SKIP: OnceLock<bool> = OnceLock::new();
static LARP_SPARSE_PRESSURE_TRIM: OnceLock<bool> = OnceLock::new();
static LARP_RT_PREBUILD_CACHE: OnceLock<bool> = OnceLock::new();

pub(crate) fn profile_flags() -> [(&'static str, Option<bool>); 9] {
    [
        ("LARP_UPLOAD_ARENA_SHARED", LARP_UPLOAD_ARENA_SHARED.get().copied()),
        ("LARP_HEAP_GROW_ONE", LARP_HEAP_GROW_ONE.get().copied()),
        ("LARP_ASYNC_RESIDENT", LARP_ASYNC_RESIDENT.get().copied()),
        ("LARP_UPLOAD_ARENA_AHEAD", LARP_UPLOAD_ARENA_AHEAD.get().copied()),
        ("LARP_UPLOAD_HEAP_RETAIN", LARP_UPLOAD_HEAP_RETAIN.get().copied()),
        ("LARP_SHADOW_PRESSURE_TRIM", LARP_SHADOW_PRESSURE_TRIM.get().copied()),
        ("LARP_PLACE_ZERO_ROOM_SKIP", LARP_PLACE_ZERO_ROOM_SKIP.get().copied()),
        ("LARP_SPARSE_PRESSURE_TRIM", LARP_SPARSE_PRESSURE_TRIM.get().copied()),
        ("LARP_RT_PREBUILD_CACHE", LARP_RT_PREBUILD_CACHE.get().copied()),
    ]
}

#[inline]
pub(crate) fn env_bool(cell: &OnceLock<bool>, var: &str, label: &str) -> bool {
    *cell.get_or_init(|| {
        let on = flag_on(std::env::var_os(var).as_deref());
        tracing::info!(on, "perf: {label} ({var})");
        on
    })
}

/// Whether a flag's value leaves its optimization on: unset, or anything but
/// `0` / `off`. The value is trimmed first: `set LARP_UPLOAD_ARENA_SHARED=0 ` in a
/// `.cmd` keeps the space, and the switch must still turn the path off.
fn flag_on(value: Option<&std::ffi::OsStr>) -> bool {
    value
        .and_then(|v| v.to_str())
        .map(str::trim)
        .is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("off"))
}

/// Texture events' upload arenas (`crate::texevents`): one thread makes the
/// next arena while the others wait for it, arenas made and not needed are
/// kept as spares, and the next is made in the background while the current
/// one is in use (`LARP_UPLOAD_ARENA_SHARED`, default on). Off: every
/// thread short of room makes an arena of its own and all but one are let go.
#[inline]
pub(crate) fn upload_arena_shared() -> bool {
    env_bool(&LARP_UPLOAD_ARENA_SHARED, "LARP_UPLOAD_ARENA_SHARED", "shared texture upload arenas")
}

/// Heaps of placed buffers (`crate::heaps`): one thread at a time makes a
/// heap of a kind and the others short of room wait for it; upload heaps are
/// made ahead in the background when their room runs low
/// (`LARP_HEAP_GROW_ONE`, default on).
#[inline]
pub(crate) fn heap_grow_one() -> bool {
    env_bool(
        &LARP_HEAP_GROW_ONE,
        "LARP_HEAP_GROW_ONE",
        "one heap creation per kind at a time, upload heaps ahead",
    )
}

/// Read-only title textures committed not resident and made resident by the
/// paging queue, the host queues waiting for it (`crate::residency`,
/// `LARP_ASYNC_RESIDENT`, default on).
#[inline]
pub(crate) fn async_resident() -> bool {
    env_bool(&LARP_ASYNC_RESIDENT, "LARP_ASYNC_RESIDENT", "asynchronous residency of new read-only textures")
}

/// Refill spares in the background once a quarter of the arena is used.
#[inline]
pub(crate) fn upload_arena_ahead() -> bool {
    env_bool(&LARP_UPLOAD_ARENA_AHEAD, "LARP_UPLOAD_ARENA_AHEAD", "background texture upload arena refill")
}

/// Retain bounded upload capacity across bursts, subject to memory pressure.
#[inline]
pub(crate) fn upload_heap_retain() -> bool {
    env_bool(&LARP_UPLOAD_HEAP_RETAIN, "LARP_UPLOAD_HEAP_RETAIN", "bounded upload heap reserve")
}

/// Reclaim only already-idle, unreferenced local shadow windows sooner
/// when the card is substantially over its memory budget.
pub(crate) fn shadow_pressure_trim() -> bool {
    env_bool(&LARP_SHADOW_PRESSURE_TRIM, "LARP_SHADOW_PRESSURE_TRIM", "pressure-aware idle shadow retention")
}

/// Avoid scanning promotion candidates when the placement budget is zero.
pub(crate) fn place_zero_room_skip() -> bool {
    env_bool(&LARP_PLACE_ZERO_ROOM_SKIP, "LARP_PLACE_ZERO_ROOM_SKIP", "skip shadow promotion scans without placement room")
}

/// Reclaim unused sparse geometry/RT tiles sooner only under pressure.
pub(crate) fn sparse_pressure_trim() -> bool {
    env_bool(&LARP_SPARSE_PRESSURE_TRIM, "LARP_SPARSE_PRESSURE_TRIM", "pressure-aware idle sparse tiles")
}

/// Cache address-independent DXR size queries on each recording thread.
pub(crate) fn rt_prebuild_cache() -> bool {
    env_bool(&LARP_RT_PREBUILD_CACHE, "LARP_RT_PREBUILD_CACHE", "bounded ray tracing prebuild size cache")
}

#[cfg(test)]
mod tests {
    use super::flag_on;
    use std::ffi::OsStr;

    #[test]
    fn unset_or_other_values_leave_the_optimization_on() {
        assert!(flag_on(None));
        assert!(flag_on(Some(OsStr::new("1"))));
        assert!(flag_on(Some(OsStr::new("on"))));
        assert!(flag_on(Some(OsStr::new(""))));
    }

    #[test]
    fn zero_or_off_turn_it_off_even_with_spaces() {
        for v in ["0", "off", "OFF", "Off", "0 ", " 0", "off ", "\t0\r\n"] {
            assert!(!flag_on(Some(OsStr::new(v))), "{v:?} should turn the flag off");
        }
    }
}
