//! The limits a project sets: how much worse a metric may get before `compare` fails.
//!
//! The format is documented in the README; `docs/example-limits.json` is an example that a test reads.

use std::path::Path;

use serde::Deserialize;

use crate::report::{self, Better, MAX_METRICS, plain};
use crate::stats::Verdict;

/// The only version of the format that exists.
const VERSION: u64 = 1;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Limit {
    /// The metric's name, exactly as in the reports.
    pub(crate) name: String,
    /// How much worse it may get, in percent of main.
    pub(crate) percent: f64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Limits {
    version: u64,
    pub(crate) limits: Vec<Limit>,
}

/// What a limit says about its metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Kept,
    Crossed,
    CantTell,
}

impl Limits {
    /// Reads and checks the limits at `path`. The error says what is wrong with them.
    pub(crate) fn read(path: &Path) -> Result<Self, String> {
        report::read_bytes(path).and_then(|bytes| Self::parse(&bytes).map_err(|e| format!("{}: {e}", path.display())))
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        report::check_size(bytes, "a limits file")?;
        let limits: Self = serde_json::from_slice(bytes).map_err(|e| format!("not a limits file: {}", plain(&e.to_string())))?;
        if limits.version != VERSION {
            return Err(format!("version {} is unknown, only {VERSION} is read", limits.version));
        }
        if limits.limits.is_empty() {
            return Err("no limits: a file with nothing in it limits nothing".into());
        }
        if limits.limits.len() > MAX_METRICS {
            return Err(format!("{} limits, at most {MAX_METRICS}", limits.limits.len()));
        }
        for (i, limit) in limits.limits.iter().enumerate() {
            report::check_text(&format!("limits[{i}].name"), &limit.name, report::MAX_NAME)?;
            let Limit { name, percent } = limit;
            if !percent.is_finite() || *percent < 0.0 {
                return Err(format!("limit for {name:?}: {percent} is not a percentage of 0 or more"));
            }
            if limits.limits[..i].iter().any(|earlier| earlier.name == *name) {
                return Err(format!("limit for {name:?} appears twice"));
            }
        }
        Ok(limits)
    }

    pub(crate) fn of(&self, name: &str) -> Option<&Limit> {
        self.limits.iter().find(|limit| limit.name == name)
    }
}

impl Limit {
    /// Only a metric that is really slower can cross its limit. `percent` is how much more the change is than main,
    /// as printed; `None` if main's median is 0, and then any amount is more than every percentage of it.
    pub(crate) fn judge(&self, verdict: Verdict, better: Better, percent: Option<f64>) -> Outcome {
        match verdict {
            Verdict::CantTell => Outcome::CantTell,
            Verdict::Faster | Verdict::NoRealDifference => Outcome::Kept,
            Verdict::Slower => {
                let worse = percent.map(|p| if better == Better::Lower { p } else { -p });
                // 100 to 110 is 10.000000000000009% in `f64`, and not over a limit of 10%.
                let rounding = (100.0 + self.percent) * 1e-12;
                if worse.is_none_or(|worse| worse > self.percent + rounding) { Outcome::Crossed } else { Outcome::Kept }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(text: &str) -> String {
        Limits::parse(text.as_bytes()).expect_err("should be refused")
    }

    #[test]
    fn reads_the_documented_example() {
        let limits = Limits::parse(include_bytes!("../docs/example-limits.json")).expect("example");
        assert_eq!(limits.limits.len(), 2);
        assert!(limits.of("parse_large_file").is_some_and(|limit| (limit.percent - 10.0).abs() < f64::EPSILON));
        assert!(limits.of("parse").is_none(), "a name is matched whole");
    }

    #[test]
    fn a_file_that_limits_nothing_or_says_it_wrong_is_refused() {
        let with = |limits: &str| format!(r#"{{"version":1,"limits":[{limits}]}}"#);
        assert!(err("{").contains("not a limits file"));
        assert!(err(r#"{"version":2,"limits":[]}"#).contains("version 2 is unknown"));
        assert!(err(&with("")).contains("no limits"));
        assert!(err(&with(r#"{"name":"a","percent":-1}"#)).contains("not a percentage of 0 or more"));
        assert!(err(&with(r#"{"name":"a","percent":1e999}"#)).contains("not a limits file"));
        assert!(err(&with(r#"{"name":" ","percent":1}"#)).contains("limits[0].name is empty"));
        assert!(err(&with(r#"{"name":"a","percent":1},{"name":"a","percent":2}"#)).contains("appears twice"));
        assert!(err(&with(r#"{"name":"a","percent":1,"max":2}"#)).contains("unknown field"));
        let many: Vec<String> = (0..=MAX_METRICS).map(|i| format!(r#"{{"name":"m{i}","percent":1}}"#)).collect();
        assert!(err(&with(&many.join(","))).contains("at most"));
        let big = vec![b' '; usize::try_from(report::MAX_BYTES).expect("fits") + 1];
        assert!(Limits::parse(&big).expect_err("too large").contains("larger"));
    }

    #[test]
    fn only_a_slower_metric_past_its_limit_crosses_it() {
        let limit = Limit { name: "a".into(), percent: 10.0 };
        let slower = |better, percent| limit.judge(Verdict::Slower, better, percent);
        assert_eq!(slower(Better::Lower, Some(10.1)), Outcome::Crossed);
        assert_eq!(slower(Better::Lower, Some((110.0 / 100.0 - 1.0) * 100.0)), Outcome::Kept, "at the limit is not over it");
        assert_eq!(slower(Better::Higher, Some(-10.1)), Outcome::Crossed);
        assert_eq!(slower(Better::Higher, Some(-9.9)), Outcome::Kept);
        assert_eq!(slower(Better::Lower, None), Outcome::Crossed, "from 0 to more is over any percentage");
        assert_eq!(limit.judge(Verdict::CantTell, Better::Lower, Some(900.0)), Outcome::CantTell);
        assert_eq!(limit.judge(Verdict::NoRealDifference, Better::Lower, Some(900.0)), Outcome::Kept);
        assert_eq!(limit.judge(Verdict::Faster, Better::Higher, Some(900.0)), Outcome::Kept);
    }
}
