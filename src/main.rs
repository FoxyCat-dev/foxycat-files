//! `foxycat-files` entry point (`SPEC-FILES-001` FR-FILES-001).

use std::process::ExitCode;

use foxycat_files::app::run_files;
use foxycat_files::cli::{CliAction, USAGE, parse_args};
use foxycat_files::locale::current_locale;

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

fn main() -> ExitCode {
    init_logging();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let action = match parse_args(&args) {
        Ok(action) => action,
        Err(message) => {
            eprintln!("foxycat-files: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match action {
        CliAction::Help => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        CliAction::Version => {
            println!("foxycat-files {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        CliAction::Run { directory } => match run_files(current_locale(), directory) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                tracing::error!(%message, "foxycat-files failed");
                ExitCode::FAILURE
            }
        },
    }
}
