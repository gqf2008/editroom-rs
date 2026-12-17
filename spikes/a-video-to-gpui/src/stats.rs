//! Percentiles over collected samples. Kept dependency-free: sort, index.

/// Percentiles and mean of one measured stage, in milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Summary {
    pub n: u64,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

impl Summary {
    pub fn of(values: &[f64]) -> Self {
        if values.is_empty() {
            return Self::default();
        }
        let mut sorted = values.to_vec();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let at = |q: f64| -> f64 {
            let idx = ((sorted.len() as f64 - 1.0) * q).round() as usize;
            sorted[idx.min(sorted.len() - 1)]
        };
        Self {
            n: values.len() as u64,
            mean: values.iter().sum::<f64>() / values.len() as f64,
            p50: at(0.50),
            p95: at(0.95),
            p99: at(0.99),
            max: sorted[sorted.len() - 1],
        }
    }
}

/// Collects one value per frame for a stage.
#[derive(Clone, Debug, Default)]
pub struct Samples {
    values: Vec<f64>,
}

impl Samples {
    pub fn push(&mut self, value: f64) {
        self.values.push(value);
    }

    pub fn summary(&self) -> Summary {
        Summary::of(&self.values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_of_an_odd_run() {
        let summary = Summary::of(&[5.0, 1.0, 3.0, 2.0, 4.0]);
        assert_eq!(summary.n, 5);
        assert_eq!(summary.mean, 3.0);
        assert_eq!(summary.p50, 3.0);
        assert_eq!(summary.p99, 5.0);
        assert_eq!(summary.max, 5.0);
    }

    /// With an even number of samples the nearest-rank median rounds up to
    /// the larger of the two middle values.
    #[test]
    fn percentiles_of_an_even_run() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        let summary = Summary::of(&values);
        assert_eq!(summary.n, 100);
        assert_eq!(summary.mean, 50.5);
        assert_eq!(summary.p50, 51.0);
        assert_eq!(summary.p95, 95.0);
        assert_eq!(summary.p99, 99.0);
        assert_eq!(summary.max, 100.0);
    }

    #[test]
    fn no_samples_give_zeroes() {
        let summary = Summary::of(&[]);
        assert_eq!(summary.n, 0);
        assert_eq!(summary.p50, 0.0);
        assert_eq!(summary.max, 0.0);
    }

    #[test]
    fn samples_summarise_in_the_order_they_came() {
        let mut samples = Samples::default();
        samples.push(2.0);
        samples.push(4.0);
        let summary = samples.summary();
        assert_eq!(summary.n, 2);
        assert_eq!(summary.mean, 3.0);
    }
}
