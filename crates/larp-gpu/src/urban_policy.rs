//! Small, independently testable policies for the first Optimized urban
//! performance pass. No resource ownership, queue ordering or GPU calls.

use std::sync::{Mutex, Weak};

/// A valid effective budget must be exceeded by at least 256 MiB.
pub(crate) fn severe_shadow_pressure(figures: Option<(u64, u64)>) -> bool {
    figures.is_some_and(|(budget, used)| {
        budget != 0 && used.saturating_sub(budget) >= (256 << 20)
    })
}

/// Only local, already-idle windows without pending writes qualify for the
/// shorter age. The caller still applies the existing frame, reference and
/// submission/copy-back retirement guards.
pub(crate) fn pressure_shadow_idle_ms(normal_ms: u64, pressure: bool, local: bool, pending: bool) -> u64 {
    if pressure && local && !pending {
        normal_ms.min(5_000)
    } else {
        normal_ms
    }
}

/// With no room no candidate can be promoted. Keep dead weak entries
/// pruned periodically, without upgrading every candidate or allocating
/// a vector on every over-budget city frame.
pub(crate) fn skip_no_room<T>(frame: u64, room: u64, spills: &Mutex<Vec<Weak<T>>>) -> bool {
    if room != 0 {
        return false;
    }
    if frame % 32 == 0 {
        spills.lock().unwrap_or_else(|e| e.into_inner())
            .retain(|weak| weak.strong_count() != 0);
    }
    true
}

/// Optimized defaults to the upstream bounded placed-texture identity
/// cache. Explicit opt-out or an unrecognized value uses the shared table.
pub(crate) fn texture_cache_requested(raw: Option<&str>) -> bool {
    raw.is_none_or(|raw| {
        let s = raw.trim();
        s == "1" || s.eq_ignore_ascii_case("on") || s.eq_ignore_ascii_case("true")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn severe_pressure_requires_a_real_budget_and_256_mib_overrun() {
        let budget = 7u64 << 30;
        let f = |used| Some((budget, used));
        assert!(!severe_shadow_pressure(None));
        assert!(!severe_shadow_pressure(Some((0, budget))));
        assert!(!severe_shadow_pressure(f(budget)));
        assert!(!severe_shadow_pressure(f(budget + (256 << 20) - 1)));
        assert!(severe_shadow_pressure(f(budget + (256 << 20))));
    }

    #[test]
    fn pressure_only_shortens_local_idle_windows_without_pending_writes() {
        for normal in [2_000, 5_000, 10_000] {
            assert_eq!(pressure_shadow_idle_ms(normal, true, true, false), normal.min(5_000));
            assert_eq!(pressure_shadow_idle_ms(normal, false, true, false), normal);
            assert_eq!(pressure_shadow_idle_ms(normal, true, false, false), normal);
            assert_eq!(pressure_shadow_idle_ms(normal, true, true, true), normal);
        }
    }

    #[test]
    fn no_room_skips_scans_and_periodically_prunes_dead_weak_entries() {
        let live = Arc::new(1);
        let dead = Arc::new(2);
        let spills = Mutex::new(vec![Arc::downgrade(&live), Arc::downgrade(&dead)]);
        drop(dead);
        assert!(skip_no_room(31, 0, &spills));
        assert_eq!(spills.lock().unwrap().len(), 2);
        assert!(!skip_no_room(32, 1, &spills));
        assert_eq!(spills.lock().unwrap().len(), 2);
        assert!(skip_no_room(32, 0, &spills));
        assert_eq!(spills.lock().unwrap().len(), 1);
        assert_eq!(Arc::strong_count(&live), 1);
        assert!(!skip_no_room(33, 64 << 20, &spills));
    }

    #[test]
    fn texture_cache_is_default_on_with_explicit_opt_out() {
        assert!(texture_cache_requested(None));
        for value in ["1", "ON", " true "] {
            assert!(texture_cache_requested(Some(value)));
        }
        for value in ["", "0", "Off", "false", "typo"] {
            assert!(!texture_cache_requested(Some(value)));
        }
    }
}
