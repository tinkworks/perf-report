//! Compares a change's performance numbers with main's, and says which differences are real.

mod compare;
mod report;
mod stats;

use std::path::PathBuf;
use std::process::ExitCode;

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
    /// Each run is a report file. Exit code 0: compared. 2: no answer, because a report is missing,
    /// broken or too large, or there is nothing to compare. 3: the runs are from different kinds
    /// of machine.
    Compare {
        /// Reports of runs of main.
        #[arg(long, required = true, num_args = 1.., value_name = "FILE")]
        main: Vec<PathBuf>,
        /// Reports of runs of the change.
        #[arg(long, required = true, num_args = 1.., value_name = "FILE")]
        change: Vec<PathBuf>,
    },
}

fn main() -> ExitCode {
    let Cli { command: Command::Compare { main, change } } = Cli::parse();
    let result = compare::read_runs("main", &main)
        .and_then(|main| compare::read_runs("the change", &change).map(|change| (main, change)))
        .and_then(|(main, change)| compare::compare(main, change));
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
