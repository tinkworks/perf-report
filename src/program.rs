//! Which program a run really ran. Cargo decides that, and what it prints can't be relied on (`-q`, colors), so
//! perf-report is cargo's "runner" for the time: cargo starts it with the path of the program it built, and it notes the
//! path and becomes that program. The files are then compared by their bytes.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hasher};
use std::io::{Read, Write};
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

/// The first argument with which cargo starts this program as its runner.
pub(crate) const AS_RUNNER: &str = "__ran";
/// In the folder that the link to this program is in: where to note paths, and the runner that was set before. Files
/// beside the link and not variables, so that a perf-report run by another one's cargo doesn't take the other's.
const NOTES: &str = "ran";
const NEXT: &str = "next";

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

/// Notes the program that cargo wants to run, and becomes it. `link` is the path this was started by, and `args` are the
/// program and its arguments.
pub(crate) fn as_runner(link: &Path, args: &[OsString]) -> ExitCode {
    let (Some((program, rest)), Some(folder)) = (args.split_first(), link.parent()) else {
        eprintln!("perf-report: {AS_RUNNER} is for cargo only");
        return ExitCode::from(2);
    };
    if let Err(e) = note(Path::new(program), folder) {
        eprintln!("perf-report: can't note that cargo ran {}: {e}", program.display());
        return ExitCode::from(2);
    }
    let next = fs::read_to_string(folder.join(NEXT)).unwrap_or_default();
    let mut words = next.split_whitespace().map(OsString::from).chain([program.clone()]).chain(rest.iter().cloned());
    let e = Command::new(words.next().expect("the program at least")).args(words).exec();
    eprintln!("perf-report: can't run {}: {e}", program.display());
    ExitCode::from(2)
}

fn note(program: &Path, folder: &Path) -> std::io::Result<()> {
    let mut line = fs::canonicalize(program)?.into_os_string().into_encoded_bytes();
    line.push(b'\n');
    // The file is there from the start: without it, this isn't a folder of perf-report.
    OpenOptions::new().append(true).open(folder.join(NOTES))?.write_all(&line)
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
    /// The variable that names cargo's runner, and this program as its value.
    variable: (String, OsString),
    /// Whether the variable had a value before, which is then run as well.
    pub(crate) replaces: bool,
}

impl Runner {
    /// Nothing if there is no cargo in `directory`.
    pub(crate) fn new(directory: Option<&Path>) -> Result<Option<Self>, String> {
        let Some(version) = cargo(directory, &["-vV"]) else { return Ok(None) };
        let Some(host) = version.lines().find_map(|line| line.strip_prefix("host: ")) else { return Ok(None) };
        #[expect(clippy::disallowed_methods, reason = "not a test: a folder of this process alone, removed at the end")]
        let mut temporary = std::env::temp_dir();
        // Cargo splits the variable at spaces, so there can be none in the path of the link.
        if temporary.to_string_lossy().contains(char::is_whitespace) {
            temporary = "/tmp".into();
        }
        let folder = temporary.join(format!("perf-report-{}", std::process::id()));
        let failed = |e: std::io::Error| format!("{}: {e}", folder.display());
        fs::create_dir(&folder).map_err(failed)?;
        let mut runner = Self { folder: folder.clone(), variable: Default::default(), replaces: false };
        File::create_new(folder.join(NOTES)).map_err(failed)?;
        // The program's own path can have a space in it.
        let link = folder.join("perf-report");
        symlink(std::env::current_exe().map_err(failed)?, &link).map_err(failed)?;
        let variable = format!("CARGO_TARGET_{}_RUNNER", host.trim().to_uppercase().replace(['-', '.'], "_"));
        if let Some(next) = std::env::var_os(&variable) {
            fs::write(folder.join(NEXT), next.as_encoded_bytes()).map_err(failed)?;
            runner.replaces = true;
        }
        let mut value = link.into_os_string();
        value.push(format!(" {AS_RUNNER}"));
        runner.variable = (variable, value);
        Ok(Some(runner))
    }

    pub(crate) fn variable(&self) -> &(String, OsString) {
        &self.variable
    }

    /// The programs that cargo ran since the last call, in order. Those that are gone are left out: rustdoc builds each
    /// doc test, runs it through the runner and deletes it.
    pub(crate) fn ran(&self) -> Result<Vec<Program>, String> {
        let notes = self.folder.join(NOTES);
        let failed = |e: std::io::Error| format!("{}: {e}", notes.display());
        let text = fs::read_to_string(&notes).map_err(failed)?;
        File::create(&notes).map_err(failed)?;
        text.lines().map(Path::new).filter(|path| path.exists()).map(Program::read).collect()
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// The files that configure cargo in `directory` and name a runner, for whatever target. The variable goes before them,
/// so what they name isn't run.
pub(crate) fn configured_runners(directory: &Path) -> Vec<PathBuf> {
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cargo")));
    let folders = directory.ancestors().map(|above| above.join(".cargo")).chain(home);
    let mut files: Vec<PathBuf> = folders
        .flat_map(|folder| ["config.toml", "config"].map(|name| folder.join(name)))
        .filter(|file| fs::read_to_string(file).is_ok_and(|text| names_a_runner(&text)))
        .collect();
    files.sort();
    files.dedup();
    files
}

/// Whether a line of `config` sets a key `runner`, by itself, after a dot or in a table on one line.
fn names_a_runner(config: &str) -> bool {
    config.lines().map(|line| line.split('#').next().unwrap_or_default()).any(|line| {
        line.match_indices("runner").any(|(at, word)| {
            let key_ends = line[at + word.len()..].trim_start_matches(['"', '\'']).trim_start().starts_with('=');
            key_ends && !line[..at].ends_with(|c: char| c.is_alphanumeric() || "_-".contains(c))
        })
    })
}

/// Where cargo builds in `directory`: its target folder, and the folder for what is in between, which can be another.
fn build_folders(directory: &Path) -> Option<[PathBuf; 2]> {
    let text = cargo(Some(directory), &["metadata", "--no-deps", "--format-version", "1"])?;
    let metadata: serde_json::Value = serde_json::from_str(&text).ok()?;
    let target = metadata["target_directory"].as_str()?;
    // Cargo leaves the `..` of a relative folder in its config, so that one folder has a name for each directory.
    let named_once = |folder: &str| {
        Path::new(folder).components().fold(PathBuf::new(), |mut path, part| {
            if part == Component::ParentDir {
                path.pop();
            } else {
                path.push(part);
            }
            path
        })
    };
    Some([named_once(target), named_once(metadata["build_directory"].as_str().unwrap_or(target))])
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runner_is_found_in_cargos_config() {
        for config in [
            "[target.aarch64-apple-darwin]\nrunner = \"wrap\"\n",
            "[target]\n'cfg(unix)'.runner = ['wrap', '-x']",
            "target.x86_64-unknown-linux-gnu = { linker = \"x\", runner=\"wrap\" }",
        ] {
            assert!(names_a_runner(config), "{config}");
        }
        for config in ["", "# runner = \"wrap\"", "[alias]\nrunners = \"x\"\ntest-runner = \"y\"\nr = \"run --bin runner\""] {
            assert!(!names_a_runner(config), "{config}");
        }
    }
}
