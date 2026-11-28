//! `rmlc`: the command-line entry point. Each subcommand is a thin wrapper around a library function.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "rmlc",
    about = "Compile RML sources into a Minecraft adventure map"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Parse RML files (and everything they import) and report syntax errors.
    Parse {
        /// The root file, e.g. examples/lamplighter/map.rml
        file: PathBuf,
        /// Print the syntax tree.
        #[arg(long)]
        dump: bool,
    },
    /// Write a small hand-built demo world (tests the world/datapack back end). Prints where
    /// things were placed as KEY=value lines (used by scripts/smoke-test.sh).
    DemoWorld {
        /// Output world folder (replaced if it holds an earlier world).
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 0)]
        seed: u64,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Parse { file, dump } => {
            let _ = (file, dump);
            eprintln!("parse: not implemented yet");
            ExitCode::FAILURE
        }
        Command::DemoWorld { out, seed } => match rml::demo::write(&out, seed) {
            Ok(report) => {
                print!("{report}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("demo-world: {e}");
                ExitCode::FAILURE
            }
        },
    }
}
