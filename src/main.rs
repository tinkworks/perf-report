//! Compares a change's performance numbers with main's, and says which differences are real.

use std::process::ExitCode;

use clap::Parser;

#[derive(Parser)]
#[command(name = "perf-report", version, about)]
struct Cli {}

fn main() -> ExitCode {
    let Cli {} = Cli::parse();
    ExitCode::SUCCESS
}
