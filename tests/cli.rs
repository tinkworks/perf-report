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
