//! Thin binary entrypoint for the unified `cuju` CLI.

use std::process::ExitCode;

fn main() -> ExitCode {
    match cuju_cli::run_cli(std::env::args().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cuju error: {error}");
            ExitCode::FAILURE
        }
    }
}
