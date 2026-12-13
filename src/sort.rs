//! Thin helper for deterministic slice sorting used by the vendored rich_editor kernel.
pub(crate) fn sort_by_key<T, K: Ord>(slice: &mut [T], f: impl FnMut(&T) -> K) {
    slice.sort_by_key(f);
}
