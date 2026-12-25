//! `run`: runs a benchmark on main and on the change in turn, reads the times it prints, and compares them.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt::Write;
use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::child::{self, Stop};
use crate::compare::{self, Failure, Run};
use crate::machine;
use crate::output::{self, Units};
use crate::program::{self, Program, Runner};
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
    pub(crate) timeout: Duration,
    pub(crate) out: Option<PathBuf>,
    pub(crate) command: Vec<String>,
}

/// One of the two builds, and what the runs of it gave.
struct Side {
    name: &'static str,
    program: PathBuf,
    args: Vec<String>,
    directory: Option<PathBuf>,
    /// Variables for this side alone.
    environment: Vec<(String, OsString)>,
    /// The programs that the first run ran: the command itself, if it is a path, and those cargo built.
    programs: Vec<Program>,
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
        Ok(Self {
            name,
            program,
            args: words.collect(),
            directory,
            environment: Vec::new(),
            programs: Vec::new(),
            names: BTreeSet::new(),
            runs: Vec::new(),
        })
    }
}

fn no_answer(message: impl Into<String>) -> Failure {
    Failure::NoAnswer(message.into())
}

/// What one run of the command gave.
struct Output {
    took: Duration,
    stdout: String,
    programs: Vec<Program>,
    /// The first package that cargo said it was compiling.
    compiled: Option<String>,
}

/// What every run needs.
struct Bench<'a> {
    options: &'a Options,
    stop: Stop,
    runner: Option<Runner>,
}

impl Bench<'_> {
    /// Runs the command once and waits for it.
    fn once(&self, side: &Side) -> Result<Output, Failure> {
        let mut command = Command::new(&side.program);
        command.args(&side.args).envs(side.environment.iter().map(|(k, v)| (k, v)));
        if let Some(runner) = &self.runner {
            let (name, value) = runner.variable();
            command.env(name, value);
        }
        if let Some(directory) = &side.directory {
            command.current_dir(directory);
        }
        let out = child::run(&mut command, self.options.timeout, &self.stop).map_err(|e| no_answer(format!("{}: {e}", side.name)))?;
        let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if out.status.code() != Some(self.options.exit) {
            let printed = if stderr.trim().is_empty() { &stdout } else { &stderr };
            let lines: Vec<&str> = printed.lines().collect();
            let end: Vec<String> = lines[lines.len().saturating_sub(20)..].iter().map(|line| plain(line)).collect();
            let hint = if out.status.code() == Some(1) { ". If that is how it says something else, give --exit 1" } else { "" };
            return Err(no_answer(format!("{} failed ({}){hint}\n{}", side.name, out.status, end.join("\n"))));
        }
        let mut programs = Vec::new();
        if side.program.components().count() > 1 {
            programs.push(Program::read(&side.program).map_err(Failure::NoAnswer)?);
        }
        if let Some(runner) = &self.runner {
            programs.extend(runner.ran().map_err(Failure::NoAnswer)?);
        }
        Ok(Output { took: out.took, stdout: stdout.into_owned(), programs, compiled: output::compiled(&stderr) })
    }
}

fn hashes(programs: &[Program]) -> Vec<u64> {
    programs.iter().map(|program| program.hash).collect()
}

/// Refuses sides that differ but ran one and the same file, which cargo does when it takes the change for built
/// already. Otherwise a line for the report, when there is something to say about what ran.
fn about_programs(sides: &[Side; 2], options: &Options) -> Result<String, Failure> {
    let [main, change] = sides;
    if options.main == options.change || (main.directory.is_some() && main.directory == change.directory) {
        return Ok("both sides are one build: any difference is noise\n".into());
    }
    let asked_for = usize::from(main.program.components().count() > 1);
    let (given, built): (Vec<_>, Vec<_>) = [main, change].map(|side| side.programs.split_at(asked_for)).into_iter().unzip();
    // After `--` a side's name is an argument of the program: one program for both is then what was asked for.
    let builds_differ = main.directory.is_some() || options.command.iter().take_while(|w| *w != "--").any(|w| w.contains(PLACE));
    if let Some(program) = built[0].iter().find(|program| builds_differ && built[1].contains(program)) {
        return Err(no_answer(format!(
            "main and the change both ran {}, so one of them was not built. Give each its own target folder (--target-dir, CARGO_TARGET_DIR)",
            program.path.display()
        )));
    }
    // A script, or one program that both sides start, as a shell or `time`, starts others that nobody names.
    let own = given[0] != given[1] && given.iter().all(|given| given.iter().all(|program| !program.script));
    if !own && built.iter().any(|built| built.is_empty()) {
        return Ok("can't tell which program ran: no more was seen than what the command names. If one build ran for both sides, or \
                   the code changed between the runs, this comparison is wrong and doesn't say so\n"
            .into());
    }
    let mut notes = String::new();
    if builds_differ && hashes(&main.programs) == hashes(&change.programs) {
        notes.push_str("main and the change ran the same program, byte for byte: what changed is not in it\n");
    }
    // Always, as nobody can see whether they start others: a benchmark of a command-line tool does, and an xtask.
    notes.push_str(
        "only programs that cargo or the command itself starts were compared. If those start the one that is measured, make sure \
         that each side starts its own\n",
    );
    Ok(notes)
}

/// Refuses a run after the first one that ran another program, or for which cargo built something. The second finds
/// what the first can't see: a program that is started by the one cargo runs.
fn same_build(side: &Side, output: &Output, run: usize) -> Result<(), Failure> {
    let name = side.name;
    if hashes(&output.programs) != hashes(&side.programs) {
        return Err(no_answer(format!(
            "{name} ran another program in run {run} than in its first run: it was built again meanwhile, so the runs are of two builds"
        )));
    }
    if let Some(package) = &output.compiled {
        return Err(no_answer(format!(
            "cargo compiled {} again for {name} in run {run}, so the runs may be of two builds. If the command is meant to build each \
             time, give cargo -q",
            plain(package)
        )));
    }
    Ok(())
}

/// Which side goes first in a round, 0 for main: chosen by chance for each. An order that is known has a rhythm,
/// and noise with that rhythm would give one side the slow runs.
fn first_by_chance() -> usize {
    // Each `RandomState` has other keys, from the system's random numbers: the only ones the standard library has.
    usize::from(RandomState::new().build_hasher().finish() % 2 == 1)
}

/// The metrics of a run: how long it took with `wall`, else the times it printed whose name has one of `only`.
fn metrics(output: &Output, options: &Options, units: &mut Units, stop: &Stop) -> Result<Vec<Metric>, String> {
    let better = Better::Lower;
    if options.wall {
        return Ok(vec![Metric { name: WALL.into(), value: output.took.as_secs_f64() * 1e3, unit: "ms".into(), better }]);
    }
    let (times, unread) = output::times(&output.stdout, stop)?;
    if times.is_empty() {
        let unread = if unread.is_empty() { String::new() } else { format!(". Not read: {}", plain(&unread.join("; "))) };
        return Err(format!(
            "prints no time on standard output, such as `parse: 12.3 ms`{unread}. To time the command itself, give --wall"
        ));
    }
    let wanted = |name: &str| options.only.is_empty() || options.only.iter().any(|only| name.contains(only));
    let found: Vec<Metric> = times
        .iter()
        .filter(|time| wanted(&time.name))
        .map(|time| {
            stop.check()?;
            let (value, unit) = units.convert(time);
            Ok(Metric { name: time.name.clone(), value, unit: unit.into(), better })
        })
        .collect::<Result<_, String>>()?;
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
/// Returns lines for the report.
fn first_run(bench: &Bench, sides: &mut [Side; 2], units: &mut Units) -> Result<String, Failure> {
    let options = bench.options;
    let mut printed = Vec::new();
    let mut took = Duration::ZERO;
    for side in sides.iter_mut() {
        let output = bench.once(side)?;
        eprintln!("first run of {}, not counted: {:.1} s", side.name, output.took.as_secs_f64());
        side.names = names(&metrics(&output, options, units, &bench.stop).map_err(|e| no_answer(format!("{} {e}", side.name)))?);
        side.programs = output.programs;
        took += output.took;
        printed.push(output.stdout);
    }
    let mut notes = about_programs(sides, options)?;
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
    if options.wall && printed[0] != printed[1] {
        notes.push_str("main and the change print different output: check that both are right, a faster wrong answer doesn't count\n");
    }
    let mut unread = Vec::new();
    if !options.wall {
        for text in &printed {
            unread.extend(output::times(text, &bench.stop).map_err(Failure::NoAnswer)?.1);
        }
    }
    unread.dedup();
    if !unread.is_empty() {
        let _ = writeln!(notes, "not read as times, so not compared: {}", plain(&unread.join("; ")));
    }
    Ok(notes)
}

/// Runs the command, main and the change in turn, and returns the comparison to print.
pub(crate) fn run(options: &Options) -> Result<String, Failure> {
    let mut sides = [Side::new("main", &options.main, &options.command)?, Side::new("change", &options.change, &options.command)?];
    let machine = machine::this().map_err(Failure::NoAnswer)?;
    if let Some(out) = &options.out {
        prepare(out)?;
    }
    let directories = [sides[0].directory.clone(), sides[1].directory.clone()];
    if let [Some(main), Some(change)] = &directories
        && let Some(folders) = program::folders_apart([main, change])
    {
        eprintln!(
            "cargo builds both sides in one folder, where it mixes them up: it is told to build each in its own folder below that one, from nothing"
        );
        for (side, folder) in sides.iter_mut().zip(folders) {
            side.environment = folder;
        }
    }
    let runner = Runner::new(directories[0].as_deref()).map_err(Failure::NoAnswer)?;
    let bench = Bench { options, stop: Stop::on_signals().map_err(Failure::NoAnswer)?, runner };
    let mut units = Units::default();
    let mut notes = first_run(&bench, &mut sides, &mut units)?;
    if bench.runner.as_ref().is_some_and(|runner| !runner.replaces) {
        let here = std::env::current_dir().map_err(|e| no_answer(format!("can't tell the current directory: {e}")))?;
        let mut files: Vec<PathBuf> =
            directories.iter().flat_map(|directory| program::configured_runners(directory.as_ref().unwrap_or(&here))).collect();
        files.dedup();
        for file in files {
            let _ = writeln!(notes, "{} names a runner for cargo: it was not used, so what cargo ran was timed without it", file.display());
        }
    }
    let mut loads = Vec::new();
    for round in 0..options.runs {
        let first = first_by_chance();
        for side in [first, 1 - first] {
            let side = &mut sides[side];
            let load = machine::load().map_err(Failure::NoAnswer)?;
            let output = bench.once(side)?;
            eprintln!("run {} of {}, {}: {:.1} s, load {load:.1}", round + 1, options.runs, side.name, output.took.as_secs_f64());
            same_build(side, &output, round + 1)?;
            let in_run = |e: String| no_answer(format!("{}, run {}: {e}", side.name, round + 1));
            let metrics = metrics(&output, options, &mut units, &bench.stop).map_err(in_run)?;
            let now = names(&metrics);
            if now != side.names {
                return Err(in_run(format!(
                    "not the names of the first run: {}. Give --only for names that stay",
                    differing(&now, &side.names)
                )));
            }
            let machine = Machine {
                label: Some(format!("run {} of {}, 1-minute load {load:.2} before it", loads.len() + 1, 2 * options.runs)),
                ..machine.clone()
            };
            let report = Report { version: VERSION, machine: Some(machine), metrics };
            let run = keep(&report, &format!("{}-{:02}.json", side.name, round + 1), options.out.as_deref()).map_err(in_run)?;
            side.runs.push(run);
            loads.push(load);
        }
    }
    let [main, change] = sides;
    let answer = compare::compare(main.runs, change.runs, Some(options.within), None)?;
    let mut text = answer.text;
    text.push_str(&about_load(&loads, machine.cpus, answer.hidden));
    text.push_str(&notes);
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
    fn a_noisy_machine_is_named() {
        let text = about_load(&[5.0, 28.31, 7.0], 16, 2);
        assert!(text.contains("load before each run 5.0 to 28.3, on 16 cpus"), "{text}");
        assert!(text.contains("can't tell on this machine now for 2 metrics: more threads"), "{text}");
        assert!(about_load(&[5.0], 16, 1).contains("vary too much"));
        assert!(!about_load(&[28.0], 16, 0).contains("can't tell"));
    }
}
