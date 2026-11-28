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
    }
}
