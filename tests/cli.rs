//! Runs the built binary the way CI does.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn perf_report(args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_perf-report")).args(args).output().expect("run perf-report")
}

fn compare(main: &[PathBuf], change: &[PathBuf]) -> Output {
    let mut args = vec![Path::new("compare"), Path::new("--main")];
    args.extend(main.iter().map(PathBuf::as_path));
    args.push(Path::new("--change"));
    args.extend(change.iter().map(PathBuf::as_path));
    perf_report(&args)
}

fn dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli").join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create dir");
    dir
}

fn write(dir: &Path, file: &str, cpus: u32, value: f64) -> PathBuf {
    let path = dir.join(file);
    let text = format!(
        r#"{{"version":1,"machine":{{"os":"linux","arch":"x86_64","cpu":"T","cpus":{cpus},"memory_gib":8}},
        "metrics":[{{"name":"parse","value":{value},"unit":"ms","better":"lower"}}]}}"#
    );
    fs::write(&path, text).expect("write report");
    path
}

fn runs(dir: &Path, prefix: &str, cpus: u32, values: &[f64]) -> Vec<PathBuf> {
    values.iter().enumerate().map(|(i, v)| write(dir, &format!("{prefix}{i}.json"), cpus, *v)).collect()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn prints_its_version() {
    let out = perf_report(&[Path::new("--version")]);
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), concat!("perf-report ", env!("CARGO_PKG_VERSION")));
}

#[test]
fn doing_nothing_is_not_a_pass() {
    let out = perf_report(&[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("compare"));
}

#[test]
fn compares_and_exits_0() {
    let d = dir("compares");
    let main = runs(&d, "main", 4, &[100.0, 101.0, 99.0, 100.5, 99.5]);
    let change = runs(&d, "change", 4, &[110.0, 111.0, 109.0, 110.5, 109.5]);
    let out = compare(&main, &change);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("parse: SLOWER"));
}

#[test]
fn too_few_runs_exit_0_and_say_cant_tell() {
    let d = dir("few");
    let main = runs(&d, "main", 4, &[100.0, 101.0]);
    let out = compare(&main, &runs(&d, "change", 4, &[100.0, 101.0]));
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("CAN'T TELL"));
}

#[test]
fn a_limit_that_is_crossed_exits_4() {
    let d = dir("limits");
    let main = runs(&d, "main", 4, &[100.0, 101.0, 99.0, 100.5, 99.5]);
    let change = runs(&d, "change", 4, &[110.0, 111.0, 109.0, 110.5, 109.5]);
    let limited = |limits: &str| {
        let file = d.join("limits.json");
        fs::write(&file, limits).expect("write limits");
        let mut args = vec![Path::new("compare"), Path::new("--limits"), &file, Path::new("--main")];
        args.extend(main.iter().map(PathBuf::as_path));
        args.push(Path::new("--change"));
        args.extend(change.iter().map(PathBuf::as_path));
        perf_report(&args)
    };
    let out = limited(r#"{"version":1,"limits":[{"name":"parse","percent":5}]}"#);
    assert_eq!(out.status.code(), Some(4), "{}", stderr(&out));
    assert!(stdout(&out).contains("parse: SLOWER") && stdout(&out).contains("OVER ITS LIMIT"), "{}", stdout(&out));
    let out = limited(r#"{"version":1,"limits":[{"name":"parse","percent":20}]}"#);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    // A limit that checks nothing is not a pass.
    for (limits, message) in [("{", "not a limits file"), (r#"{"version":1,"limits":[{"name":"lex","percent":5}]}"#, "checks nothing")] {
        let out = limited(limits);
        assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
        assert!(stderr(&out).contains(message), "{}", stderr(&out));
        assert_eq!(out.stdout, b"");
    }
}

#[test]
fn different_machines_exit_3() {
    let d = dir("machines");
    let out = compare(&runs(&d, "main", 4, &[1.0]), &runs(&d, "change", 8, &[1.0]));
    assert_eq!(out.status.code(), Some(3));
    assert!(stderr(&out).contains("cpus (4 vs 8)"));
    assert_eq!(out.stdout, b"");
}

#[test]
fn no_report_or_a_broken_one_exits_2() {
    let d = dir("broken");
    let good = runs(&d, "good", 4, &[1.0]);
    let missing = vec![d.join("missing.json")];
    let out = compare(&good, &missing);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("can't open"));
    fs::write(d.join("broken.json"), "{").expect("write");
    let out = compare(&good, &[d.join("broken.json")]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("not a report"));
    // Nothing on one side: the command line says so.
    let out = perf_report(&[Path::new("compare"), Path::new("--main"), good[0].as_path()]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout, b"");
}

#[test]
fn a_report_that_is_too_large_exits_2() {
    let d = dir("large");
    let big = d.join("big.json");
    fs::write(&big, vec![b' '; (1 << 20) + 1]).expect("write");
    let out = compare(&[big], &runs(&d, "change", 4, &[1.0]));
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("larger"));
}

#[test]
fn one_file_given_twice_exits_2() {
    let d = dir("twice");
    let main = runs(&d, "main", 4, &[1.0, 2.0]);
    let change = runs(&d, "change", 4, &[1.0, 2.0]);
    // Twice on one side, on both sides, and by two names for one file.
    let twice = [main[0].clone(), main[0].clone()];
    let both = [change[0].clone(), main[1].clone()];
    let renamed = [change[0].clone(), d.join(".").join("change0.json")];
    for (a, b) in [(&twice[..], &change[..]), (&main[..], &both[..]), (&main[..], &renamed[..])] {
        let out = compare(a, b);
        assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
        assert!(stderr(&out).contains("given twice"), "{}", stderr(&out));
        assert_eq!(out.stdout, b"");
    }
}

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(path)
}

#[test]
fn hyperfine_files_compare_as_they_are() {
    for (version, runs) in [("1.21", 5), ("2.0", 6)] {
        let file = |side: &str| [fixture(&format!("hyperfine-{version}/{side}.json"))];
        let out = compare(&file("main"), &file("change"));
        assert_eq!(out.status.code(), Some(0), "{version}: {}", stderr(&out));
        let text = stdout(&out);
        assert!(text.contains(&format!("{runs} runs of main, {runs} of the change, on a machine that the files don't name")), "{text}");
        assert!(text.contains("sleep, short: SLOWER (s, lower is better): main 0.011"), "{text}");
        assert!(text.contains("seq 100000: "), "{text}");
    }
}

#[test]
fn a_limit_holds_for_hyperfines_files() {
    let limits = dir("limits_hyperfine").join("limits.json");
    fs::write(&limits, r#"{"version":1,"limits":[{"name":"sleep, short","percent":50}]}"#).expect("write limits");
    let (main, change) = (fixture("hyperfine-2.0/main.json"), fixture("hyperfine-2.0/change.json"));
    let args = [Path::new("compare"), Path::new("--limits"), &limits, Path::new("--main"), &main, Path::new("--change"), &change];
    let out = perf_report(&args);
    assert_eq!(out.status.code(), Some(4), "{}", stderr(&out));
}

#[test]
fn criterion_files_compare_as_they_are() {
    let runs = |side: &str, file: &str| -> Vec<PathBuf> {
        (1..=4).map(|i| fixture(&format!("criterion-0.8/sum/{side}-{i}/{file}.json"))).collect()
    };
    for file in ["estimates", "sample"] {
        // A second benchmark is a second metric of the first run, not a fifth run.
        let mut main = runs("main", file);
        main.push(fixture(&format!("criterion-0.8/sort/reversed/1000/main-1/{file}.json")));
        let out = compare(&main, &runs("change", file));
        assert_eq!(out.status.code(), Some(0), "{file}: {}", stderr(&out));
        let text = stdout(&out);
        assert!(text.contains("4 runs of main, 4 of the change"), "{text}");
        assert!(text.contains("sum: SLOWER (ns, lower is better): main 521."), "{text}");
        assert!(text.contains("sort/reversed/1000: NOT COMPARED, only in the reports of main (1 runs)"), "{text}");
    }
    // Both files of one run would count it twice.
    let both = [runs("main", "estimates")[0].clone(), runs("main", "sample")[0].clone()];
    let out = compare(&both, &runs("change", "sample"));
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("are of one run of Criterion"), "{}", stderr(&out));
}

#[test]
fn files_of_other_tools_that_cant_be_compared_exit_2() {
    let d = dir("foreign");
    let write = |name: &str, text: &str| {
        fs::write(d.join(name), text).expect("write");
        d.join(name)
    };
    let hyperfine =
        |name: &str, runs: usize| write(name, &format!(r#"{{"results":[{{"command":"a","times":[{}]}}]}}"#, vec!["1"; runs].join(",")));
    let good = hyperfine("good.json", 4);
    let estimates = fs::read_to_string(fixture("criterion-0.8/sum/main-1/estimates.json")).expect("fixture");
    for (files, message) in [
        (vec![write("other.json", r#"{"benchmark":"a","seconds":1}"#)], "a JSON object with the fields benchmark, seconds"),
        (vec![hyperfine("many.json", 21)], "\"a\" has 21 runs, over the limit of 20"),
        (vec![hyperfine("a.json", 15), hyperfine("b.json", 15)], "30 runs of main, at most 20"),
        (vec![write("alone.json", &estimates)], "keep its folder whole"),
        (runs(&d, "own", 4, &[1.0]), "files of two tools are not compared"),
        (vec![fixture("criterion-0.8/sum/main-1/sample.json")], "files of two tools are not compared"),
        (vec![write("large.json", &format!("{{\"results\":[{}]}}", " ".repeat(1 << 20)))], "larger than the limit of 1 MiB"),
    ] {
        let out = compare(&files, std::slice::from_ref(&good));
        assert_eq!(out.status.code(), Some(2), "{message}: {}", stdout(&out));
        assert!(stderr(&out).contains(message), "{message}: {}", stderr(&out));
        assert_eq!(out.stdout, b"", "{message}");
    }
}

#[test]
fn an_unknown_field_is_written_out() {
    let d = dir("escape");
    let path = d.join("odd.json");
    let text = r#"{"version":1,"machine":{"os":"linux","arch":"x","cpu":"T","cpus":1,"memory_gib":1},"metrics":[],"a\u001b[31mb":1}"#;
    fs::write(&path, text).expect("write");
    let copy = d.join("copy.json");
    fs::write(&copy, text).expect("write");
    let out = compare(&[path], &[copy]);
    assert_eq!(out.status.code(), Some(2));
    let message = stderr(&out);
    assert!(message.contains("unknown field"), "{message}");
    assert!(!message.contains('\u{1b}'), "{message:?}");
}

/// A side of `run`: a directory whose "benchmark" is `cat times.txt`, so that every run prints the same.
fn side(dir: &Path, name: &str, times: &str) -> PathBuf {
    let side = dir.join(name);
    fs::create_dir_all(&side).expect("create side");
    fs::write(side.join("times.txt"), times).expect("write times");
    side
}

/// `perf-report run --main MAIN --change CHANGE` with more words.
fn run(main: &Path, change: &Path, more: &[&str]) -> Output {
    let mut args = vec![Path::new("run"), Path::new("--main"), main, Path::new("--change"), change];
    args.extend(more.iter().map(Path::new));
    perf_report(&args)
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn run_compares_what_a_benchmark_prints_and_keeps_reports_that_compare_reads() {
    let d = dir("run");
    let main = side(&d, "main", "parse: min 9.5 ms  median 10 ms\nlex:   2 ms\n");
    let change = side(&d, "change", "parse: min 9.5 ms  median 12 ms\nlex:   2 ms\n");
    let reports = d.join("reports");
    let out = run(&main, &change, &["--runs", "6", "--out", reports.to_str().expect("utf-8"), "--", "cat", "times.txt"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("parse: median: SLOWER (ms, lower is better): main 10 ±0 (n=6), change 12 ±0 (n=6), +20.0%"), "{text}");
    assert!(text.contains("parse: min: NO REAL DIFFERENCE") && text.contains("lex: NO REAL DIFFERENCE"), "{text}");
    assert!(text.contains("1-minute load before each run"), "{text}");
    let files = |prefix: &str| (1..=6).map(|i| reports.join(format!("{prefix}-{i:02}.json"))).collect::<Vec<PathBuf>>();
    let again = compare(&files("main"), &files("change"));
    assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
    assert!(stdout(&again).contains("parse: median: SLOWER"));
    assert!(fs::read_to_string(&files("main")[0]).expect("report").contains("1-minute load"));
    // Every place in the order is in one report.
    let all: String = files("main").iter().chain(&files("change")).map(|file| fs::read_to_string(file).expect("report")).collect();
    for place in 1..=12 {
        assert_eq!(all.matches(&format!("\"run {place} of 12, 1-minute load")).count(), 1, "{place}: {all}");
    }
    // The same directory again would mix two comparisons.
    let out = run(&main, &change, &["--out", reports.to_str().expect("utf-8"), "--", "cat", "times.txt"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("is not empty"), "{}", stderr(&out));
}

#[test]
fn run_takes_only_the_times_asked_for() {
    let d = dir("only");
    let main = side(&d, "main", "parse: 10 ms\nlex: 2 ms\n");
    let out = run(&main, &main, &["--runs", "4", "--only", "lex", "--", "cat", "times.txt"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("lex: NO REAL DIFFERENCE") && !stdout(&out).contains("parse"), "{}", stdout(&out));
    let out = run(&main, &main, &["--only", "format", "--", "cat", "times.txt"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("It prints:\nparse\nlex"), "{}", stderr(&out));
}

#[test]
fn run_times_the_command_itself_and_says_when_the_answers_differ() {
    let d = dir("wall");
    let main = side(&d, "main", "1 finding\n");
    let change = side(&d, "change", "2 findings\n");
    let out = run(&main, &change, &["--wall", "--runs", "4", "--", "cat", "{}/times.txt"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("wall time: ") && stdout(&out).contains("print different output"), "{}", stdout(&out));
    // grep finds nothing and says so with 1.
    let args = ["--wall", "--runs", "4", "--exit", "1", "--", "grep", "nothing", "{}/times.txt"];
    let out = run(&main, &main, &args);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!stdout(&out).contains("print different output"), "{}", stdout(&out));
}

#[test]
fn run_without_an_answer_exits_2() {
    let d = dir("run_fails");
    let main = side(&d, "main", "parse: 10 ms\n");
    let other = side(&d, "other", "format: 10 ms\n");
    let quiet = side(&d, "quiet", "all is well\n");
    let nowhere = d.join("nowhere");
    let cat = ["--runs", "4", "--", "cat", "times.txt"];
    for (change, args, message) in [
        (&main, &["--runs", "4", "--", "cat", "missing.txt"][..], "main failed (exit status: 1)"),
        (&main, &["--", "no-such-program-here"][..], "can't run no-such-program-here"),
        (&main, &["--runs", "3", "--", "cat", "times.txt"][..], "3 runs of each can't decide 1 metrics"),
        (&quiet, &cat[..], "change prints no time on standard output"),
        (&other, &cat[..], "print no time with the same name: \"format\", \"parse\""),
        (&nowhere, &cat[..], "is not a directory"),
    ] {
        let out = run(&main, change, args);
        assert_eq!(out.status.code(), Some(2), "{message}: {}", stderr(&out));
        assert!(stderr(&out).contains(message), "{message}: {}", stderr(&out));
        assert_eq!(out.stdout, b"", "{message}");
    }
}

/// A crate whose benchmark is `main`, with a workspace of its own so that cargo doesn't look above it.
fn bench_crate(dir: &Path, name: &str, main: &str) -> PathBuf {
    let at = dir.join(name);
    fs::create_dir_all(&at).expect("create crate");
    let manifest = "[package]\nname = \"b\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n\n[lib]\npath = \"lib.rs\"\nbench = false\n\n[[bench]]\nname = \"b\"\npath = \"b.rs\"\nharness = false\n";
    fs::write(at.join("Cargo.toml"), manifest).expect("write manifest");
    fs::write(at.join("lib.rs"), "").expect("write lib");
    fs::write(at.join("b.rs"), main).expect("write bench");
    at
}

/// `perf-report run` of 4 runs with cargo, and with `target` as `CARGO_TARGET_DIR` if there is one.
fn run_cargo(main: &Path, change: &Path, target: Option<&Path>, cargo: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_perf-report"));
    command.args(["run", "--runs", "4", "--timeout", "120", "--main"]).arg(main).arg("--change").arg(change).arg("--");
    command.args(cargo).env_remove("CARGO_TARGET_DIR").env_remove("CARGO_BUILD_BUILD_DIR").env_remove("CARGO_BUILD_TARGET_DIR");
    if let Some(target) = target {
        command.env("CARGO_TARGET_DIR", target);
    }
    command.output().expect("run perf-report")
}

/// From the review of #19: in one target folder cargo took the change for built already and ran main's program for
/// both: a change twice as slow was NO REAL DIFFERENCE.
#[test]
fn two_checkouts_with_one_target_folder_are_built_apart() {
    let d = dir("shared_target");
    // The change is older than main's build, as a checkout made earlier is.
    let change = bench_crate(&d, "change", "fn main() { println!(\"b: 20 ms\"); }");
    let main = bench_crate(&d, "main", "fn main() { println!(\"b: 10 ms\"); }");
    let bench = ["cargo", "bench", "--offline", "-q", "--bench", "b"];
    let out = run_cargo(&main, &change, Some(&d.join("target")), &bench);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("b: SLOWER") && stdout(&out).contains("+100%"), "{}", stdout(&out));
    // A folder in the command itself can't be set apart: no answer, and not a wrong one.
    let folder = d.join("asked");
    let mut asked = bench.to_vec();
    asked.extend(["--target-dir", folder.to_str().expect("utf-8")]);
    let out = run_cargo(&main, &change, None, &asked);
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    assert!(stderr(&out).contains("main and the change both ran ") && stderr(&out).contains("was not built"), "{}", stderr(&out));
}

/// From the review of #19: the stop looked for cargo's `Compiling`, which `-q` doesn't print and color hides.
#[test]
fn code_that_changes_between_the_runs_stops_them_whatever_cargo_prints() {
    // On its third run the change's benchmark edits its own source, for the next one.
    let edits_itself = r#"fn main() {
    println!("b: 20 ms");
    let count = std::fs::read_to_string("count").unwrap_or_default() + "x";
    std::fs::write("count", &count).unwrap();
    if count.len() == 3 {
        std::fs::write("b.rs", "fn main() { println!(\"b: 30 ms\"); }").unwrap();
    }
}"#;
    for (name, cargo) in [
        ("quiet", &["cargo", "bench", "--offline", "-q", "--bench", "b"][..]),
        ("color", &["cargo", "--color", "always", "bench", "--offline", "--bench", "b"][..]),
    ] {
        let d = dir(&format!("edited_{name}"));
        let main = bench_crate(&d, "main", "fn main() { println!(\"b: 10 ms\"); }");
        let change = bench_crate(&d, "change", edits_itself);
        let out = run_cargo(&main, &change, None, cargo);
        assert_eq!(out.status.code(), Some(2), "{name}: {}", stdout(&out));
        assert!(stderr(&out).contains("change ran another program in run 3"), "{name}: {}", stderr(&out));
    }
}

#[test]
fn run_leaves_to_chance_which_side_goes_first() {
    let d = dir("order");
    let main = side(&d, "main", "parse: 10 ms\n");
    let change = side(&d, "change", "parse: 10 ms\n");
    let out = run(&main, &change, &["--runs", "20", "--", "cat", "times.txt"]);
    let text = stderr(&out);
    let order: Vec<&str> =
        text.lines().filter_map(|l| l.strip_prefix("run ")?.split_once(", ")?.1.split_once(':')).map(|(side, _)| side).collect();
    assert_eq!(order.len(), 40, "{text}");
    assert!(order.chunks(2).all(|round| round[0] != round[1]), "each side once in a round: {text}");
    // By chance one side is first in all 20 rounds in one of 500,000 tests.
    for side in ["main", "change"] {
        assert!(order.chunks(2).any(|round| round[0] == side), "{side} is never first: {text}");
    }
}

const CANT_TELL_WHICH: &str = "can't tell which program ran";

/// From the second review of #19: a script that builds in a shared folder and starts the program itself ran main's
/// for both, NO REAL DIFFERENCE, and nothing said so. perf-report can't see it, and says that.
#[test]
fn a_script_that_starts_what_it_built_is_said_to_be_unseen() {
    let d = dir("unseen");
    let script = "cargo build --offline -q --release --target-dir ../shared && exec ../shared/release/b\n";
    // The change is older than main's build.
    let sides = ["change", "main"].map(|name| {
        let at = bench_crate(&d, name, "");
        fs::create_dir_all(at.join("src")).expect("create src");
        let ms = if name == "main" { 10 } else { 20 };
        fs::write(at.join("src/main.rs"), format!("fn main() {{ println!(\"b: {ms} ms\"); }}")).expect("write main");
        fs::write(at.join("bench.sh"), format!("#!/bin/sh\n{script}")).expect("write script");
        at
    });
    for command in [&["sh", "bench.sh"][..], &["/bin/sh", "bench.sh"]] {
        let out = run_cargo(&sides[1], &sides[0], None, command);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(stdout(&out).contains(CANT_TELL_WHICH), "{command:?}: {}", stdout(&out));
        assert!(!stdout(&out).contains("byte for byte"), "{command:?}: {}", stdout(&out));
    }
    // A script that leaves the start to cargo is seen, and so is a program by its path.
    for at in &sides {
        fs::write(at.join("bench.sh"), "cargo run --offline -q --release\n").expect("write script");
    }
    let out = run_cargo(&sides[1], &sides[0], None, &["sh", "bench.sh"]);
    assert!(stdout(&out).contains("b: SLOWER") && !stdout(&out).contains(CANT_TELL_WHICH), "{}{}", stdout(&out), stderr(&out));
    let out = run_cargo(&sides[1], &sides[0], None, &["{}/target/release/b"]);
    assert!(stdout(&out).contains("b: SLOWER") && !stdout(&out).contains(CANT_TELL_WHICH), "{}{}", stdout(&out), stderr(&out));
}

const ONLY_THESE: &str = "only programs that cargo or the command itself starts were compared";

/// A benchmark that starts the crate's command-line tool, which prints the time.
fn tool_crate(dir: &Path, name: &str, ms: u32, bench: &str) -> PathBuf {
    let at = bench_crate(dir, name, bench);
    fs::create_dir_all(at.join("src")).expect("create src");
    fs::write(at.join("src/main.rs"), format!("fn main() {{ println!(\"b: {ms} ms\"); }}")).expect("write tool");
    at
}

/// From the third review of #19: the benchmark's bytes stay, and the tool it starts was built again midway. Equal
/// builds were SLOWER by 200%, and nothing said so.
#[test]
fn a_tool_that_the_benchmark_starts_and_that_is_built_again_stops_the_runs() {
    let edits_the_tool = r#"fn main() {
    std::process::Command::new(env!("CARGO_BIN_EXE_b")).status().unwrap();
    let count = std::fs::read_to_string("count").unwrap_or_default() + "x";
    std::fs::write("count", &count).unwrap();
    if count.len() == 3 {
        std::fs::write("src/main.rs", "fn main() { println!(\"b: 30 ms\"); }").unwrap();
    }
}"#;
    let starts_the_tool = r#"fn main() { std::process::Command::new(env!("CARGO_BIN_EXE_b")).status().unwrap(); }"#;
    let d = dir("tool_edited");
    let main = tool_crate(&d, "main", 10, starts_the_tool);
    let change = tool_crate(&d, "change", 10, edits_the_tool);
    let out = run_cargo(&main, &change, None, &["cargo", "--color", "always", "bench", "--offline", "--bench", "b"]);
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    assert!(stderr(&out).contains("cargo compiled b v0.0.0") && stderr(&out).contains("for change in run 3"), "{}", stderr(&out));
}

/// With a fixed path in a shared folder the tool can be the other side's, which can't be seen: the report says what was
/// compared.
#[test]
fn the_report_says_that_only_what_cargo_starts_was_compared() {
    let d = dir("fixed_path");
    let starts_a_fixed_path = r#"fn main() { std::process::Command::new("../shared/release/b").status().unwrap(); }"#;
    let change = tool_crate(&d, "change", 20, starts_a_fixed_path);
    let main = tool_crate(&d, "main", 10, starts_a_fixed_path);
    for at in [&main, &change] {
        fs::create_dir_all(at.join(".cargo")).expect("create .cargo");
        fs::write(at.join(".cargo/config.toml"), "[build]\ntarget-dir = \"../shared\"\n").expect("write config");
    }
    let built = Command::new("cargo")
        .args(["build", "--offline", "-q", "--release"])
        .current_dir(&main)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .env_remove("CARGO_BUILD_TARGET_DIR")
        .output()
        .expect("run cargo");
    assert!(built.status.success(), "{}", stderr(&built));
    let out = run_cargo(&main, &change, None, &["cargo", "bench", "--offline", "--bench", "b"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stderr(&out).contains("each in its own folder"), "a relative folder in the config is seen as shared: {}", stderr(&out));
    assert!(stdout(&out).contains(ONLY_THESE), "{}", stdout(&out));
}

/// Cargo splits its runner at spaces, and every run failed.
#[test]
fn a_temporary_folder_with_a_space_in_its_path_is_no_problem() {
    let d = dir("space");
    let temporary = d.join("a b");
    fs::create_dir_all(&temporary).expect("create folder");
    let main = bench_crate(&d, "main", "fn main() { println!(\"b: 10 ms\"); }");
    let change = bench_crate(&d, "change", "fn main() { println!(\"b: 20 ms\"); }");
    let out = Command::new(env!("CARGO_BIN_EXE_perf-report"))
        .args(["run", "--runs", "4", "--timeout", "60", "--main"])
        .arg(&main)
        .arg("--change")
        .arg(&change)
        .args(["--", "cargo", "bench", "--offline", "-q", "--bench", "b"])
        .env("TMPDIR", &temporary)
        .output()
        .expect("run perf-report");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("b: SLOWER") && !stdout(&out).contains(CANT_TELL_WHICH), "{}", stdout(&out));
}

/// Rustdoc runs each doc test through the runner and deletes it: `cargo test` had no answer.
#[test]
fn doc_tests_that_are_gone_after_the_run_dont_matter() {
    let d = dir("doc_tests");
    let sides = [10, 20].map(|ms| {
        let at = bench_crate(&d, &format!("ms{ms}"), "fn main() {}");
        let lib = format!("/// ```\n/// assert_eq!(1, 1);\n/// ```\npub fn f() {{}}\n#[test]\nfn t() {{ println!(\"\\nb: {ms} ms\"); }}\n");
        fs::write(at.join("lib.rs"), lib).expect("write lib");
        at
    });
    let out = run_cargo(&sides[0], &sides[1], None, &["cargo", "test", "--offline", "-q", "--", "--nocapture"]);
    // `--nocapture` goes to the doc tests as well.
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("b: SLOWER"), "{}", stdout(&out));
}

/// The inner one's runner was the outer one, which started itself again without end.
#[test]
fn perf_report_can_time_a_perf_report() {
    let d = dir("nested");
    let main = bench_crate(&d, "main", "fn main() { println!(\"b: 10 ms\"); }");
    let change = bench_crate(&d, "change", "fn main() { println!(\"b: 20 ms\"); }");
    let program = env!("CARGO_BIN_EXE_perf-report");
    let out = Command::new(program)
        .args(["run", "--wall", "--runs", "4", "--timeout", "60", "--main"])
        .arg(&main)
        .arg("--change")
        .arg(&change)
        .args(["--", program, "run", "--runs", "4", "--main", ".", "--change", "."])
        .args(["--", "cargo", "bench", "--offline", "-q", "--bench", "b"])
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("run perf-report");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(!stdout(&out).contains(CANT_TELL_WHICH), "the outer one sees the programs too: {}", stdout(&out));
}

#[test]
fn a_runner_in_cargos_config_is_said_to_be_left_out() {
    let d = dir("config_runner");
    let main = bench_crate(&d, "main", "fn main() { println!(\"b: 10 ms\"); }");
    fs::create_dir_all(main.join(".cargo")).expect("create .cargo");
    fs::write(main.join(".cargo/config.toml"), "[target.'cfg(all())']\nrunner = \"false\"\n").expect("write config");
    let out = run_cargo(&main, &main, None, &["cargo", "bench", "--offline", "-q", "--bench", "b"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.matches("names a runner for cargo: it was not used").count(), 1, "{text}");
}

/// Waits until nothing runs with `id` as its process id, or fails.
fn is_gone(id: &str) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(10) {
        let out = Command::new("/bin/ps").args(["-o", "stat=", "-p", id]).output().expect("run ps");
        let state = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if state.is_empty() || state.starts_with('Z') {
            return true;
        }
    }
    false
}

/// A script that starts `sleep` in the background, writes its process id to `id` and then runs `last`.
fn starts_a_sleep(dir: &Path, last: &str) -> PathBuf {
    let script = dir.join("bench.sh");
    fs::write(&script, format!("sleep 60 &\necho $! >id.new\nmv id.new id\n{last}\n")).expect("write script");
    script
}

#[test]
fn a_run_that_takes_too_long_is_stopped_with_what_it_started() {
    let d = dir("too_long");
    starts_a_sleep(&d, "wait");
    let out = run(&d, &d, &["--timeout", "1", "--", "sh", "bench.sh"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("main: stopped after 1 s"), "{}", stderr(&out));
    assert!(is_gone(fs::read_to_string(d.join("id")).expect("id").trim()));
}

/// Something left behind that holds the output was waited for: 3 s a run in the review's case.
#[test]
fn what_a_run_leaves_behind_is_stopped() {
    let d = dir("left_behind");
    starts_a_sleep(&d, "echo parse: 10 ms");
    let started = std::time::Instant::now();
    let out = run(&d, &d, &["--runs", "4", "--timeout", "20", "--", "sh", "bench.sh"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("both sides are one build"), "{}", stdout(&out));
    assert!(started.elapsed() < std::time::Duration::from_secs(50));
    assert!(is_gone(fs::read_to_string(d.join("id")).expect("id").trim()));
}

#[test]
fn stopping_perf_report_stops_the_benchmark() {
    let d = dir("stopped");
    starts_a_sleep(&d, "wait");
    let child = Command::new(env!("CARGO_BIN_EXE_perf-report"))
        .args(["run", "--timeout", "20", "--main"])
        .arg(&d)
        .arg("--change")
        .arg(&d)
        .args(["--", "sh", "bench.sh"])
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("start perf-report");
    let started = std::time::Instant::now();
    while !d.join("id").exists() && started.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::yield_now();
    }
    let killed = Command::new("/bin/kill").args(["-TERM", &child.id().to_string()]).status().expect("run kill");
    assert!(killed.success());
    let out = child.wait_with_output().expect("wait");
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("told to stop"), "{}", stderr(&out));
    assert!(is_gone(fs::read_to_string(d.join("id")).expect("id").trim()));
}
