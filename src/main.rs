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
    /// Parse and check RML files (and everything they import): names, types, tags, events.
    /// Prints every diagnostic and a summary; fails only on errors.
    Check {
        /// The root file, e.g. examples/lamplighter/map.rml
        file: PathBuf,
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
            let prog = rml::syntax::load(&file);
            if dump {
                for f in &prog.files {
                    println!("== {} ==", prog.sources.get(f.file).path.display());
                    println!("{:#?}", f.items);
                }
            }
            eprint!("{}", prog.render_diagnostics());
            let errors = prog.diagnostics.iter().filter(|d| d.is_error()).count();
            eprintln!("parsed {} file(s): {} error(s)", prog.files.len(), errors);
            if prog.has_errors() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Command::Check { file } => {
            let checked = rml::check::check_path(&file);
            eprint!("{}", checked.program.render_diagnostics());
            let (errors, warnings) = (checked.errors(), checked.warnings());
            // The prelude is not one of the user's files.
            let files = checked.program.files.len() - 1;
            eprintln!("checked {files} file(s): {errors} error(s), {warnings} warning(s)");
            if errors > 0 {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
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
