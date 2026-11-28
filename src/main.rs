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
    /// Expand the map (components, params, properties, styles, templating) and print the
    /// instance tree, or the subtree at PATH, with where every value came from.
    Explain {
        /// The root file, e.g. examples/tiny/map.rml
        file: PathBuf,
        /// A path from the tree (`tiny_hollow/map/garden`), or its last segments (`garden`).
        path: Option<String>,
        #[arg(long, default_value_t = 0)]
        seed: u64,
    },
    /// Compile the map into a world folder (with its datapack): expand, run `build` scripts,
    /// lay out, realize. Prints where things went as KEY=value lines on stdout (used by
    /// scripts/smoke-test.sh) and a summary on stderr.
    Build {
        /// The root file, e.g. examples/tiny/map.rml
        file: PathBuf,
        /// Output world folder (replaced if it holds an earlier world).
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 0)]
        seed: u64,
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
        Command::Explain { file, path, seed } => {
            let checked = rml::check::check_path(&file);
            if checked.errors() > 0 {
                eprint!("{}", checked.program.render_diagnostics());
                eprintln!(
                    "explain: {} error(s); fix them first (`rmlc check`)",
                    checked.errors()
                );
                return ExitCode::FAILURE;
            }
            let exp = rml::expand::expand_map(&checked, seed);
            for d in &exp.diagnostics {
                eprint!("{}", d.render(&checked.program.sources));
            }
            match rml::expand::explain::explain(&exp, &checked.program.sources, path.as_deref()) {
                Ok(text) => print!("{text}"),
                Err(e) => {
                    eprintln!("explain: {e}");
                    return ExitCode::FAILURE;
                }
            }
            let n: usize = exp.placeholders.values().map(Vec::len).sum();
            if n > 0 {
                let names: Vec<&str> = exp.placeholders.keys().map(String::as_str).collect();
                eprintln!(
                    "{n} placeholder element(s) left unexpanded ({} component(s) not defined yet): {}",
                    names.len(),
                    names.join(", ")
                );
            }
            if exp.errors() > 0 {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Command::Build { file, out, seed } => {
            let checked = rml::check::check_path(&file);
            if checked.errors() > 0 {
                eprint!("{}", checked.program.render_diagnostics());
                eprintln!(
                    "build: {} error(s); fix them first (`rmlc check`)",
                    checked.errors()
                );
                return ExitCode::FAILURE;
            }
            match rml::compile::compile(&checked, seed) {
                Ok(c) => {
                    for d in &c.diagnostics {
                        eprint!("{}", d.render(&checked.program.sources));
                    }
                    if let Err(e) = rml::compile::write(&c, &out) {
                        eprintln!("build: {e}");
                        return ExitCode::FAILURE;
                    }
                    eprint!("{}", c.report.summary());
                    eprintln!("wrote {}", out.display());
                    print!("{}", c.report.env());
                    ExitCode::SUCCESS
                }
                Err(diags) => {
                    for d in &diags {
                        eprint!("{}", d.render(&checked.program.sources));
                    }
                    let n = diags.iter().filter(|d| d.is_error()).count();
                    eprintln!("build: {n} error(s)");
                    ExitCode::FAILURE
                }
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
