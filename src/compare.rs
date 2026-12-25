//! `compare`: several runs of a change against several of main.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::PathBuf;

use crate::import::{self, Format};
use crate::limits::{Limit, Limits, Outcome};
use crate::report::{Better, Machine, Report};
use crate::stats::{self, Decision, MAX_RUNS, More, Range, Samples, Verdict};

/// Why there is no comparison, and the exit code that says so.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// No answer: input missing, unreadable, broken or too large, or nothing to compare.
    NoAnswer(String),
    /// The runs were taken on different kinds of machine.
    OtherMachine(String),
}

impl Failure {
    pub(crate) fn code(&self) -> u8 {
        match self {
            Self::NoAnswer(_) => 2,
            Self::OtherMachine(_) => 3,
        }
    }

    pub(crate) fn message(&self) -> &str {
        let (Self::NoAnswer(m) | Self::OtherMachine(m)) = self;
        m
    }
}

/// A report and the file it was read from.
pub(crate) type Run = (PathBuf, Report);

struct Side {
    name: &'static str,
    runs: Vec<Run>,
}

/// Reads the runs of main and of the change. How many files there are, and that none is named twice,
/// is checked before any is read, so that a long list is not read.
pub(crate) fn read_runs(main: &[PathBuf], change: &[PathBuf]) -> Result<(Vec<Run>, Vec<Run>), Failure> {
    check_count("files", "main", main.len())?;
    check_count("files", "the change", change.len())?;
    check_distinct(main, change)?;
    let (main, change) = (read_side(main)?, read_side(change)?);
    let format = check_one_tool(&main, &change)?;
    Ok((into_runs(format, main), into_runs(format, change)))
}

/// A file, the tool that wrote it, and the runs in it.
struct Input {
    path: PathBuf,
    format: Format,
    reports: Vec<Report>,
}

fn read_side(paths: &[PathBuf]) -> Result<Vec<Input>, Failure> {
    paths
        .iter()
        .map(|path| import::read(path).map(|(format, reports)| Input { path: path.clone(), format, reports }))
        .collect::<Result<_, _>>()
        .map_err(Failure::NoAnswer)
}

/// Files of two tools don't measure the same thing, and only perf-report's own name the machine. Criterion writes the
/// numbers of one run into two files that are both read: given both, one run would count as two.
fn check_one_tool(main: &[Input], change: &[Input]) -> Result<Format, Failure> {
    let first = &main[0];
    let mut folders: BTreeMap<PathBuf, &PathBuf> = BTreeMap::new();
    for Input { path, format, .. } in main.iter().chain(change) {
        if *format != first.format {
            return Err(Failure::NoAnswer(format!(
                "{} is {} and {} is {}: files of two tools are not compared",
                first.path.display(),
                first.format.as_str(),
                path.display(),
                format.as_str(),
            )));
        }
        if *format == Format::Criterion {
            let folder = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone()).with_file_name("");
            if let Some(earlier) = folders.insert(folder, path) {
                return Err(Failure::NoAnswer(format!(
                    "{} and {} are of one run of Criterion, which would count as two: give one of them",
                    earlier.display(),
                    path.display()
                )));
            }
        }
    }
    Ok(first.format)
}

/// Each report of perf-report's own is a run. Other tools write the metrics of a run into several files, as Criterion
/// does for each benchmark: there the first value of every metric makes the first run, and so on.
fn into_runs(format: Format, files: Vec<Input>) -> Vec<Run> {
    let reports = files.into_iter().flat_map(|Input { path, reports, .. }| reports.into_iter().map(move |report| (path.clone(), report)));
    if format == Format::Own {
        return reports.collect();
    }
    let mut runs: Vec<Run> = Vec::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (path, report) in reports {
        for metric in report.metrics {
            let nth = seen.entry(metric.name.clone()).or_default();
            if *nth == runs.len() {
                runs.push((path.clone(), Report { version: report.version, machine: None, metrics: Vec::new() }));
            }
            runs[*nth].1.metrics.push(metric);
            *nth += 1;
        }
    }
    runs
}

/// One file given twice, on either side or both, would count as two runs. The same file by two
/// names is found when it exists; a file that doesn't is refused when it is read.
fn check_distinct(main: &[PathBuf], change: &[PathBuf]) -> Result<(), Failure> {
    let mut seen: BTreeMap<PathBuf, &PathBuf> = BTreeMap::new();
    for path in main.iter().chain(change) {
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        if let Some(first) = seen.insert(key, path) {
            let same = if first == path { String::new() } else { format!(" (as {})", first.display()) };
            return Err(Failure::NoAnswer(format!("{}{same} is given twice: one run would count as two", path.display())));
        }
    }
    Ok(())
}

fn check_count(what: &str, name: &str, count: usize) -> Result<(), Failure> {
    if count == 0 {
        return Err(Failure::NoAnswer(format!("no report of {name}: nothing to compare")));
    }
    if count > MAX_RUNS {
        return Err(Failure::NoAnswer(format!("{count} {what} of {name}, at most {MAX_RUNS}")));
    }
    Ok(())
}

/// All the values of one metric.
struct Series {
    unit: String,
    better: Better,
    main: Vec<f64>,
    change: Vec<f64>,
}

/// The machine of all the runs, or `None` when none of them names it. [`read_runs`] refuses a mix of the two.
fn check_one_kind(main: &Side, change: &Side) -> Result<Option<Machine>, Failure> {
    let first = &main.runs[0];
    for side in [main, change] {
        for (path, report) in &side.runs {
            let (Some(one), Some(other)) = (&first.1.machine, &report.machine) else { continue };
            let differences = one.differences(other);
            if !differences.is_empty() {
                return Err(Failure::OtherMachine(format!(
                    "{} (main) and {} ({}) were not taken on one kind of machine: they differ in {}. \
                     A kind is made of {}",
                    first.0.display(),
                    path.display(),
                    side.name,
                    differences.join(", "),
                    Machine::KIND_FIELDS,
                )));
            }
        }
    }
    Ok(first.1.machine.clone())
}

fn collect(main: &Side, change: &Side) -> Result<BTreeMap<String, Series>, Failure> {
    let mut series: BTreeMap<String, Series> = BTreeMap::new();
    for (side, is_main) in [(main, true), (change, false)] {
        for (path, report) in &side.runs {
            for metric in &report.metrics {
                let entry = series.entry(metric.name.clone()).or_insert_with(|| Series {
                    unit: metric.unit.clone(),
                    better: metric.better,
                    main: Vec::new(),
                    change: Vec::new(),
                });
                if entry.unit != metric.unit || entry.better != metric.better {
                    return Err(Failure::NoAnswer(format!(
                        "{}: metric {:?} is in {} ({} is better) elsewhere and in {} ({} is better) here",
                        path.display(),
                        metric.name,
                        entry.unit,
                        entry.better.as_str(),
                        metric.unit,
                        metric.better.as_str(),
                    )));
                }
                if is_main { &mut entry.main } else { &mut entry.change }.push(metric.value);
            }
        }
    }
    Ok(series)
}

/// Refuses a limit for a metric that isn't compared.
fn check_limited(limits: Option<&Limits>, both: &[(&String, &Series)]) -> Result<(), Failure> {
    let mut all = limits.iter().flat_map(|limits| &limits.limits);
    match all.find(|limit| !both.iter().any(|(name, _)| **name == limit.name)) {
        None => Ok(()),
        Some(limit) => Err(Failure::NoAnswer(format!(
            "the limit for {:?} checks nothing: no metric of that name is in the reports of both main and the change",
            limit.name
        ))),
    }
}

/// The line under a metric whose limit was crossed or couldn't be checked; empty for one that was kept.
fn about_limit(limit: &Limit, outcome: Outcome, percent: Option<f64>) -> String {
    let allowed = number(limit.percent);
    match outcome {
        Outcome::Kept => String::new(),
        Outcome::Crossed => {
            let worse = percent.map_or_else(|| "worse than main's median of 0".into(), |p| format!("{}% worse", number(p.abs())));
            format!("    OVER ITS LIMIT: {worse}, and at most {allowed}% is allowed\n")
        }
        Outcome::CantTell => format!("    its limit of {allowed}% was not checked, as nobody can tell whether it moved\n"),
    }
}

/// The exit code when a metric crossed its limit.
const LIMIT_CROSSED: u8 = 4;

/// The report to print, how many metrics the noise hid (`within` of [`compare`]), and how many crossed their limit.
pub(crate) struct Answer {
    pub(crate) text: String,
    pub(crate) hidden: usize,
    pub(crate) crossed: usize,
}

impl Answer {
    pub(crate) fn code(&self) -> u8 {
        if self.crossed > 0 { LIMIT_CROSSED } else { 0 }
    }
}

/// Compares the runs. With `within`, a metric is only "no real difference" when
/// its interval shows that it moved by at most that percentage; when the noise could hide more, it is "can't tell".
/// A limit for a metric that isn't compared is no answer: it would have checked nothing.
pub(crate) fn compare(main: Vec<Run>, change: Vec<Run>, within: Option<u8>, limits: Option<&Limits>) -> Result<Answer, Failure> {
    check_count("runs", "main", main.len())?;
    check_count("runs", "the change", change.len())?;
    let main = Side { name: "main", runs: main };
    let change = Side { name: "the change", runs: change };
    let machine = check_one_kind(&main, &change)?;
    let series = collect(&main, &change)?;

    let both: Vec<(&String, &Series)> = series.iter().filter(|(_, s)| !s.main.is_empty() && !s.change.is_empty()).collect();
    if both.is_empty() {
        return Err(Failure::NoAnswer("no metric is in the reports of both main and the change: nothing to compare".into()));
    }
    check_limited(limits, &both)?;
    let samples: Vec<Samples> = both.iter().map(|(_, s)| Samples { main: &s.main, change: &s.change, better: s.better }).collect();
    let decisions = stats::decide(&samples).map_err(|i| {
        Failure::NoAnswer(format!("metric {:?}: the values span more orders of magnitude than can be compared exactly", both[i].0))
    })?;

    let mut out = String::new();
    let on = machine.map_or_else(
        || "on a machine that the files don't name: make sure that it was one kind for all".to_string(),
        |machine| format!("on {}", machine.describe()),
    );
    let _ = writeln!(out, "{} runs of main, {} of the change, {on}", main.runs.len(), change.runs.len());
    let _ = writeln!(out, "median ±spread (median absolute deviation) of the runs; faster and slower mean better and worse");
    let _ = writeln!(out, "the percentage is how much more a run of the change typically is than a run of main (the median of every pair)");
    let _ = writeln!(out, "in brackets, its 95% confidence interval, for each metric alone");
    let mut counts = [0_usize; 5];
    let mut hidden_metrics = 0;
    let (mut crossed, mut undecided) = (0, 0);
    for (name, s) in &series {
        let (Some(i), n_main, n_change) = (both.iter().position(|(n, _)| n == &name), s.main.len(), s.change.len()) else {
            let (only, n) = if s.main.is_empty() { ("the change", s.change.len()) } else { ("main", s.main.len()) };
            counts[4] += 1;
            let _ = writeln!(out, "{name}: NOT COMPARED, only in the reports of {only} ({n} runs)");
            continue;
        };
        let Decision { verdict, main: m, change: c, percent, medians, range, other_way, more } = decisions[i];
        let hidden = within.filter(|&limit| verdict == Verdict::NoRealDifference && !stats::rules_out_more_than(&samples[i], limit));
        let verdict = if hidden.is_some() { Verdict::CantTell } else { verdict };
        counts[verdict as usize] += 1;
        let limit = limits.and_then(|limits| limits.of(name)).map(|limit| (limit, limit.judge(verdict, s.better, percent), percent));
        let unit = &s.unit;
        let signed = |percent: f64| format!("{}%", significant(percent, true));
        let range = range.map(|range| match range {
            Range::Percent(low, high) => format!("{} to {}", signed(low), signed(high)),
            Range::Difference(low, high) => format!("{} to {} {unit}", number(low), number(high)),
        });
        let mut percent = percent.map_or_default(|p| format!(", {}", signed(p)));
        if let Some(range) = &range {
            let _ = write!(percent, " [{range}]");
        }
        let _ = writeln!(
            out,
            "{name}: {} ({unit}, {} is better): main {} ±{} (n={n_main}), change {} ±{} (n={n_change}){percent}",
            verdict.as_str().to_uppercase(),
            s.better.as_str(),
            number(m.median),
            number(m.spread),
            number(c.median),
            number(c.spread),
        );
        if let Some((limit, outcome, percent)) = limit {
            crossed += usize::from(outcome == Outcome::Crossed);
            undecided += usize::from(outcome == Outcome::CantTell);
            out.push_str(&about_limit(limit, outcome, percent));
        }
        if other_way {
            let by = medians.percent().map_or_else(|| number(c.median - m.median), signed);
            let _ = writeln!(
                out,
                "    the medians moved the other way ({by}): the runs fall in groups that moved differently, and at \
                 least half of the pairs of a run of the change and a run of main differ the way the verdict says"
            );
        }
        if let Some(limit) = hidden {
            hidden_metrics += 1;
            let could = range.map_or_else(|| "by any amount".to_string(), |range| format!("anywhere from {range}"));
            let _ = writeln!(
                out,
                "    the noise hides whether it moved by more than {limit}%: it could have moved {could}. More runs or a quieter machine narrow that"
            );
        }
        if let Some(more) = more {
            let _ = writeln!(out, "    {}", what_it_takes(more, both.len(), n_main, n_change));
        }
    }
    let _ = writeln!(
        out,
        "{} faster, {} slower, {} no real difference, {} can't tell, {} not compared",
        counts[Verdict::Faster as usize],
        counts[Verdict::Slower as usize],
        counts[Verdict::NoRealDifference as usize],
        counts[Verdict::CantTell as usize],
        counts[4],
    );
    if let Some(limits) = limits {
        let kept = limits.limits.len() - crossed - undecided;
        let _ = writeln!(out, "limits: {crossed} crossed, {kept} kept, {undecided} can't tell");
    }
    Ok(Answer { text: out, hidden: hidden_metrics, crossed })
}

/// What it would take to tell, for a metric with too few runs or too many ties.
fn what_it_takes(more: More, metrics: usize, n_main: usize, n_change: usize) -> String {
    let too_few = format!("too few runs to tell whether it changed: comparing {metrics} metrics,");
    match more {
        More::Runs { main, change, tied } => {
            let takes = if tied { "with ties like these it takes about" } else { "it takes at least" };
            format!("{too_few} {takes} {}", runs_to_go((n_main, main), (n_change, change)))
        }
        More::BeyondMax => format!("{too_few} it takes more than {MAX_RUNS} runs of each"),
        More::TooTied { same, of } => format!(
            "more runs won't help: {same} of the {of} runs have the same value, and values this tied can't show a difference \
             at any number of runs up to {MAX_RUNS} of each (comparing {metrics} metrics)"
        ),
    }
}

/// How many runs it takes, from `(has, needs)` of main and of the change: for sides that are even the count of
/// each, and otherwise what is missing on each, as one may have more than enough.
fn runs_to_go(main: (usize, usize), change: (usize, usize)) -> String {
    if main == change {
        return format!("{} runs of each", main.1);
    }
    let missing: Vec<String> = [(main, "main"), (change, "the change")]
        .iter()
        .filter(|((has, needs), _)| needs > has)
        .map(|((has, needs), side)| format!("{} more of {side}", needs - has))
        .collect();
    format!("{} ({} and {} in all)", missing.join(" and "), main.1, change.1)
}

/// Twelve significant digits, without the zeros at the end: enough for any count, and few enough to leave out
/// what halving and subtracting add, as in 0.036499999999999755.
fn number(value: f64) -> String {
    let rounded: f64 = format!("{value:.11e}").parse().unwrap_or(value);
    let text = format!("{rounded:?}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_string)
}

/// Three significant digits, with a sign if `signed`, for a percentage.
fn significant(value: f64, signed: bool) -> String {
    let exponent: i32 = format!("{value:.2e}").rsplit('e').next().and_then(|e| e.parse().ok()).unwrap_or(0);
    let decimals = usize::try_from(2 - exponent).unwrap_or(0);
    if signed { format!("{value:+.decimals$}") } else { format!("{value:.decimals$}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(main: Vec<Run>, change: Vec<Run>) -> Result<String, Failure> {
        within(main, change, None)
    }

    fn within(main: Vec<Run>, change: Vec<Run>, within: Option<u8>) -> Result<String, Failure> {
        super::compare(main, change, within, None).map(|answer| answer.text)
    }

    fn run(file: &str, cpus: u32, metrics: &str) -> Run {
        let text = format!(
            r#"{{"version":1,"machine":{{"os":"linux","arch":"x86_64","cpu":"T","cpus":{cpus},"memory_gib":8}},"metrics":[{metrics}]}}"#
        );
        (PathBuf::from(file), Report::parse(text.as_bytes()).expect("report"))
    }

    fn timing(name: &str, value: f64) -> String {
        format!(r#"{{"name":"{name}","value":{value},"unit":"ms","better":"lower"}}"#)
    }

    fn runs(prefix: &str, values: &[f64]) -> Vec<Run> {
        values.iter().enumerate().map(|(i, v)| run(&format!("{prefix}{i}.json"), 4, &timing("parse", *v))).collect()
    }

    #[test]
    fn reports_a_slowdown() {
        let main = runs("main", &[100.0, 101.0, 99.0, 100.5, 99.5]);
        let change = runs("change", &[110.0, 111.0, 109.0, 110.5, 109.5]);
        let out = compare(main, change).expect("compare");
        assert!(out.contains("parse: SLOWER (ms, lower is better): main 100 ±0.5 (n=5), change 110 ±0.5 (n=5), +10.0%"), "{out}");
        assert!(out.contains("1 slower"));
    }

    #[test]
    fn too_few_runs_say_so_and_not_no_change() {
        let out = compare(runs("main", &[100.0, 100.0]), runs("change", &[100.0, 100.0])).expect("compare");
        assert!(out.contains("CAN'T TELL"), "{out}");
        assert!(out.contains("at least 4 runs"));
        assert!(out.contains("1 can't tell"));
        assert!(!out.contains("NO REAL DIFFERENCE"));
    }

    /// Issue #12: the medians went up 3%, the rank test and the typical difference say lower.
    #[test]
    fn issue_12_a_bimodal_change_is_faster_and_says_the_medians_moved_the_other_way() {
        let main: Vec<f64> = [100.0; 11].into_iter().chain([200.0; 9]).collect();
        let change: Vec<f64> = [103.0; 11].into_iter().chain([90.0; 9]).collect();
        let out = compare(runs("main", &main), runs("change", &change)).expect("compare");
        assert!(out.contains("parse: FASTER (ms, lower is better): main 100 ±0 (n=20), change 103 ±0 (n=20), -10.0%"), "{out}");
        assert!(out.contains("the medians moved the other way (+3.00%)"), "{out}");
        assert!(!out.contains("SLOWER"), "{out}");
    }

    /// Issue #17: 1 run against 20 was told "at least 4 runs of each".
    #[test]
    fn issue_17_uneven_runs_say_how_many_more_each_side_needs() {
        let twenty: Vec<f64> = (0..20).map(|i| 100.0 + f64::from(i)).collect();
        let out = compare(runs("main", &[100.5]), runs("change", &twenty)).expect("compare");
        assert!(out.contains("it takes at least 1 more of main (2 and 20 in all)"), "{out}");
        assert_eq!(runs_to_go((1, 4), (3, 4)), "3 more of main and 1 more of the change (4 and 4 in all)");
        assert_eq!(runs_to_go((3, 4), (3, 4)), "4 runs of each");
    }

    /// Issue #17: values near the largest `f64` printed `inf%`.
    #[test]
    fn issue_17_no_percentage_is_infinite() {
        let metric = |v: f64| format!(r#"{{"name":"balance","value":{v:e},"unit":"units","better":"higher"}}"#);
        let side = |file: &str, v: f64| (0..5).map(|i| run(&format!("{file}{i}"), 4, &metric(v))).collect::<Vec<Run>>();
        let out = compare(side("main", -1.7e308), side("change", 1.7e308)).expect("compare");
        assert!(out.contains("balance: FASTER") && out.contains(", +200%\n"), "{out}");
        assert!(!out.contains("inf"), "{out}");
    }

    /// Without a limit, runs that differ by up to a fifth are "no real difference"; with one they show nothing.
    #[test]
    fn noise_that_could_hide_more_than_the_limit_is_cant_tell() {
        let (main, change) = ([100.0, 90.0, 110.0, 95.0, 105.0], [101.0, 91.0, 109.0, 96.0, 104.0]);
        assert!(compare(runs("main", &main), runs("change", &change)).expect("compare").contains("parse: NO REAL DIFFERENCE"));
        let out = within(runs("main", &main), runs("change", &change), Some(5)).expect("compare");
        assert!(out.contains("parse: CAN'T TELL"), "{out}");
        assert!(out.contains("moved by more than 5%: it could have moved anywhere from -12.7% to +14.7%"), "{out}");
        assert!(out.contains("0 no real difference, 1 can't tell"), "{out}");
        // Quiet runs show that it moved by less, and a difference that is real stays so.
        let quiet = |by: f64| [100.0, 100.1, 99.9, 100.2, 99.8].map(|v| v * by).to_vec();
        let out = within(runs("main", &quiet(1.0)), runs("change", &quiet(1.001)), Some(5)).expect("compare");
        assert!(out.contains("parse: NO REAL DIFFERENCE"), "{out}");
        let out = within(runs("main", &quiet(1.0)), runs("change", &quiet(1.1)), Some(5)).expect("compare");
        assert!(out.contains("parse: SLOWER"), "{out}");
    }

    fn limited(main: &[f64], change: &[f64], within: Option<u8>, limits: &str) -> Result<Answer, Failure> {
        let limits = Limits::parse(format!(r#"{{"version":1,"limits":[{limits}]}}"#).as_bytes()).expect("limits");
        super::compare(runs("main", main), runs("change", change), within, Some(&limits))
    }

    #[test]
    fn a_slowdown_over_its_limit_has_its_own_code() {
        let (main, change) = ([100.0, 101.0, 99.0, 100.5, 99.5], [110.0, 111.0, 109.0, 110.5, 109.5]);
        let over = limited(&main, &change, None, r#"{"name":"parse","percent":5}"#).expect("compare");
        assert_eq!((over.code(), over.crossed), (4, 1));
        assert!(over.text.contains("% worse, and at most 5% is allowed"), "{}", over.text);
        assert!(over.text.ends_with("limits: 1 crossed, 0 kept, 0 can't tell\n"), "{}", over.text);
        let under = limited(&main, &change, None, r#"{"name":"parse","percent":20}"#).expect("compare");
        assert_eq!(under.code(), 0);
        assert!(under.text.contains("parse: SLOWER") && under.text.contains("limits: 0 crossed, 1 kept"), "{}", under.text);
        let faster = limited(&change, &main, None, r#"{"name":"parse","percent":0}"#).expect("compare");
        assert_eq!(faster.code(), 0, "{}", faster.text);
    }

    #[test]
    fn cant_tell_never_crosses_a_limit() {
        let any = r#"{"name":"parse","percent":0}"#;
        // Too few runs, and noise that `within` says could hide a change.
        let few = limited(&[100.0, 100.0], &[900.0, 900.0], None, any).expect("compare");
        let noisy = limited(&[100.0, 90.0, 110.0, 95.0, 105.0], &[101.0, 91.0, 109.0, 96.0, 104.0], Some(5), any).expect("compare");
        for answer in [few, noisy] {
            assert_eq!(answer.code(), 0, "{}", answer.text);
            assert!(answer.text.contains("CAN'T TELL") && answer.text.contains("limit of 0% was not checked"), "{}", answer.text);
            assert!(answer.text.contains("limits: 0 crossed, 0 kept, 1 can't tell"), "{}", answer.text);
        }
    }

    #[test]
    fn a_limit_for_a_metric_that_is_not_compared_is_no_answer() {
        let failure = limited(&[1.0], &[1.0], None, r#"{"name":"lexer","percent":5}"#).err().expect("no such metric");
        assert_eq!(failure.code(), 2);
        assert!(failure.message().contains("the limit for \"lexer\" checks nothing"), "{}", failure.message());
    }

    /// Issue #13: twenty runs each, one of them different, can never decide: it asked for 4 runs.
    #[test]
    fn issue_13_too_tied_says_more_runs_wont_help() {
        let main: Vec<f64> = [100.0; 19].into_iter().chain([1000.0]).collect();
        let out = compare(runs("main", &main), runs("change", &[100.0; 20])).expect("compare");
        assert!(out.contains("parse: CAN'T TELL"), "{out}");
        assert!(out.contains("more runs won't help: 39 of the 40 runs have the same value"), "{out}");
        assert!(out.contains("up to 20 of each"), "{out}");
        assert!(!out.contains("at least 4 runs"), "{out}");
    }

    #[test]
    fn names_a_metric_that_is_on_one_side_only() {
        let with = |only: &'static str| -> Vec<Run> {
            (0..5)
                .map(|i| run(&format!("{only}{i}.json"), 4, &format!("{},{}", timing("parse", 100.0 + f64::from(i)), timing(only, 1.0))))
                .collect()
        };
        let out = compare(with("only_main"), with("only_change")).expect("compare");
        assert!(out.contains("only_main: NOT COMPARED, only in the reports of main (5 runs)"), "{out}");
        assert!(out.contains("only_change: NOT COMPARED, only in the reports of the change (5 runs)"), "{out}");
        assert!(out.contains("2 not compared"));
    }

    #[test]
    fn prints_significant_digits_not_four_decimals() {
        assert_eq!(number(0.000_012_34), "1.234e-5");
        assert_eq!(number(100.0), "100");
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(0.036_499_999_999_999_755), "0.0365");
        assert_eq!(number(123_456_789_012.0), "123456789012");
        assert_eq!(significant(10.0, true), "+10.0");
        assert_eq!(significant(0.012_34, true), "+0.0123");
        assert_eq!(significant(-123.4, true), "-123");
        let out = compare(runs("main", &[1e-6, 1.1e-6, 0.9e-6, 1e-6, 1e-6]), runs("change", &[2e-6; 5])).expect("compare");
        assert!(out.contains("main 1e-6 ±0"), "{out}");
    }

    #[test]
    fn values_too_far_apart_are_no_answer() {
        let wide = |p: &str| vec![run(p, 4, &timing("parse", 1e-300)), run(p, 4, &timing("parse", 1e300))];
        let failure = compare(wide("a"), wide("b")).expect_err("too wide");
        assert_eq!(failure.code(), 2);
        assert!(failure.message().contains("\"parse\""));
    }

    #[test]
    fn nothing_in_common_is_no_answer() {
        let a = vec![run("a.json", 4, &timing("a", 1.0))];
        let b = vec![run("b.json", 4, &timing("b", 1.0))];
        let failure = compare(a, b).expect_err("nothing to compare");
        assert_eq!(failure.code(), 2);
        assert!(failure.message().contains("no metric is in the reports of both"));
    }

    #[test]
    fn different_machines_are_refused_with_their_own_code() {
        let main = || vec![run("main.json", 4, &timing("parse", 1.0))];
        let failure = compare(main(), vec![run("change.json", 8, &timing("parse", 1.0))]).expect_err("two kinds");
        assert_eq!(failure.code(), 3);
        assert!(failure.message().contains("cpus (4 vs 8)"), "{}", failure.message());
        assert!(failure.message().contains(Machine::KIND_FIELDS));
        // Two kinds within one side are refused as well.
        let mixed = vec![run("a.json", 4, &timing("parse", 1.0)), run("b.json", 8, &timing("parse", 1.0))];
        assert_eq!(compare(mixed, main()).expect_err("mixed").code(), 3);
    }

    #[test]
    fn two_units_for_one_name_are_refused() {
        let main = vec![run("main.json", 4, &timing("parse", 1.0))];
        let change = vec![run("change.json", 4, r#"{"name":"parse","value":1,"unit":"s","better":"lower"}"#)];
        let failure = compare(main, change).expect_err("two units");
        assert_eq!(failure.code(), 2);
        assert!(
            failure.message().ends_with(r#"metric "parse" is in ms (lower is better) elsewhere and in s (lower is better) here"#),
            "{}",
            failure.message()
        );
    }

    #[test]
    fn no_report_or_too_many_is_no_answer() {
        let one = || run("one.json", 4, &timing("parse", 1.0));
        assert_eq!(compare(Vec::new(), vec![one()]).expect_err("none").code(), 2);
        assert_eq!(compare(vec![one()], Vec::new()).expect_err("none").code(), 2);
        let many: Vec<Run> = (0..=MAX_RUNS).map(|_| one()).collect();
        assert!(compare(many, vec![one()]).expect_err("too many").message().contains("at most"));
    }
}
