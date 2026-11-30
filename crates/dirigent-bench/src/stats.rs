//! Summary statistics over raw samples. Percentiles are computed from the sorted samples, never estimated.

/// The nearest-rank percentile of already sorted samples.
///
/// `p` is clamped to `0.0..=100.0`. Returns `None` when there are no samples.
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "sample counts are far below 2^53, and the nearest rank is a small non-negative integer"
)]
pub fn percentile_sorted(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let p = p.clamp(0.0, 100.0);
    let rank = (p / 100.0 * sorted.len() as f64).ceil() as usize;
    let index = rank.clamp(1, sorted.len()) - 1;
    sorted.get(index).copied()
}

/// Sorts `samples` in place and returns the nearest-rank percentile `p`, or `None` when there are no samples.
#[must_use]
pub fn percentile(samples: &mut [f64], p: f64) -> Option<f64> {
    samples.sort_by(f64::total_cmp);
    percentile_sorted(samples, p)
}

/// The median (50th percentile) of `samples`, sorting them in place.
#[must_use]
pub fn median(samples: &mut [f64]) -> Option<f64> {
    percentile(samples, 50.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_percentiles_are_exact() {
        let mut samples: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&mut samples, 50.0), Some(50.0));
        assert_eq!(percentile(&mut samples, 95.0), Some(95.0));
        assert_eq!(percentile(&mut samples, 99.0), Some(99.0));
        assert_eq!(percentile(&mut samples, 100.0), Some(100.0));
    }

    #[test]
    fn percentile_sorts_unsorted_input() {
        let mut samples = vec![5.0, 1.0, 3.0];
        assert_eq!(median(&mut samples), Some(3.0));
        assert_eq!(samples, vec![1.0, 3.0, 5.0]);
    }

    #[test]
    fn empty_input_has_no_percentile() {
        assert_eq!(percentile(&mut [], 50.0), None);
    }

    #[test]
    fn single_sample_is_every_percentile() {
        let mut samples = vec![7.5];
        assert_eq!(percentile(&mut samples, 1.0), Some(7.5));
        assert_eq!(percentile(&mut samples, 99.0), Some(7.5));
    }
}
