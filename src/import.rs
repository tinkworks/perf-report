//! Reads a file of runs, whichever tool wrote it: perf-report's own report, hyperfine's `--export-json`, or
//! Criterion's `estimates.json` and `sample.json`.
//!
//! What each file counts as is documented in `docs/report.md`.

use std::path::Path;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::report::{self, Better, Metric, Report, VERSION, plain};
use crate::stats::MAX_RUNS;

/// The files that are read, for an error about any other.
const READS: &str = "perf-report reads its own reports (docs/report.md), hyperfine's --export-json, and Criterion's estimates.json and \
                     sample.json";
/// The metric that hyperfine compares when it isn't told to take another.
const WALL_CLOCK: &str = "time_wall_clock";

/// Which tool wrote a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Own,
    Hyperfine,
    Criterion,
}

impl Format {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Own => "a perf-report report",
            Self::Hyperfine => "hyperfine's",
            Self::Criterion => "Criterion's",
        }
    }
}

/// Reads and checks the file at `path`: one report for each run in it.
pub(crate) fn read(path: &Path) -> Result<(Format, Vec<Report>), String> {
    parse(&report::read_bytes(path)?, || criterion_name(path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// `name` finds the name of the benchmark, which Criterion's files of numbers don't have in them.
fn parse(bytes: &[u8], name: impl FnOnce() -> Result<String, String>) -> Result<(Format, Vec<Report>), String> {
    report::check_size(bytes, "a file of runs")?;
    let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("not a report: {}. {READS}", plain(&e.to_string())))?;
    let has = |key: &str| value.get(key).is_some();
    // Two of the three: a report with one field missing is told which.
    if ["version", "machine", "metrics"].iter().filter(|key| has(key)).count() >= 2 {
        return Ok((Format::Own, vec![Report::parse(bytes)?]));
    }
    if value["results"].as_array().is_some_and(|results| results.iter().all(|result| result.get("command").is_some())) {
        return Ok((Format::Hyperfine, hyperfine(value)?));
    }
    let time = if has("iters") && has("times") {
        typed::<Sample>(value, "Criterion's sample.json")?.time()?
    } else if ["mean", "median", "std_dev"].iter().all(|key| value[key].get("point_estimate").is_some()) {
        typed::<Estimates>(value, "Criterion's estimates.json")?.time()
    } else {
        return Err(format!("not a file of runs: it looks like {}. {READS}", looks_like(&value)));
    };
    let metric = Metric { name: name()?, value: time, unit: "ns".into(), better: Better::Lower };
    Ok((Format::Criterion, vec![checked(vec![metric])?]))
}

fn typed<T: DeserializeOwned>(value: Value, what: &str) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| format!("looks like {what}, but can't be read: {}", plain(&e.to_string())))
}

/// One run, of a machine that the file doesn't name.
fn checked(metrics: Vec<Metric>) -> Result<Report, String> {
    let mut report = Report { version: VERSION, machine: None, metrics };
    report.check()?;
    Ok(report)
}

/// hyperfine's `--export-json`. Up to 1.x it has no `schema_version`, and the runs are `times`, in seconds. 2.0 has
/// version 2, with every metric of a run in `measurements`.
#[derive(Deserialize)]
struct Hyperfine {
    schema_version: Option<Value>,
    primary_metric: Option<String>,
    results: Vec<Benchmark>,
}

#[derive(Deserialize)]
struct Benchmark {
    command: String,
    name: Option<String>,
    times: Option<Vec<f64>>,
    measurements: Option<Vec<Value>>,
}

#[derive(Deserialize)]
struct Quantity {
    value: f64,
    unit: Option<String>,
}

fn hyperfine(value: Value) -> Result<Vec<Report>, String> {
    let file: Hyperfine = typed(value, "hyperfine's --export-json")?;
    if let Some(version) = file.schema_version.filter(|version| version.as_u64() != Some(2)) {
        return Err(format!(
            "hyperfine's schema_version {} is unknown, only 2 and files without one are read",
            plain(&version.to_string())
        ));
    }
    if file.results.is_empty() {
        return Err("hyperfine's file has no results: nothing was measured".into());
    }
    let primary = file.primary_metric.as_deref().unwrap_or(WALL_CLOCK);
    let mut runs: Vec<Vec<Metric>> = Vec::new();
    for benchmark in file.results {
        let mut name = benchmark.name.unwrap_or(benchmark.command);
        report::check_text("the name of a command", &name, report::MAX_NAME)
            .map_err(|e| format!("{e}: give it another with hyperfine's --command-name"))?;
        let values: Vec<(f64, &str)> = match (benchmark.times, benchmark.measurements) {
            (Some(times), None) => times.into_iter().map(|time| (time, "s")).collect(),
            (None, Some(measurements)) => {
                measurements.iter().map(|run| quantity(run, primary)).collect::<Result<_, _>>().map_err(|e| format!("{name:?}: {e}"))?
            }
            _ => return Err(format!("{name:?} has neither times nor measurements: its single runs are needed")),
        };
        if values.is_empty() {
            return Err(format!("{name:?} has no runs"));
        }
        if values.len() > MAX_RUNS {
            return Err(format!("{name:?} has {} runs, over the limit of {MAX_RUNS}: give hyperfine --runs {MAX_RUNS}", values.len()));
        }
        if primary != WALL_CLOCK {
            name = format!("{name}: {primary}");
        }
        runs.resize_with(runs.len().max(values.len()), Vec::new);
        for (run, (value, unit)) in runs.iter_mut().zip(values) {
            run.push(Metric { name: name.clone(), value, unit: unit.into(), better: Better::Lower });
        }
    }
    runs.into_iter().map(checked).collect()
}

/// The metric `primary` of a run in hyperfine 2's file, and its unit.
fn quantity(run: &Value, primary: &str) -> Result<(f64, &'static str), String> {
    let found = run.get(primary).ok_or_else(|| format!("a run has no {}", plain(primary)))?;
    let Quantity { value, unit } = Quantity::deserialize(found).map_err(|e| format!("{}: {}", plain(primary), plain(&e.to_string())))?;
    let unit = match unit.as_deref() {
        Some("second") => "s",
        Some("byte") => "B",
        // Its counters, such as instructions.
        None => "count",
        Some(other) => return Err(format!("{} is in the unknown unit {other:?}", plain(primary))),
    };
    Ok((value, unit))
}

/// Criterion's `estimates.json`, in nanoseconds.
#[derive(Deserialize)]
struct Estimates {
    mean: Estimate,
    slope: Option<Estimate>,
}

#[derive(Deserialize)]
struct Estimate {
    point_estimate: f64,
}

impl Estimates {
    /// The number that Criterion prints in the middle, which `run` takes as well.
    fn time(self) -> f64 {
        self.slope.unwrap_or(self.mean).point_estimate
    }
}

/// Criterion's `sample.json`: how many iterations each sample had, and how many nanoseconds they took.
#[derive(Deserialize)]
struct Sample {
    sampling_mode: SamplingMode,
    iters: Vec<f64>,
    times: Vec<f64>,
}

#[derive(Deserialize, PartialEq, Eq)]
enum SamplingMode {
    Linear,
    Flat,
}

impl Sample {
    /// The time of an iteration as Criterion estimates it: the slope of a line through zero, or the mean when every
    /// sample has the same number of iterations.
    fn time(&self) -> Result<f64, String> {
        if self.iters.is_empty() || self.iters.len() != self.times.len() {
            return Err(format!("{} iters and {} times: there must be one of each for a sample", self.iters.len(), self.times.len()));
        }
        if self.iters.iter().any(|&n| n <= 0.0) || self.times.iter().any(|&t| t < 0.0) {
            return Err("a sample without iterations, or with a negative time".into());
        }
        let pairs = || self.iters.iter().zip(&self.times);
        let (over, under) = if self.sampling_mode == SamplingMode::Linear {
            (pairs().map(|(n, t)| n * t).sum::<f64>(), pairs().map(|(n, _)| n * n).sum::<f64>())
        } else {
            (pairs().map(|(n, t)| t / n).sum(), pairs().map(|_| 1.0).sum())
        };
        Ok(over / under)
    }
}

/// The benchmark's name, from the `benchmark.json` that Criterion writes beside its numbers. It isn't guessed from the
/// path: two benchmarks taken for one would give a wrong answer.
fn criterion_name(path: &Path) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Id {
        full_id: String,
    }
    let beside = path.with_file_name("benchmark.json");
    let hint = "Criterion's numbers have their benchmark's name in the benchmark.json beside them, so keep its folder whole";
    let bytes = report::read_bytes(&beside).map_err(|e| format!("{hint}: {e}"))?;
    report::check_size(&bytes, "Criterion's benchmark.json").map_err(|e| format!("{hint}: {}: {e}", beside.display()))?;
    let id: Id = serde_json::from_slice(&bytes).map_err(|e| format!("{hint}: {}: {}", beside.display(), plain(&e.to_string())))?;
    Ok(id.full_id)
}

/// What a file that isn't read is, for the error.
fn looks_like(value: &Value) -> String {
    let has = |keys: &[&str]| keys.iter().all(|key| value.get(key).is_some());
    if has(&["full_id", "directory_name"]) {
        return "Criterion's benchmark.json, which has a name and no times: give the estimates.json beside it".into();
    }
    if has(&["mean", "median"]) && value["mean"].get("point_estimate").is_some() {
        return "Criterion's change/estimates.json, which has a change and no times: give the estimates.json of each run".into();
    }
    if has(&["context", "benchmarks"]) {
        return "Google Benchmark's output".into();
    }
    if has(&["machine_info", "benchmarks"]) {
        return "pytest-benchmark's output".into();
    }
    match value {
        Value::Object(fields) if fields.is_empty() => "an empty JSON object".into(),
        Value::Object(fields) => {
            let some: Vec<String> = fields.keys().take(5).map(|key| plain(&key.chars().take(40).collect::<String>())).collect();
            let more = if fields.len() > some.len() { ", ..." } else { "" };
            format!("a JSON object with the fields {}{more}", some.join(", "))
        }
        Value::Array(_) => "a JSON array".into(),
        _ => "a single JSON value".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HYPERFINE_1: &str = include_str!("../tests/fixtures/hyperfine-1.21/main.json");
    const HYPERFINE_2: &str = include_str!("../tests/fixtures/hyperfine-2.0/main.json");

    fn named(text: &str) -> Result<(Format, Vec<Report>), String> {
        parse(text.as_bytes(), || Ok("bench".into()))
    }

    fn err(text: &str) -> String {
        named(text).expect_err("should be refused")
    }

    /// The one value of a Criterion file, which must be in nanoseconds.
    fn criterion(text: &str) -> f64 {
        let (format, reports) = named(text).expect("Criterion's file");
        assert_eq!((format, reports.len(), reports[0].metrics.len()), (Format::Criterion, 1, 1));
        let metric = &reports[0].metrics[0];
        assert_eq!((metric.name.as_str(), metric.unit.as_str(), metric.better), ("bench", "ns", Better::Lower));
        metric.value
    }

    #[test]
    fn hyperfine_gives_a_run_for_each_time_in_seconds() {
        for (text, first, last) in
            [(HYPERFINE_1, 0.011_742_260_000_000_001, 0.011_814_772_000_000_001), (HYPERFINE_2, 0.011_586_048_000_000_002, 0.011_380_387)]
        {
            let (format, reports) = named(text).expect("hyperfine's file");
            assert_eq!(format, Format::Hyperfine);
            for report in &reports {
                let metrics: Vec<(&str, &str)> = report.metrics.iter().map(|m| (m.name.as_str(), m.unit.as_str())).collect();
                assert_eq!(metrics, [("sleep, short", "s"), ("seq 100000", "s")]);
                assert!(report.machine.is_none());
            }
            let value = |report: &Report| report.metrics[0].value;
            assert!((value(&reports[0]) - first).abs() < 1e-12, "{reports:?}");
            assert!((value(&reports[reports.len() - 1]) - last).abs() < 1e-12, "{reports:?}");
        }
    }

    #[test]
    fn hyperfine_2_compares_the_metric_it_was_told_to() {
        let primary = |name: &str| HYPERFINE_2.replace(r#""primary_metric": "time_wall_clock""#, &format!(r#""primary_metric": "{name}""#));
        let (_, reports) = named(&primary("memory_peak_resident")).expect("memory");
        let metric = &reports[0].metrics[0];
        assert_eq!((metric.name.as_str(), metric.unit.as_str()), ("sleep, short: memory_peak_resident", "B"));
        assert!((metric.value - 3_244_032.0).abs() < 0.5);
        assert!(err(&primary("instructions")).contains("a run has no instructions"));
        // A counter has no unit.
        let (_, reports) = named(&primary("instructions").replace("time_user", "instructions").replace(r#""unit": "second""#, r#""x": 1"#))
            .expect("instructions");
        assert_eq!(reports[0].metrics[0].unit, "count");
        assert!(err(&HYPERFINE_2.replace(r#""unit": "second""#, r#""unit": "hour""#)).contains("unknown unit \"hour\""));
        assert!(err(&HYPERFINE_2.replace(r#""schema_version": 2"#, r#""schema_version": 3"#)).contains("schema_version 3 is unknown"));
    }

    #[test]
    fn hyperfine_without_usable_runs_is_refused() {
        let times = |times: &str| format!(r#"{{"results":[{{"command":"a","times":[{times}]}}]}}"#);
        assert!(named(&times(&["1"; MAX_RUNS].join(","))).is_ok());
        let message = err(&times(&["1"; MAX_RUNS + 1].join(",")));
        assert!(message.contains("\"a\" has 21 runs, over the limit of 20"), "{message}");
        assert!(err(&times("")).contains("has no runs"));
        assert!(err(&times("-1")).contains("negative"));
        assert!(err(&times("null")).contains("looks like hyperfine's --export-json, but can't be read"));
        assert!(err(r#"{"results":[]}"#).contains("no results"));
        assert!(err(r#"{"results":[{"command":"a","mean":1}]}"#).contains("neither times nor measurements"));
        assert!(err(r#"{"results":[{"command":"a","times":[1]},{"command":"a","times":[1]}]}"#).contains("appears twice"));
        assert!(err(&times("1").replace(r#""a""#, r#""a\nb""#)).contains("--command-name"));
    }

    #[test]
    fn both_files_of_a_criterion_run_give_the_time_it_prints() {
        for (estimates, sample, statistic) in [
            (
                include_str!("../tests/fixtures/criterion-0.8/sum/main-1/estimates.json"),
                include_str!("../tests/fixtures/criterion-0.8/sum/main-1/sample.json"),
                "slope",
            ),
            (
                include_str!("../tests/fixtures/criterion-0.8/sort/reversed/1000/main-1/estimates.json"),
                include_str!("../tests/fixtures/criterion-0.8/sort/reversed/1000/main-1/sample.json"),
                "mean",
            ),
        ] {
            let raw: Value = serde_json::from_str(estimates).expect("JSON");
            let printed = raw[statistic]["point_estimate"].as_f64().expect("estimate");
            assert!((criterion(estimates) / printed - 1.0).abs() < 1e-12, "{statistic}");
            assert!((criterion(sample) / printed - 1.0).abs() < 1e-12, "{statistic}: {} and {printed}", criterion(sample));
        }
    }

    #[test]
    fn a_broken_sample_is_refused() {
        let sample = |iters: &str, times: &str| err(&format!(r#"{{"sampling_mode":"Flat","iters":[{iters}],"times":[{times}]}}"#));
        assert!(sample("", "").contains("0 iters and 0 times"));
        assert!(sample("1,2", "1").contains("2 iters and 1 times"));
        assert!(sample("0", "1").contains("without iterations"));
        assert!(sample("1", "-1").contains("negative time"));
        assert!(err(r#"{"sampling_mode":"Other","iters":[1],"times":[1]}"#).contains("looks like Criterion's sample.json"));
    }

    #[test]
    fn another_file_is_told_what_it_looks_like_and_what_is_read() {
        let change = r#"{"mean":{"point_estimate":0.01},"median":{"point_estimate":0.02}}"#;
        for (text, looks) in [
            (include_str!("../tests/fixtures/criterion-0.8/sum/main-1/benchmark.json"), "Criterion's benchmark.json"),
            (change, "Criterion's change/estimates.json"),
            (r#"{"context":{},"benchmarks":[]}"#, "Google Benchmark's"),
            (r#"{"machine_info":{},"benchmarks":[],"version":"5.1.0"}"#, "pytest-benchmark's"),
            (r#"{"metrics":{},"b\u001b[31m":1}"#, "a JSON object with the fields b\\u{1b}[31m, metrics."),
            (r#"{"a":1,"b":1,"c":1,"d":1,"e":1,"f":1}"#, "the fields a, b, c, d, e, ..."),
            ("{}", "an empty JSON object"),
            ("[1,2]", "a JSON array"),
            ("7", "a single JSON value"),
            ("mean: 7", "not a report"),
        ] {
            let message = err(text);
            assert!(message.contains(looks), "{message}");
            for read in ["docs/report.md", "hyperfine's --export-json", "estimates.json", "sample.json"] {
                assert!(message.contains(read), "{message}");
            }
        }
        // A report of its own that lacks a field is told which.
        assert!(err(r#"{"machine":{},"metrics":[]}"#).contains("missing field `version`"));
    }
}
