//! `run`: runs a benchmark on main and on the change in turn, reads the times it prints, and compares them.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::compare::{self, Failure, Run};
use crate::machine;
use crate::output::{self, Units};
use crate::report::{Better, Machine, Metric, Report, VERSION, plain};
use crate::stats;

/// Where a side's name goes in the command.
const PLACE: &str = "{}";
/// The metric of `--wall`.
const WALL: &str = "wall time";

pub(crate) struct Options {
    pub(crate) main: String,
    pub(crate) change: String,
    pub(crate) runs: usize,
    pub(crate) only: Vec<String>,
    pub(crate) wall: bool,
    pub(crate) exit: i32,
    pub(crate) within: u8,
    pub(crate) out: Option<PathBuf>,
    pub(crate) command: Vec<String>,
}

/// One of the two builds, and what the runs of it gave.
struct Side {
    name: &'static str,
    program: PathBuf,
    args: Vec<String>,
    directory: Option<PathBuf>,
    /// The names of the metrics that the first run printed.
    names: BTreeSet<String>,
    runs: Vec<Run>,
}

impl Side {
    /// With `{}` in the command, `place` is put there; without, it is the directory to run in.
    fn new(name: &'static str, place: &str, command: &[String]) -> Result<Self, Failure> {
        let mut words = command.iter().map(|word| word.replace(PLACE, place));
        let mut program = PathBuf::from(words.next().ok_or_else(|| no_answer("no command to run"))?);
        let mut directory = None;
        if !command.iter().any(|word| word.contains(PLACE)) {
            let at = fs::canonicalize(place).ok().filter(|at| at.is_dir()).ok_or_else(|| {
                no_answer(format!(
                    "{place} (--{name}) is not a directory to run the command in, and the command has no {PLACE} to put it in"
                ))
            })?;
            // `./bench.sh` is the side's own, whatever directory this process is in.
            if program.components().count() > 1 {
                program = at.join(program);
            }
            directory = Some(at);
        }
        Ok(Self { name, program, args: words.collect(), directory, names: BTreeSet::new(), runs: Vec::new() })
    }
}

fn no_answer(message: impl Into<String>) -> Failure {
    Failure::NoAnswer(message.into())
}

/// What one run of the command gave.
struct Output {
    took: Duration,
    stdout: String,
    built: bool,
}

/// Runs the command once and waits for it. It stays in this process's group, so that whoever stops the group, as a
/// terminal or a build scheduler does, stops it too.
fn once(side: &Side, exit: i32) -> Result<Output, Failure> {
    let mut command = Command::new(&side.program);
    command.args(&side.args).stdin(Stdio::null());
    if let Some(directory) = &side.directory {
        command.current_dir(directory);
    }
    let started = Instant::now();
    let out = command.output().map_err(|e| no_answer(format!("can't run {}: {e}", side.program.display())))?;
    let took = started.elapsed();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.status.code() != Some(exit) {
        let lines: Vec<&str> = stderr.lines().collect();
        let end: Vec<String> = lines[lines.len().saturating_sub(20)..].iter().map(|line| plain(line)).collect();
        let hint = if out.status.code() == Some(1) { ". If that is how it says something else, give --exit 1" } else { "" };
        return Err(no_answer(format!("{} failed ({}){hint}\n{}", side.name, out.status, end.join("\n"))));
    }
    Ok(Output { took, stdout: String::from_utf8_lossy(&out.stdout).into_owned(), built: built(&stderr) })
}

/// Whether cargo compiled something.
fn built(stderr: &str) -> bool {
    stderr.lines().any(|line| line.trim_start().starts_with("Compiling "))
}

/// The metrics of a run: how long it took with `wall`, else the times it printed whose name has one of `only`.
fn metrics(output: &Output, options: &Options, units: &mut Units) -> Result<Vec<Metric>, String> {
    let better = Better::Lower;
    if options.wall {
        return Ok(vec![Metric { name: WALL.into(), value: output.took.as_secs_f64() * 1e3, unit: "ms".into(), better }]);
    }
    let times = output::times(&output.stdout);
    if times.is_empty() {
        return Err("prints no time on standard output, such as `parse: 12.3 ms`. To time the command itself, give --wall".into());
    }
    let wanted = |name: &str| options.only.is_empty() || options.only.iter().any(|only| name.contains(only));
    let found: Vec<Metric> = times
        .iter()
        .filter(|time| wanted(&time.name))
        .map(|time| {
            let (value, unit) = units.convert(time);
            Metric { name: time.name.clone(), value, unit: unit.into(), better }
        })
        .collect();
    if found.is_empty() {
        let names: Vec<String> = times.iter().map(|time| plain(&time.name)).collect();
        return Err(format!("prints no time whose name has {:?} in it. It prints:\n{}", options.only, names.join("\n")));
    }
    Ok(found)
}

/// The names that are in only one of the two, for a message.
fn differing(a: &BTreeSet<String>, b: &BTreeSet<String>) -> String {
    a.symmetric_difference(b).take(5).map(|name| format!("{:?}", plain(name))).collect::<Vec<_>>().join(", ")
}

fn names(metrics: &[Metric]) -> BTreeSet<String> {
    metrics.iter().map(|metric| metric.name.clone()).collect()
}

/// Refuses a directory with something in it before anything runs: reports of two comparisons would mix.
fn prepare(out: &Path) -> Result<(), Failure> {
    let failed = |e: std::io::Error| no_answer(format!("{}: {e}", out.display()));
    fs::create_dir_all(out).map_err(failed)?;
    if fs::read_dir(out).map_err(failed)?.next().is_some() {
        return Err(no_answer(format!("{} (--out) is not empty: give a new directory for the reports", out.display())));
    }
    Ok(())
}

/// Checks a run's report as `compare` would read it, and writes it to `out` if there is one.
fn keep(report: &Report, file: &str, out: Option<&Path>) -> Result<Run, String> {
    let mut text = serde_json::to_string_pretty(report).map_err(|e| e.to_string())?;
    text.push('\n');
    let report = Report::parse(text.as_bytes())?;
    let path = out.map_or_else(|| PathBuf::from(file), |out| out.join(file));
    if out.is_some() {
        File::create_new(&path).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok((path, report))
}

/// One run of each side that doesn't count: it builds and fills the caches, and shows what is measured, so that a
/// comparison that can't be decided stops here.
fn first_run(sides: &mut [Side; 2], options: &Options, units: &mut Units) -> Result<bool, Failure> {
    let mut printed = Vec::new();
    let mut took = Duration::ZERO;
    for side in sides.iter_mut() {
        let output = once(side, options.exit)?;
        eprintln!("first run of {}, not counted: {:.1} s", side.name, output.took.as_secs_f64());
        side.names = names(&metrics(&output, options, units).map_err(|e| no_answer(format!("{} {e}", side.name)))?);
        took += output.took;
        printed.push(output.stdout);
    }
    let common = sides[0].names.intersection(&sides[1].names).count();
    if common == 0 {
        return Err(no_answer(format!(
            "main and the change print no time with the same name: {}",
            differing(&sides[0].names, &sides[1].names)
        )));
    }
    match stats::runs_needed(common) {
        Some(needed) if needed <= options.runs => {}
        needed => {
            let takes = needed.map_or("more than there can be".into(), |n| format!("at least {n}"));
            return Err(no_answer(format!(
                "{} runs of each can't decide {common} metrics, however large the difference: it takes {takes}. Give --runs, or --only to compare fewer",
                options.runs
            )));
        }
    }
    let minutes = took.as_secs_f64() * f64::from(u32::try_from(options.runs).expect("at most 20")) / 60.0;
    eprintln!("{common} metrics; {} runs of each to go, {minutes:.1} minutes if they take as long", options.runs);
    Ok(printed[0] == printed[1])
}

/// Runs the command, main and the change in turn, and returns the comparison to print.
pub(crate) fn run(options: &Options) -> Result<String, Failure> {
    let mut sides = [Side::new("main", &options.main, &options.command)?, Side::new("change", &options.change, &options.command)?];
    let machine = machine::this().map_err(Failure::NoAnswer)?;
    if let Some(out) = &options.out {
        prepare(out)?;
    }
    let mut units = Units::default();
    let same_output = first_run(&mut sides, options, &mut units)?;
    let mut loads = Vec::new();
    for round in 0..options.runs {
        // Main first, then the change first, so that neither always comes second.
        for side in [round % 2, 1 - round % 2] {
            let side = &mut sides[side];
            let load = machine::load().map_err(Failure::NoAnswer)?;
            let output = once(side, options.exit)?;
            eprintln!("run {} of {}, {}: {:.1} s, load {load:.1}", round + 1, options.runs, side.name, output.took.as_secs_f64());
            if output.built {
                return Err(no_answer(format!(
                    "cargo compiled {} again in run {}: its code changed meanwhile, so the runs are of two builds",
                    side.name,
                    round + 1
                )));
            }
            let in_run = |e: String| no_answer(format!("{}, run {}: {e}", side.name, round + 1));
            let metrics = metrics(&output, options, &mut units).map_err(in_run)?;
            let now = names(&metrics);
            if now != side.names {
                return Err(in_run(format!(
                    "not the names of the first run: {}. Give --only for names that stay",
                    differing(&now, &side.names)
                )));
            }
            let machine = Machine { label: Some(format!("1-minute load {load:.2} before the run")), ..machine.clone() };
            let report = Report { version: VERSION, machine, metrics };
            let run = keep(&report, &format!("{}-{:02}.json", side.name, round + 1), options.out.as_deref()).map_err(in_run)?;
            side.runs.push(run);
            loads.push(load);
        }
    }
    let [main, change] = sides;
    let answer = compare::compare(main.runs, change.runs, Some(options.within))?;
    let mut text = answer.text;
    text.push_str(&about_load(&loads, machine.cpus, answer.hidden));
    if options.wall && !same_output {
        let _ =
            writeln!(text, "main and the change print different output: check that both are right, a faster wrong answer doesn't count");
    }
    if let Some(out) = &options.out {
        let _ = writeln!(
            text,
            "the reports are in {}; to compare them again: perf-report compare --within {} --main {}/main-*.json --change {2}/change-*.json",
            out.display(),
            options.within,
            out.display()
        );
    }
    Ok(text)
}

/// How busy the machine was, and what follows when the noise hid `hidden` metrics.
fn about_load(loads: &[f64], cpus: u32, hidden: usize) -> String {
    let (low, high) = loads.iter().fold((f64::INFINITY, 0.0_f64), |(low, high), &load| (low.min(load), high.max(load)));
    let mut text = format!("run in turn; 1-minute load before each run {low:.1} to {high:.1}, on {cpus} cpus\n");
    if hidden > 0 {
        let why = if high > f64::from(cpus) { "more threads wanted to run than it has cpus" } else { "its runs vary too much" };
        let _ = writeln!(text, "can't tell on this machine now for {hidden} metrics: {why}. Wait until it is quieter, or give more --runs");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn a_side_is_a_directory_or_goes_into_the_command() {
        let side = Side::new("main", "old", &words("{}/target/nagz --cache {}.json .")).expect("side");
        assert_eq!((side.program, side.args, side.directory), (PathBuf::from("old/target/nagz"), words("--cache old.json ."), None));
        let here = fs::canonicalize(".").expect("here");
        let side = Side::new("main", ".", &words("cargo bench")).expect("side");
        assert_eq!((side.program, side.directory), (PathBuf::from("cargo"), Some(here.clone())));
        let side = Side::new("main", ".", &words("./bench.sh")).expect("side");
        assert_eq!(side.program, here.join("./bench.sh"));
        let failure = Side::new("change", "no/such/place", &words("cargo bench")).err().expect("no directory");
        assert!(failure.message().contains("no/such/place (--change) is not a directory"), "{}", failure.message());
    }

    #[test]
    fn a_build_is_seen_in_cargos_messages() {
        assert!(built("   Compiling rok v0.1.0 (/x)\n    Finished `bench` profile\n"));
        assert!(!built("    Finished `bench` profile [optimized] target(s) in 0.03s\n     Running bench/parse.rs\n"));
    }

    #[test]
    fn a_noisy_machine_is_named() {
        let text = about_load(&[5.0, 28.31, 7.0], 16, 2);
        assert!(text.contains("load before each run 5.0 to 28.3, on 16 cpus"), "{text}");
        assert!(text.contains("can't tell on this machine now for 2 metrics: more threads"), "{text}");
        assert!(about_load(&[5.0], 16, 1).contains("vary too much"));
        assert!(!about_load(&[28.0], 16, 0).contains("can't tell"));
    }
}
