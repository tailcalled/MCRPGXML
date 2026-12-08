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
    /// Raise a limit whose hitting is an error or a warning: `--limit loop=20000` (repeatable).
    #[arg(long = "limit", value_name = "NAME=N", global = true, long_help = rml::limits::help())]
    limits: Vec<String>,
}

/// `--depth N` or `--depth all`.
#[derive(Clone, Copy, Debug)]
enum Depth {
    Levels(usize),
    All,
}

impl std::fmt::Display for Depth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Depth::Levels(n) => write!(f, "{n}"),
            Depth::All => write!(f, "all"),
        }
    }
}

impl std::str::FromStr for Depth {
    type Err = String;
    fn from_str(s: &str) -> Result<Depth, String> {
        if s == "all" {
            return Ok(Depth::All);
        }
        s.parse()
            .map(Depth::Levels)
            .map_err(|_| format!("`{s}` is not a depth: give a number of levels, or `all`"))
    }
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
    /// instance tree, or the subtree at PATH, with where every value came from. Shows a few
    /// levels by default; on a big map write it all to a file (--out) and search that, or
    /// start with --summary, then --find, then one path.
    Explain {
        /// The root file, e.g. examples/tiny/map.rml
        file: PathBuf,
        /// A path from the tree (`tiny_hollow/map/garden`), or its last segments (`garden`).
        path: Option<String>,
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Levels shown below the printed element: a number, or `all` (no limits at all).
        /// Default: 4, or `all` with --out.
        #[arg(long)]
        depth: Option<Depth>,
        /// List the paths of elements with this name (tag, component, ref or id), one per line.
        #[arg(long, conflicts_with = "summary")]
        find: Option<String>,
        /// Structure only: one line per node with its tag, path, source line and kind.
        #[arg(long, conflicts_with_all = ["summary", "find"])]
        outline: bool,
        /// Write the whole tree (or outline) to FILE, with no limits, and print only its size
        /// and how to search it (Grep FILE for a name or path, then Read around the line).
        #[arg(long, value_name = "FILE", conflicts_with_all = ["summary", "find"])]
        out: Option<PathBuf>,
        /// Count the nodes: in total, per kind, per component and per placeholder.
        #[arg(long)]
        summary: bool,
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
        /// How `choose` offers its options: `chat` (clickable lines in the chooser's chat;
        /// the default) or `dialog` (a screen for the chooser).
        #[arg(long, default_value = "chat")]
        choices: String,
        /// Add a debug book for play-testing: given to every player on joining, its lines
        /// teleport to the map's areas and `#id`s, start the public functions of `#id`'d
        /// components and show the state (docs/SCRIPT.md, "Debug build").
        #[arg(long)]
        debug: bool,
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
    /// Render PNG pictures of a world: a top-down map (top.png) and an oblique view
    /// (oblique.png). Prints the files written and any blocks missing from the colour table.
    Render {
        /// The root file of a map: it is built in memory, then drawn with its layout as overlays.
        file: Option<PathBuf>,
        /// Render the hand-built demo world (with its layout as overlays) instead of a map.
        #[arg(long, conflicts_with = "file")]
        demo: bool,
        /// Output folder for the PNG files (created if needed; other files are left alone).
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// The ground to build on: `terrain` (the real terrain engine, as `rmlc build` uses),
        /// `flat` (the stand-in), or `hills` (rolling test ground, to check how buildings meet slopes).
        #[arg(long, default_value = "terrain")]
        ground: String,
        /// Extra close-ups: `X,Z,R` looks at the square of radius R around block column (X, Z)
        /// from all four corners (`look<N>_<facing>.png`). Repeatable.
        #[arg(long)]
        look: Vec<String>,
        /// Cut the `--look` close-ups away above this y (a cross-section: tunnels and rooms
        /// inside a mountain show from above and from the sides).
        #[arg(long)]
        cut: Option<i32>,
    },
    /// Print the library as headers: the prelude (built in) and std/, with signatures, doc
    /// comments and public members, no bodies. Part 1 is for making maps, part 2 for writing
    /// components (builds, road designs, attachments).
    Api {
        /// Only declarations named NAME: a component, an element, an enum, `palette` (for
        /// `palette.*`), `Party` (for `Party.*`), or a member (`say`).
        name: Option<String>,
        /// Only one part: `maps` or `components`.
        #[arg(long)]
        part: Option<String>,
    },
    /// Regenerate the renderer's colour table (data/<version>/block_colors.txt) from the block
    /// textures in the local client jar, read in place (nothing is downloaded or copied).
    GenColors {
        /// The client jar (default: ~/.minecraft/versions/<version>/<version>.jar).
        #[arg(long)]
        jar: Option<PathBuf>,
        /// Where to write the table.
        #[arg(long, default_value = rml::version::BLOCK_COLORS_FILE)]
        out: PathBuf,
    },
}

/// Writes the files diagnostics carry (a picture of a self-intersecting route) into the
/// output folder, saying where.
fn write_attachments(diags: &[rml::syntax::diag::Diagnostic], out: &std::path::Path) {
    let mut done = std::collections::BTreeSet::new();
    for (name, bytes) in diags
        .iter()
        .flat_map(|d| d.files.iter().flat_map(|f| f.iter()))
    {
        if !done.insert(name) {
            continue;
        }
        let path = out.join(name);
        let written = std::fs::create_dir_all(out).and_then(|()| std::fs::write(&path, bytes));
        match written {
            Ok(()) => eprintln!("wrote {}", path.display()),
            Err(e) => eprintln!("{}: {e}", path.display()),
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut limits = Vec::new();
    for l in &cli.limits {
        match rml::limits::parse(l) {
            Ok(v) => limits.push(v),
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    rml::limits::set(limits);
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
            // The road styles and the prelude are not the user's files.
            let files = checked.program.files.len() - 2;
            eprintln!("checked {files} file(s): {errors} error(s), {warnings} warning(s)");
            if errors > 0 {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Command::Explain {
            file,
            path,
            seed,
            depth,
            find,
            summary,
            outline,
            out,
        } => {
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
            use rml::expand::explain;
            let file_text = file.display().to_string();
            let opts = explain::Options {
                query: path.as_deref(),
                depth: match depth {
                    Some(Depth::Levels(n)) => Some(n),
                    Some(Depth::All) => None,
                    None if out.is_some() => None,
                    None => Some(explain::DEFAULT_DEPTH),
                },
                file: &file_text,
                outline,
            };
            let result = if summary {
                explain::summary(&exp, opts.query)
            } else if let Some(name) = &find {
                explain::find(&exp, opts.query, name)
            } else if let Some(out) = &out {
                explain::explain(&exp, &checked.program.sources, &opts).and_then(|text| {
                    let shown = out.display().to_string();
                    std::fs::write(out, &text).map_err(|e| format!("cannot write {shown}: {e}"))?;
                    explain::out_summary(&exp, &opts, &text, &shown)
                })
            } else {
                explain::explain(&exp, &checked.program.sources, &opts)
            };
            match result {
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
        Command::Build {
            file,
            out,
            seed,
            choices,
            debug,
        } => {
            let choices = match choices.as_str() {
                "dialog" => rml::compile::Choices::Dialog,
                "chat" => rml::compile::Choices::Chat,
                other => {
                    eprintln!(
                        "build: `--choices {other}`: the choices are `chat` (the default) and `dialog`"
                    );
                    return ExitCode::FAILURE;
                }
            };
            let opts = rml::compile::Options { choices, debug };
            let checked = rml::check::check_path(&file);
            // The checker's warnings too, as `rmlc check` shows them, before the build's own.
            eprint!("{}", checked.program.render_diagnostics());
            if checked.errors() > 0 {
                eprintln!(
                    "build: {} error(s); fix them first (`rmlc check`)",
                    checked.errors()
                );
                return ExitCode::FAILURE;
            }
            match rml::compile::compile_opts(&checked, seed, &opts) {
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
                    write_attachments(&diags, &out);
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
        Command::Api { name, part } => {
            let part = match part.as_deref().map(|p| (p, rml::api::Part::from_word(p))) {
                None => None,
                Some((_, Some(p))) => Some(p),
                Some((p, None)) => {
                    eprintln!("`--part {p}`: give `maps` or `components`");
                    return ExitCode::FAILURE;
                }
            };
            let lib = match rml::api::Library::load() {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            let opts = rml::api::Options {
                part,
                name: name.clone(),
            };
            let out = rml::api::render(&lib, &opts);
            if out.trim().is_empty() {
                eprintln!(
                    "nothing in the library is named `{}`",
                    name.unwrap_or_default()
                );
                return ExitCode::FAILURE;
            }
            print!("{out}");
            ExitCode::SUCCESS
        }
        Command::GenColors { jar, out } => {
            let jar = jar.unwrap_or_else(|| {
                let home = std::env::var_os("HOME").unwrap_or_default();
                PathBuf::from(home).join(rml::version::texture_colors::CLIENT_JAR)
            });
            let bytes = match std::fs::read(&jar) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!(
                        "gen-colors: {}: {e} (the user's client jar, installed by the launcher)",
                        jar.display()
                    );
                    return ExitCode::FAILURE;
                }
            };
            let blocks = rml::version::registries::RegistryKind::Block.ids();
            match rml::version::texture_colors::generate(&bytes, blocks) {
                Ok(text) => match std::fs::write(&out, &text) {
                    Ok(()) => {
                        let rows = text
                            .lines()
                            .filter(|l| !l.starts_with('#') && !l.is_empty())
                            .count();
                        eprintln!(
                            "wrote {} ({rows} blocks of {})",
                            out.display(),
                            blocks.len()
                        );
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("gen-colors: {}: {e}", out.display());
                        ExitCode::FAILURE
                    }
                },
                Err(e) => {
                    eprintln!("gen-colors: {}: {e}", jar.display());
                    ExitCode::FAILURE
                }
            }
        }
        Command::Render {
            file,
            demo,
            out,
            seed,
            ground,
            look,
            cut,
        } => {
            let mut looks: Vec<(i32, i32, i32)> = Vec::new();
            for l in &look {
                let v: Vec<i32> = l.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                match v.as_slice() {
                    [x, z, r] => looks.push((*x, *z, (*r).clamp(4, 400))),
                    _ => {
                        eprintln!("render: `--look {l}`: expected X,Z,R (three integers)");
                        return ExitCode::FAILURE;
                    }
                }
            }
            let views = match (demo, file) {
                (true, _) => rml::render::demo_views(seed),
                (false, Some(f)) => {
                    let checked = rml::check::check_path(&f);
                    if checked.errors() > 0 {
                        eprint!("{}", checked.program.render_diagnostics());
                        eprintln!("render: {} error(s); fix them first", checked.errors());
                        return ExitCode::FAILURE;
                    }
                    let hills = rml::layout::hills::Hills::default();
                    let flat = rml::layout::ground::FlatGround;
                    let compiled = match ground.as_str() {
                        "terrain" => rml::compile::compile(&checked, seed),
                        "hills" => rml::compile::compile_with(&checked, seed, &hills),
                        "flat" => rml::compile::compile_with(&checked, seed, &flat),
                        other => {
                            eprintln!(
                                "render: `--ground {other}`: the grounds are `terrain` (the default), `flat` and `hills`"
                            );
                            return ExitCode::FAILURE;
                        }
                    };
                    match compiled {
                        Ok(c) => {
                            let sites: Vec<_> = c
                                .report
                                .sites
                                .iter()
                                .map(|s| {
                                    (
                                        s.name.clone(),
                                        rml::world::BlockBox::new(s.min, s.max),
                                        s.floor_y,
                                    )
                                })
                                .collect();
                            c.views().and_then(|mut v| {
                                v.extend(rml::render::site_views(&c.world, &sites, 24)?);
                                for (k, &(x, z, r)) in looks.iter().enumerate() {
                                    v.extend(rml::render::look_views(&c.world, k, x, z, r, cut)?);
                                }
                                Ok(v)
                            })
                        }
                        Err(diags) => {
                            for d in &diags {
                                eprint!("{}", d.render(&checked.program.sources));
                            }
                            write_attachments(&diags, &out);
                            eprintln!("render: the map doesn't build");
                            return ExitCode::FAILURE;
                        }
                    }
                }
                (false, None) => {
                    eprintln!("render: give a map file or --demo");
                    return ExitCode::FAILURE;
                }
            };
            let result = views.map_err(|e| e.to_string()).and_then(|v| {
                rml::render::write(&out, &v)
                    .map(|()| v)
                    .map_err(|e| format!("{}: {e}", out.display()))
            });
            match result {
                Ok(v) => {
                    print!("{}", v.summary(&out));
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("render: {e}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}
