//! Thin CLI binary entrypoint for `cuju-runner`.

use std::process::ExitCode;

fn main() -> ExitCode {
    match cuju_runner::run_cli(std::env::args().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cuju-runner error: {error}");
            ExitCode::FAILURE
        }
    }
}
