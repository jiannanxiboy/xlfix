//! A second ceiling for parallel CLI inspection. With few sheets the largest
//! member dominates the original worker's time. Use at most an eighth of
//! that member as the per-job allowance, divided among the same eight windows.
//! A short member is still observed as-is.
use super::{LIMIT, quick};

pub(crate) fn width(sizes: impl Iterator<Item = u64>) -> usize {
    let mut largest = 0;
    let budget = quick::width(sizes.inspect(|&size| largest = largest.max(size)));
    if largest <= LIMIT as u64 {
        return budget;
    }
    (budget as u64).min(largest / 8 / 8) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_work_on_the_largest_parallel_job() {
        let m = LIMIT as u64;
        assert_eq!(width([0, m].into_iter()), 128 << 10);
        assert_eq!(width([m + 1].into_iter()), 16 << 10);
        assert_eq!(width([2 * m].into_iter()), 32 << 10);
        assert_eq!(width([m / 2, 2 * m].into_iter()), 32 << 10);
        assert_eq!(width([m, m, 4 * m].into_iter()), 32 << 10);
        assert_eq!(width([4 * m, m, m].into_iter()), 32 << 10);
        assert_eq!(width([4 * m].into_iter()), 64 << 10);
        assert_eq!(width([8 * m].into_iter()), 128 << 10);
        assert_eq!(width([u64::MAX].into_iter()), 128 << 10);
    }
}
