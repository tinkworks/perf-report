//! Which program a run really ran. Cargo decides that, and what it prints can't be relied on (`-q`, colors), so
//! perf-report is cargo's "runner" for the time: cargo starts it with the path of the program it built, and it notes the
//! path and becomes that program. The files are then compared by their bytes.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hasher};
use std::io::{Read, Write};
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

/// The first argument with which cargo starts this program as its runner.
pub(crate) const AS_RUNNER: &str = "__ran";
/// The file to note paths in.
const NOTES: &str = "PERF_REPORT_NOTES";
/// The runner that the variable named before.
const NEXT: &str = "PERF_REPORT_NEXT_RUNNER";

/// A program file as it was when it ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Program {
    pub(crate) path: PathBuf,
    pub(crate) hash: u64,
    /// Read by an interpreter, so that the same bytes can do different things in different places.
    pub(crate) script: bool,
}

impl Program {
    pub(crate) fn read(path: &Path) -> Result<Self, String> {
        let failed = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut file = File::open(path).map_err(failed)?;
        let mut hasher = DefaultHasher::new();
        let mut buffer = vec![0; 1 << 16];
        let mut start = [0; 2];
        let mut first = true;
        loop {
            let n = file.read(&mut buffer).map_err(failed)?;
            if n == 0 {
                break;
            }
            if first && n >= 2 {
                start.copy_from_slice(&buffer[..2]);
            }
            first = false;
            hasher.write(&buffer[..n]);
        }
        Ok(Self { path: fs::canonicalize(path).map_err(failed)?, hash: hasher.finish(), script: start == *b"#!" })
    }
}

/// Notes the program that cargo wants to run, and becomes it. `args` are the program and its arguments.
pub(crate) fn as_runner(args: &[OsString]) -> ExitCode {
    let Some((program, rest)) = args.split_first() else {
        eprintln!("perf-report: {AS_RUNNER} is for cargo only");
        return ExitCode::from(2);
    };
    if let Err(e) = note(Path::new(program)) {
        eprintln!("perf-report: can't note that cargo ran {}: {e}", program.display());
        return ExitCode::from(2);
    }
    let next = std::env::var(NEXT).unwrap_or_default();
    let mut words = next.split_whitespace().map(OsString::from).chain([program.clone()]).chain(rest.iter().cloned());
    let e = Command::new(words.next().expect("the program at least")).args(words).exec();
    eprintln!("perf-report: can't run {}: {e}", program.display());
    ExitCode::from(2)
}

fn note(program: &Path) -> std::io::Result<()> {
    let notes = std::env::var_os(NOTES).ok_or_else(|| std::io::Error::other(format!("{NOTES} isn't set")))?;
    let mut line = fs::canonicalize(program)?.into_os_string().into_encoded_bytes();
    line.push(b'\n');
    OpenOptions::new().create(true).append(true).open(notes)?.write_all(&line)
}

/// Asks cargo in `directory`, and gives nothing if there is no cargo or it has no answer.
fn cargo(directory: Option<&Path>, args: &[&str]) -> Option<String> {
    let mut command = Command::new("cargo");
    if let Some(directory) = directory {
        command.current_dir(directory);
    }
    let out = command.args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Listens to which programs cargo runs. Its folder is removed at the end.
pub(crate) struct Runner {
    folder: PathBuf,
    environment: Vec<(String, OsString)>,
}

impl Runner {
    /// Nothing if there is no cargo in `directory`.
    pub(crate) fn new(directory: Option<&Path>) -> Result<Option<Self>, String> {
        let Some(version) = cargo(directory, &["-vV"]) else { return Ok(None) };
        let Some(host) = version.lines().find_map(|line| line.strip_prefix("host: ")) else { return Ok(None) };
        #[expect(clippy::disallowed_methods, reason = "not a test: a folder of this process alone, removed at the end")]
        let folder = std::env::temp_dir().join(format!("perf-report-{}", std::process::id()));
        let failed = |e: std::io::Error| format!("{}: {e}", folder.display());
        fs::create_dir(&folder).map_err(failed)?;
        let mut runner = Self { folder: folder.clone(), environment: Vec::new() };
        // Cargo splits the variable at spaces, so the program's own path can't be in it.
        let link = folder.join("perf-report");
        symlink(std::env::current_exe().map_err(failed)?, &link).map_err(failed)?;
        let variable = format!("CARGO_TARGET_{}_RUNNER", host.trim().to_uppercase().replace(['-', '.'], "_"));
        if let Some(next) = std::env::var_os(&variable) {
            runner.environment.push((NEXT.into(), next));
        }
        let mut value = link.into_os_string();
        value.push(format!(" {AS_RUNNER}"));
        runner.environment.push((variable, value));
        runner.environment.push((NOTES.into(), runner.notes().into_os_string()));
        Ok(Some(runner))
    }

    fn notes(&self) -> PathBuf {
        self.folder.join("ran")
    }

    pub(crate) fn environment(&self) -> &[(String, OsString)] {
        &self.environment
    }

    /// The programs that cargo ran since the last call, in order.
    pub(crate) fn ran(&self) -> Result<Vec<Program>, String> {
        let notes = self.notes();
        let Ok(text) = fs::read_to_string(&notes) else { return Ok(Vec::new()) };
        fs::remove_file(&notes).map_err(|e| format!("{}: {e}", notes.display()))?;
        text.lines().map(|path| Program::read(Path::new(path))).collect()
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Where cargo builds in `directory`: its target folder, and the folder for what is in between, which can be another.
fn build_folders(directory: &Path) -> Option<[PathBuf; 2]> {
    let text = cargo(Some(directory), &["metadata", "--no-deps", "--format-version", "1"])?;
    let metadata: serde_json::Value = serde_json::from_str(&text).ok()?;
    let target = metadata["target_directory"].as_str()?;
    Some([target.into(), metadata["build_directory"].as_str().unwrap_or(target).into()])
}

/// For two directories that cargo builds in one folder, a folder for each, as variables for cargo. In one folder cargo
/// takes the two for the same package, and the second side's sources, when older than the first side's build, for
/// built already: it then runs the first side's program for both.
pub(crate) fn folders_apart(directories: [&Path; 2]) -> Option<[Vec<(String, OsString)>; 2]> {
    let [a, b] = [build_folders(directories[0])?, build_folders(directories[1])?];
    if directories[0] == directories[1] || !a.iter().any(|folder| b.contains(folder)) {
        return None;
    }
    Some(directories.map(|directory| {
        // Named by the directory, so that a later run with another one doesn't meet this one's build.
        let mut hasher = DefaultHasher::new();
        hasher.write(directory.as_os_str().as_encoded_bytes());
        let folder = a[0].join("perf-report").join(format!("{:016x}", hasher.finish())).into_os_string();
        ["CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"].map(|name| (name.to_string(), folder.clone())).to_vec()
    }))
}
