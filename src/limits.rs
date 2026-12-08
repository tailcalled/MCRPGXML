//! The compiler's limits that a map may raise from the command line (`rmlc build --limit
//! loop=20000`; user, 2026-12-07).
//!
//! Here are the limits whose hitting is an error or a warning: raising one lets a map that
//! failed build, or builds what a warning said was cut off (user, 2026-12-08: changing a
//! build's output is fine where that build was compiled wrong). A warning that cuts something
//! off names its limit and the option ([`note`]). The same sources, seed and limits give the
//! same world. Not
//! here: the layout's search caps and what the game or a file format fixes.
//!
//! The values live in one process-wide table set once by `main` ([`set`]); tests never set
//! it, so they see the defaults.

use std::sync::OnceLock;

/// One limit: its name on the command line, what it counts, and its default.
#[derive(Clone, Copy, Debug)]
pub struct Limit {
    pub name: &'static str,
    pub what: &'static str,
    pub default: usize,
}

/// Iterations of one loop when the map is compiled (`for`, `while` in a `build`, `{% for %}`).
pub const LOOP: Limit = Limit {
    name: "loop",
    what: "iterations of one compile-time loop (`for`, `while`, `{% for %}`)",
    default: 10_000,
};
/// Statements one compile-time run executes.
pub const STATEMENTS: Limit = Limit {
    name: "statements",
    what: "statements one compile-time run (a build, a default) executes",
    default: 1_000_000,
};
/// Nested compile-time calls.
pub const CALL_DEPTH: Limit = Limit {
    name: "call_depth",
    what: "nested compile-time function calls",
    default: 32,
};
/// Blocks one `build` places.
pub const BUILD_BLOCKS: Limit = Limit {
    name: "build_blocks",
    what: "blocks one `build` places",
    default: 200_000,
};
/// Components nested in one another.
pub const NESTING: Limit = Limit {
    name: "nesting",
    what: "components nested in one another",
    default: 64,
};
/// Elements the whole map expands to.
pub const INSTANCES: Limit = Limit {
    name: "instances",
    what: "elements the whole map expands to",
    default: 500_000,
};
/// Elements one `build` asks to place late.
pub const LATE_PLACES: Limit = Limit {
    name: "late_places",
    what: "elements one `build` places with `place(...)`",
    default: 2_000,
};
/// Elements placed late in all.
pub const LATE_ELEMENTS: Limit = Limit {
    name: "late_elements",
    what: "elements placed late in all",
    default: 20_000,
};
/// Rounds of late placement (what was placed late placing more).
pub const LATE_ROUNDS: Limit = Limit {
    name: "late_rounds",
    what: "rounds of late placement (what was placed late placing more)",
    default: 12,
};
/// Variants one block unit is drawn in (nested reactive `{% if %}`s and builds).
pub const UNIT_VARIANTS: Limit = Limit {
    name: "unit_variants",
    what: "variants one reactive block unit is drawn in (nested `{% if %}`s and builds; past it, a warning and the inner ones change only with the outer)",
    default: 64,
};
/// Combinations of runtime states one build is drawn in.
pub const BUILD_VARIANTS: Limit = Limit {
    name: "build_variants",
    what: "combinations of runtime states one `build` is drawn in (past it, a warning and the rest keep their initial value)",
    default: 16,
};
/// Mobs one spawner or `spawn_near` makes at once before it warns.
pub const SPAWN_BATCH: Limit = Limit {
    name: "spawn_batch",
    what: "mobs a `<spawner>` or `spawn_near` makes at once without a warning",
    default: 16,
};
/// Elements one markup value unfolds into.
pub const MARKUP_ELEMENTS: Limit = Limit {
    name: "markup_elements",
    what: "elements one markup value (`children`, a slot) unfolds into (past it, a warning and the rest are left out)",
    default: 100_000,
};
/// `extends` links followed from one style.
pub const EXTENDS: Limit = Limit {
    name: "extends",
    what: "`extends` links followed from one style (past it, a warning and the rest are left out)",
    default: 32,
};
/// Blocks one reactive swap changes.
pub const SWAP_BLOCKS: Limit = Limit {
    name: "swap_blocks",
    what: "blocks one reactive swap changes when the state changes",
    default: 100_000,
};

/// Every overridable limit, in the order `--help` lists them.
pub const ALL: [Limit; 15] = [
    LOOP,
    STATEMENTS,
    CALL_DEPTH,
    BUILD_BLOCKS,
    NESTING,
    INSTANCES,
    LATE_PLACES,
    LATE_ELEMENTS,
    LATE_ROUNDS,
    SWAP_BLOCKS,
    UNIT_VARIANTS,
    BUILD_VARIANTS,
    SPAWN_BATCH,
    MARKUP_ELEMENTS,
    EXTENDS,
];

/// The note a diagnostic of limit `l` carries: how to raise it.
pub fn note(l: Limit) -> String {
    format!(
        "the limit is `{}` ({}); raise it with `rmlc build --limit {}=N`",
        l.name,
        get(l),
        l.name
    )
}

/// The overrides (by name), set once.
static SET: OnceLock<Vec<(&'static str, usize)>> = OnceLock::new();

/// The value of `l`: its override, else its default.
pub fn get(l: Limit) -> usize {
    SET.get()
        .and_then(|v| v.iter().find(|(n, _)| *n == l.name))
        .map_or(l.default, |(_, n)| *n)
}

/// Parses `name=N` (one `--limit`).
pub fn parse(s: &str) -> Result<(&'static str, usize), String> {
    let (name, n) = s
        .split_once('=')
        .ok_or_else(|| format!("`{s}`: write `--limit name=N`, e.g. `--limit loop=20000`"))?;
    let l = ALL.iter().find(|l| l.name == name.trim()).ok_or_else(|| {
        let names: Vec<&str> = ALL.iter().map(|l| l.name).collect();
        format!("no limit `{name}`; the limits are {}", names.join(", "))
    })?;
    let n: usize = n
        .trim()
        .parse()
        .map_err(|_| format!("`{n}` isn't a whole number (for `--limit {name}=N`)"))?;
    if n < l.default {
        return Err(format!(
            "`--limit {name}={n}` is below the default {}: limits can only be raised",
            l.default
        ));
    }
    Ok((l.name, n))
}

/// Sets the overrides; only the first call counts (the command line, once).
pub fn set(overrides: Vec<(&'static str, usize)>) {
    let _ = SET.set(overrides);
}

/// The lines `--help` shows after `--limit`.
pub fn help() -> String {
    let mut s = String::from(
        "Raise a limit whose hitting is an error or a warning (repeatable): --limit name=N. Limits:\n",
    );
    for l in ALL {
        s.push_str(&format!(
            "  {:<14} {} (default {})\n",
            l.name, l.what, l.default
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_raises_and_refuses() {
        assert_eq!(parse("loop=20000"), Ok(("loop", 20_000)));
        assert!(parse("loop").unwrap_err().contains("--limit name=N"));
        assert!(
            parse("loops=3")
                .unwrap_err()
                .contains("the limits are loop,")
        );
        assert!(parse("loop=x").unwrap_err().contains("whole number"));
        assert!(parse("loop=5").unwrap_err().contains("can only be raised"));
        // Tests never set the table: the defaults.
        assert_eq!(get(LOOP), 10_000);
        assert!(help().contains("swap_blocks"));
    }
}
