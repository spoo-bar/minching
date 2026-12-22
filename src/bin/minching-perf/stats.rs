/// A build this much slower than the baseline blocks the release.
const ALLOWED_RATIO: f64 = 1.10;

pub fn median(values: &[f64]) -> f64 {
    let sorted = sorted(values);
    let middle = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    }
}

/// The smallest value that at least 95% of the values do not exceed.
pub fn p95(values: &[f64]) -> f64 {
    let rank = (values.len() as f64 * 0.95).ceil() as usize;
    sorted(values)[rank - 1]
}

/// How much slower the new build is. 1.0 means the same speed.
pub struct Comparison {
    pub ratio: f64,
    /// The 95% interval of the ratio.
    pub low: f64,
    pub high: f64,
}

impl Comparison {
    /// Takes one value per launch, because keys typed in the same launch are not independent.
    pub fn new(new: &[f64], baseline: &[f64]) -> Self {
        const RESAMPLES: usize = 1000;
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let mut ratios: Vec<f64> = (0..RESAMPLES)
            .map(|_| median(&random.resample(new)) / median(&random.resample(baseline)))
            .collect();
        ratios.sort_by(f64::total_cmp);
        Self {
            ratio: median(new) / median(baseline),
            low: ratios[RESAMPLES * 25 / 1000],
            high: ratios[RESAMPLES * 975 / 1000 - 1],
        }
    }

    /// Fails a build when its median is over the limit and the whole interval is above 1.0.
    ///
    /// The first half alone would fail identical builds whenever a noisy machine moves a median by
    /// 10%. Asking for the whole interval above 1.10 would let a real 15% slowdown through on that
    /// same machine. Together, identical builds fail about once in 50 comparisons at most however
    /// noisy it is, and hardly ever on a normal one.
    pub fn is_regression(&self) -> bool {
        self.ratio > ALLOWED_RATIO && self.low > 1.0
    }
}

fn sorted(values: &[f64]) -> Vec<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted
}

/// xorshift64. A fixed seed gives the same verdict for the same measurements.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn resample(&mut self, values: &[f64]) -> Vec<f64> {
        let len = values.len() as u64;
        values
            .iter()
            .map(|_| values[(self.next() % len) as usize])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRIALS: usize = 100;
    const LAUNCHES: usize = 20;

    /// Launch times around `centre`: `noise` is their spread, and one in ten hits a slow moment.
    fn launches(random: &mut Random, centre: f64, noise: f64) -> Vec<f64> {
        let mut unit = || random.next() as f64 / u64::MAX as f64;
        (0..LAUNCHES)
            .map(|_| {
                let bell = (0..12).map(|_| unit()).sum::<f64>() - 6.0;
                let hiccup = if unit() < 0.1 { 1.5 } else { 1.0 };
                centre * (1.0 + noise * bell).max(0.1) * hiccup
            })
            .collect()
    }

    /// How many of `TRIALS` comparisons fail a build that is `ratio` as slow as the baseline.
    fn failures(ratio: f64, noise: f64) -> usize {
        let mut random = Random(42);
        (0..TRIALS)
            .filter(|_| {
                let new = launches(&mut random, 150.0 * ratio, noise);
                let baseline = launches(&mut random, 150.0, noise);
                Comparison::new(&new, &baseline).is_regression()
            })
            .count()
    }

    #[test]
    fn a_real_15_percent_slowdown_fails() {
        assert!(failures(1.15, 0.05) >= TRIALS * 95 / 100);
        assert!(failures(1.30, 0.10) >= TRIALS * 95 / 100);
    }

    #[test]
    fn identical_builds_rarely_fail() {
        assert_eq!(failures(1.0, 0.05), 0);
        assert!(failures(1.0, 0.10) <= TRIALS * 2 / 100);
        assert!(failures(1.0, 0.25) <= TRIALS * 5 / 100);
    }

    #[test]
    fn a_small_slowdown_is_reported_but_passes() {
        let baseline = [100.0, 101.0, 99.0, 100.0, 100.5];
        let new = baseline.map(|time| time * 1.05);
        let comparison = Comparison::new(&new, &baseline);
        assert!((comparison.ratio - 1.05).abs() < 1e-9);
        assert!(comparison.low > 1.0 && comparison.high < 1.10);
        assert!(!comparison.is_regression());
    }

    #[test]
    fn a_faster_build_passes() {
        assert_eq!(failures(0.8, 0.05), 0);
    }

    #[test]
    fn median_and_p95() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), 2.5);
        let hundred: Vec<f64> = (1..=100).rev().map(f64::from).collect();
        assert_eq!(p95(&hundred), 95.0);
        assert_eq!(p95(&[7.0]), 7.0);
    }
}
