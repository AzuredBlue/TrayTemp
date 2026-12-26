//! Since-start temperature statistics. Platform-neutral.

/// A temperature in °C, rounded for display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Temp {
    Whole(i32),
    /// In tenths of a degree, shown with one decimal.
    Tenths(i32),
}

impl Temp {
    pub fn new(celsius: f64, decimals: bool) -> Temp {
        if decimals {
            Temp::Tenths((celsius * 10.0).round() as i32)
        } else {
            Temp::Whole(celsius.round() as i32)
        }
    }
}

impl std::fmt::Display for Temp {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Temp::Whole(v) => write!(f, "{v}"),
            // Sensor values are positive (see `valid_temp`).
            Temp::Tenths(v) => write!(f, "{}.{}", v / 10, v % 10),
        }
    }
}

/// Rounded values for display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub cur: Temp,
    pub min: Temp,
    pub max: Temp,
    pub avg: Temp,
}

/// Running statistics over every sample pushed since start.
#[derive(Default)]
pub struct Stats {
    cur: f32,
    min: f32,
    max: f32,
    sum: f64,
    count: u64,
}

impl Stats {
    /// Records one sample. Does not allocate.
    pub fn push(&mut self, celsius: f32) {
        if self.count == 0 {
            self.min = celsius;
            self.max = celsius;
        } else {
            self.min = self.min.min(celsius);
            self.max = self.max.max(celsius);
        }
        self.cur = celsius;
        self.sum += f64::from(celsius);
        self.count += 1;
    }

    /// Rounded summary, or `None` before the first sample.
    pub fn summary(&self, decimals: bool) -> Option<Summary> {
        if self.count == 0 {
            return None;
        }
        let temp = |c| Temp::new(c, decimals);
        Some(Summary {
            cur: temp(self.cur.into()),
            min: temp(self.min.into()),
            max: temp(self.max.into()),
            avg: temp(self.sum / self.count as f64),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(cur: i32, min: i32, max: i32, avg: i32) -> Option<Summary> {
        let [cur, min, max, avg] = [cur, min, max, avg].map(Temp::Whole);
        Some(Summary { cur, min, max, avg })
    }

    #[test]
    fn tracks_min_max_avg_current() {
        let mut s = Stats::default();
        for t in [50.0, 40.0, 60.0] {
            s.push(t);
        }
        assert_eq!(s.summary(false), whole(60, 40, 60, 50));
    }

    #[test]
    fn rounds_for_display_only() {
        let mut s = Stats::default();
        s.push(54.4);
        s.push(54.6);
        assert_eq!(s.summary(false), whole(55, 54, 55, 55));
    }

    #[test]
    fn one_decimal() {
        for (c, text) in [(38.125, "38.1"), (32.0, "32.0"), (5.06, "5.1"), (99.96, "100.0")] {
            assert_eq!(Temp::new(c, true).to_string(), text);
        }
    }
}
