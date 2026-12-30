//! Optional cap for the direct, parallel repair scan only.
//! All sizes come from the existing list of worksheet ZIP members.
//! A short worksheet stays intact. An already sampled worksheet can give
//! up part of each window when the whole job is small.
use super::LIMIT;

const WINDOWS: u64 = 8;
const MIN_WINDOW: u64 = 32 << 10;
const MAX_WINDOW: u64 = LIMIT as u64 / WINDOWS;

pub(crate) fn width(sizes: impl Iterator<Item = u64>) -> usize {
    let (mut total, mut small, mut sampled) = (0u64, 0u64, 0u64);
    for size in sizes {
        total = total.saturating_add(size);
        if size <= LIMIT as u64 {
            small = small.saturating_add(size);
        } else {
            sampled += 1;
        }
    }
    if sampled == 0 {
        return MAX_WINDOW as usize;
    }
    // A byte target, not a time guarantee. Leave headroom for formula
    // decoding and fixed costs. Keep eight separated locations, even at
    // the floor. Never expand the 1 MiB maximum per sampled worksheet.
    let per_part = (total / 4).saturating_sub(small) / sampled;
    (per_part / WINDOWS).clamp(MIN_WINDOW, MAX_WINDOW) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_with_workload_and_keep_short_members_intact() {
        let m = LIMIT as u64;
        assert_eq!(width([m / 2, m, 0].into_iter()), 128 << 10);
        assert_eq!(width([m + 1].into_iter()), 32 << 10);
        assert_eq!(width([2 * m].into_iter()), 64 << 10);
        assert_eq!(width([2 * m, 2 * m].into_iter()), 64 << 10);
        assert_eq!(width([2 * m, m / 2].into_iter()), 32 << 10);
        assert_eq!(width([m / 2, 2 * m].into_iter()), 32 << 10);
        assert_eq!(width([3 * m].into_iter()), 96 << 10);
        assert_eq!(width([4 * m, 4 * m].into_iter()), 128 << 10);
        assert_eq!(width([u64::MAX, m + 1].into_iter()), 128 << 10);
    }
}
