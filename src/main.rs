//! Compares a change's performance numbers with main's, and says which differences are real.

use std::process::ExitCode;

use clap::Parser;

/// No answer: nothing was done.
const NO_ANSWER: u8 = 2;

#[derive(Parser)]
#[command(name = "perf-report", version, about)]
struct Cli {}

fn main() -> ExitCode {
    let Cli {} = Cli::parse();
    eprintln!("perf-report: nothing is built yet, so nothing was done");
    ExitCode::from(NO_ANSWER)
}
