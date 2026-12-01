//! Statistics of benchmark runs: pass rates with Wilson intervals, pass@k,
//! time percentiles, and whether two results differ beyond the noise.

/// A 95 % Wilson score interval for `passes` out of `runs`.
pub fn wilson(passes: usize, runs: usize) -> (f64, f64) {
    if runs == 0 {
        return (0.0, 1.0);
    }
    let z = 1.96_f64;
    let n = runs as f64;
    let p = passes as f64 / n;
    let denominator = 1.0 + z * z / n;
    let centre = (p + z * z / (2.0 * n)) / denominator;
    let half = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt() / denominator;
    ((centre - half).max(0.0), (centre + half).min(1.0))
}

/// The unbiased pass@k for one task run `n` times with `c` passes:
/// the chance that at least one of `k` runs drawn from them passes.
pub fn pass_at_k(n: usize, c: usize, k: usize) -> f64 {
    if k > n {
        return if c > 0 { 1.0 } else { 0.0 };
    }
    if n - c < k {
        return 1.0;
    }
    // 1 - C(n-c, k) / C(n, k), as a product to stay in range.
    let mut fail = 1.0;
    for i in 0..k {
        fail *= (n - c - i) as f64 / (n - i) as f64;
    }
    1.0 - fail
}

pub fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

/// The `q` quantile (0..=1) by linear interpolation.
pub fn quantile(values: &[f64], q: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let (lo, hi) = (at.floor() as usize, at.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (at - lo as f64)
}

/// A small deterministic generator (xorshift), so shuffles and bootstraps
/// can be repeated from their recorded seed.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.max(1))
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i + 1);
            items.swap(i, j);
        }
    }
}

/// A 95 % bootstrap interval of `mean(b) - mean(a)`.
pub fn bootstrap_difference(a: &[f64], b: &[f64], rounds: usize, seed: u64) -> (f64, f64) {
    if a.is_empty() || b.is_empty() {
        return (f64::NEG_INFINITY, f64::INFINITY);
    }
    let mut rng = Rng::new(seed);
    let mut diffs: Vec<f64> = (0..rounds)
        .map(|_| {
            let ma = mean(&(0..a.len()).map(|_| a[rng.below(a.len())]).collect::<Vec<_>>());
            let mb = mean(&(0..b.len()).map(|_| b[rng.below(b.len())]).collect::<Vec<_>>());
            mb - ma
        })
        .collect();
    diffs.sort_by(f64::total_cmp);
    (quantile(&diffs, 0.025), quantile(&diffs, 0.975))
}

/// Whether two pass rates differ beyond the noise: their Wilson intervals do not overlap.
pub fn rates_differ(a: (usize, usize), b: (usize, usize)) -> bool {
    let (alo, ahi) = wilson(a.0, a.1);
    let (blo, bhi) = wilson(b.0, b.1);
    ahi < blo || bhi < alo
}

/// Whether two sets of times differ beyond the noise: the bootstrap interval of the difference excludes zero.
pub fn times_differ(a: &[f64], b: &[f64]) -> bool {
    let (lo, hi) = bootstrap_difference(a, b, 2000, 7);
    lo > 0.0 || hi < 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn wilson_matches_known_values() {
        let (lo, hi) = wilson(10, 30);
        assert!(close(lo, 0.1923) && close(hi, 0.5122), "{lo} {hi}");
        assert_eq!(wilson(0, 0), (0.0, 1.0));
        let (lo, hi) = wilson(9, 9);
        assert!(close(hi, 1.0) && lo > 0.66 && lo < 0.71, "{lo}");
    }

    #[test]
    fn pass_at_k_is_the_unbiased_estimator() {
        assert!(close(pass_at_k(2, 1, 1), 0.5));
        assert!(close(pass_at_k(2, 1, 2), 1.0));
        assert!(close(pass_at_k(5, 2, 2), 0.7));
        assert!(close(pass_at_k(3, 0, 2), 0.0));
        assert!(close(pass_at_k(1, 1, 3), 1.0));
    }

    #[test]
    fn quantiles_and_means() {
        let v = [4.0, 1.0, 3.0, 2.0];
        assert!(close(mean(&v), 2.5));
        assert!(close(quantile(&v, 0.5), 2.5));
        assert!(close(quantile(&v, 0.9), 3.7));
        assert!(close(quantile(&[], 0.5), 0.0));
    }

    #[test]
    fn differences_beyond_the_noise() {
        assert!(rates_differ((2, 30), (25, 30)));
        assert!(!rates_differ((10, 30), (12, 30)));
        let fast: Vec<f64> = (0..20).map(|i| 5.0 + f64::from(i % 3)).collect();
        let slow: Vec<f64> = (0..20).map(|i| 30.0 + f64::from(i % 5)).collect();
        assert!(times_differ(&fast, &slow));
        assert!(!times_differ(&fast, &fast));
        let mut items = [1, 2, 3, 4, 5];
        Rng::new(3).shuffle(&mut items);
        let mut again = [1, 2, 3, 4, 5];
        Rng::new(3).shuffle(&mut again);
        assert_eq!(items, again, "a seed repeats its shuffle");
    }
}
