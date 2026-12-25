//! Compares a change's performance numbers with main's, and says which differences are real.

mod child;
mod compare;
mod import;
mod machine;
mod output;
mod program;
mod report;
mod run;
mod stats;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "perf-report", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Compare several runs of a change with several of main.
    ///
    /// Each file is a run's report, hyperfine's --export-json, or an estimates.json or sample.json of Criterion.
    /// Exit code 0: compared. 2: no answer, because a file is missing, broken, too large or of another format, or there is nothing to compare. 3: the runs are from different kinds
    /// of machine.
    Compare {
        /// Files of runs of main.
        #[arg(long, required = true, num_args = 1.., value_name = "FILE")]
        main: Vec<PathBuf>,
        /// Files of runs of the change.
        #[arg(long, required = true, num_args = 1.., value_name = "FILE")]
        change: Vec<PathBuf>,
        /// Say "can't tell" instead of "no real difference" when the noise could hide a change of more than this.
        #[arg(long, value_name = "PERCENT", value_parser = clap::value_parser!(u8).range(1..=100))]
        within: Option<u8>,
    },
    /// Run a benchmark on main and on the change in turn, and compare the times it prints.
    ///
    /// The command runs in the directory of each side, or, with {} in it, where you are, with the side in place of
    /// {}. The first run of each builds and doesn't count. Exit code 0: compared. 2: no answer, because a run
    /// failed or printed no time, or so few runs can't decide.
    ///
    /// perf-report run --main ../before --change . -- cargo bench --bench parse
    ///
    /// perf-report run --wall --main old/tool --change new/tool -- {} --some-option
    #[command(verbatim_doc_comment)]
    Run {
        /// Main: a directory, or what goes in place of {}.
        #[arg(long, value_name = "DIR")]
        main: String,
        /// The change: a directory, or what goes in place of {}.
        #[arg(long, value_name = "DIR")]
        change: String,
        /// Runs of each side.
        #[arg(long, default_value_t = 8, value_parser = clap::builder::RangedU64ValueParser::<usize>::new().range(1..=stats::MAX_RUNS as u64))]
        runs: usize,
        /// Compare only the times with this text in their name. Repeat it for more.
        #[arg(long, value_name = "TEXT", conflicts_with = "wall")]
        only: Vec<String>,
        /// Time the command itself, from its start to its end, instead of reading what it prints.
        #[arg(long)]
        wall: bool,
        /// The exit code of a run that went well.
        #[arg(long, default_value_t = 0, value_name = "CODE")]
        exit: i32,
        /// Say "can't tell" instead of "no real difference" when the noise could hide a change of more than this.
        #[arg(long, default_value_t = 5, value_name = "PERCENT", value_parser = clap::value_parser!(u8).range(1..=100))]
        within: u8,
        /// Stop a run, and everything it started, after this many seconds.
        #[arg(long, default_value_t = 1800, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(1..=86400))]
        timeout: u64,
        /// Keep each run's report here, in a new or empty directory.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// The benchmark, after `--`. It is started directly, without a shell.
        #[arg(last = true, required = true, value_name = "COMMAND")]
        command: Vec<String>,
    },
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    if args.get(1).is_some_and(|first| first == program::AS_RUNNER) {
        return program::as_runner(Path::new(&args[0]), &args[2..]);
    }
    let result = match Cli::parse().command {
        Command::Compare { main, change, within } => {
            compare::read_runs(&main, &change).and_then(|(main, change)| compare::compare(main, change, within)).map(|answer| answer.text)
        }
        Command::Run { main, change, runs, only, wall, exit, within, timeout, out, command } => {
            let timeout = Duration::from_secs(timeout);
            run::run(&run::Options { main, change, runs, only, wall, exit, within, timeout, out, command })
        }
    };
    match result {
        Ok(report) => {
            print!("{report}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("perf-report: {}", failure.message());
            ExitCode::from(failure.code())
        }
    }
}
