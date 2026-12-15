//! Pure policies for pressure-aware sparse reclamation and exact DXR size
//! caching. No resource ownership or GPU calls.

use std::hash::{Hash, Hasher};

/// Hysteresis: enter at 256 MiB over budget, leave below 128 MiB.
pub(crate) fn sparse_pressure(previous: bool, figures: Option<(u64, u64)>) -> bool {
    figures.is_some_and(|(budget, used)| budget != 0
        && used.saturating_sub(budget) >= if previous { 128 << 20 } else { 256 << 20 })
}

/// Keep normal deadlines in the registry. Only an eligible pressure pass
/// can advance an idle deadline by one second; MAX still means no work.
pub(crate) fn sparse_deadline(normal: u64, early: bool) -> u64 {
    if early && normal != u64::MAX { normal.saturating_sub(1_000_000) } else { normal }
}

#[derive(Default)]
pub(crate) struct EarlyBudget {
    scans: u32,
    bytes: u64,
}

impl EarlyBudget {
    pub(crate) fn scan(&mut self) -> bool {
        if self.scans >= 256 { return false; }
        self.scans += 1;
        true
    }

    pub(crate) fn take(&mut self, bytes: u64) -> bool {
        let Some(next) = self.bytes.checked_add(bytes) else { return false };
        if next > 16 << 20 { return false; }
        self.bytes = next;
        true
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(crate) struct TriangleKey {
    pub(crate) flags: i32,
    pub(crate) index_format: i32,
    pub(crate) vertex_format: i32,
    pub(crate) index_count: u32,
    pub(crate) vertex_count: u32,
    pub(crate) vertex_stride: u64,
    pub(crate) transform_present: bool,
    pub(crate) index_present: bool,
    pub(crate) vertex_present: bool,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(crate) struct SizeKey {
    pub(crate) top: bool,
    pub(crate) flags: i32,
    pub(crate) count: u32,
    pub(crate) instances_present: bool,
    pub(crate) shapes: Vec<TriangleKey>,
}

/// Direct-mapped bounded cache. Hash selects a slot, never establishes
/// identity: the entire ordered key must match. Collisions replace a slot,
/// and zero-result queries are never cached.
pub(crate) struct SizeCache {
    slots: Vec<Option<(SizeKey, [u64; 3])>>,
}

impl SizeCache {
    pub(crate) fn new(capacity: usize) -> Self {
        let mut slots = Vec::new();
        slots.resize_with(capacity.max(1), || None);
        Self { slots }
    }

    fn slot(&self, key: &SizeKey) -> usize {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hash);
        (hash.finish() % self.slots.len() as u64) as usize
    }

    pub(crate) fn get(&self, key: &SizeKey) -> Option<[u64; 3]> {
        self.slots[self.slot(key)].as_ref()
            .filter(|(saved, _)| saved == key).map(|(_, sizes)| *sizes)
    }

    pub(crate) fn insert(&mut self, key: SizeKey, sizes: [u64; 3]) {
        if sizes[0] == 0 { return; }
        let slot = self.slot(&key);
        self.slots[slot] = Some((key, sizes));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_has_hysteresis_and_requires_valid_budget() {
        let b = 7u64 << 30;
        assert!(!sparse_pressure(false, Some((b, b + (256 << 20) - 1))));
        assert!(sparse_pressure(false, Some((b, b + (256 << 20)))));
        assert!(sparse_pressure(true, Some((b, b + (128 << 20)))));
        assert!(!sparse_pressure(true, Some((b, b + (128 << 20) - 1))));
        assert!(!sparse_pressure(true, None));
        assert!(!sparse_pressure(true, Some((0, b))));
    }

    #[test]
    fn deadlines_keep_empty_sentinel_and_normal_grace() {
        assert_eq!(sparse_deadline(u64::MAX, true), u64::MAX);
        assert_eq!(sparse_deadline(3_000_000, false), 3_000_000);
        assert_eq!(sparse_deadline(3_000_000, true), 2_000_000);
        assert_eq!(sparse_deadline(20, true), 0);
    }

    #[test]
    fn early_work_is_bounded_in_bytes_and_scans() {
        let mut budget = EarlyBudget::default();
        for _ in 0..4 { assert!(budget.take(4 << 20)); }
        assert!(!budget.take(1));
        assert!(!budget.take(u64::MAX));
        for _ in 0..256 { assert!(budget.scan()); }
        assert!(!budget.scan());
    }

    fn key() -> SizeKey {
        SizeKey { top: false, flags: 1, count: 1, instances_present: false,
            shapes: vec![TriangleKey { flags: 1, index_format: 57, vertex_format: 6,
                index_count: 3, vertex_count: 3, vertex_stride: 12,
                transform_present: false, index_present: true, vertex_present: true }] }
    }

    #[test]
    fn exact_key_distinguishes_all_size_inputs() {
        let k = key();
        let mut c = SizeCache::new(1);
        c.insert(k.clone(), [1024, 256, 128]);
        assert_eq!(c.get(&k), Some([1024, 256, 128]));
        let mut variants = Vec::new();
        macro_rules! changed {
            ($field:ident, $value:expr) => {{
                let mut v = k.clone(); v.$field = $value; variants.push(v);
            }};
        }
        changed!(top, true); changed!(flags, 2); changed!(count, 2);
        changed!(instances_present, true); changed!(shapes, Vec::new());
        macro_rules! triangle {
            ($field:ident, $value:expr) => {{
                let mut v = k.clone(); v.shapes[0].$field = $value; variants.push(v);
            }};
        }
        triangle!(flags, 2); triangle!(index_format, 42); triangle!(vertex_format, 16);
        triangle!(index_count, 6); triangle!(vertex_count, 4); triangle!(vertex_stride, 16);
        triangle!(transform_present, true); triangle!(index_present, false);
        triangle!(vertex_present, false);
        for v in variants { assert_eq!(c.get(&v), None); }
    }

    #[test]
    fn collisions_replace_without_wrong_hits_and_failures_are_not_cached() {
        let a = key();
        let mut b = a.clone(); b.flags = 5;
        let mut c = SizeCache::new(1);
        c.insert(a.clone(), [8, 4, 2]);
        c.insert(b.clone(), [0, 0, 0]);
        assert_eq!(c.get(&a), Some([8, 4, 2]));
        assert_eq!(c.get(&b), None);
        c.insert(b.clone(), [16, 8, 4]);
        assert_eq!(c.get(&a), None);
        assert_eq!(c.get(&b), Some([16, 8, 4]));
    }

    #[test]
    fn geometry_order_is_part_of_the_key() {
        let mut a = key();
        let mut other = a.shapes[0].clone(); other.vertex_count += 1;
        a.shapes.push(other); a.count = 2;
        let mut b = a.clone(); b.shapes.reverse();
        let mut c = SizeCache::new(1);
        c.insert(a.clone(), [128, 256, 512]);
        assert_eq!(c.get(&b), None);
        assert_eq!(c.get(&a), Some([128, 256, 512]));
    }
}
