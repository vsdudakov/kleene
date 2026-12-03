//! Source progress is measured in new lines of the same file revision, not in
//! syntactically different tool arguments.
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct SourceCoverage {
    files: BTreeMap<String, Revision>,
}
#[derive(Default)]
struct Revision {
    digest: Vec<u8>,
    ranges: Vec<(usize, usize)>,
}
impl SourceCoverage {
    pub fn observe(&mut self, path: &str, text: &str, first: usize, last: usize) -> bool {
        let revision = Sha256::digest(text.as_bytes()).to_vec();
        let entry = self.files.entry(path.into()).or_default();
        if entry.digest != revision {
            *entry = Revision { digest: revision, ranges: Vec::new() };
        }
        let novel = !entry.ranges.iter().any(|&(a, b)| a <= first && b >= last);
        entry.ranges.push((first, last));
        entry.ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for &(a, b) in &entry.ranges {
            if let Some(previous) = merged.last_mut()
                && a <= previous.1.saturating_add(1)
            {
                previous.1 = previous.1.max(b);
            } else {
                merged.push((a, b));
            }
        }
        entry.ranges = merged;
        novel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlapping_ranges_and_changed_spelling_do_not_create_progress() {
        let mut seen = SourceCoverage::default();
        assert!(seen.observe("setup.rs", "revision one", 1, 200));
        assert!(seen.observe("setup.rs", "revision one", 190, 400));
        assert!(seen.observe("setup.rs", "revision one", 401, 563));
        assert!(!seen.observe("setup.rs", "revision one", 108, 297));
        assert!(!seen.observe("setup.rs", "revision one", 350, 469));
        assert!(!seen.observe("setup.rs", "revision one", 1, 563));
        assert!(seen.observe("setup.rs", "revision two", 108, 297));
    }
}
