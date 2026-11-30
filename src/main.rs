use std::process::ExitCode;

use clap::Parser;

use ein::app;
use ein::cli::Cli;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match app::run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ein: {error}");
            ExitCode::from(error.exit_code())
        }
    }
}
