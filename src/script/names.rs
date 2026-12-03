//! Names of everything the script compiler generates: functions, score holders, objectives
//! and entity tags. All are derived from tree paths, so a human can find the source element of
//! any generated name, and the same sources always give the same names (docs/SCRIPT.md,
//! "Naming").
//!
//! - Objectives: `<ns>.state` (component state, per-element flags, `#loaded`, `#started`,
//!   `#checkpoint`) and `<ns>.var` (function locals and params, return values, temporaries).
//! - State: holder `#<instance path>.<state>` in `<ns>.state`, e.g. `#tiny_hollow.lamp_lit`
//!   (the path as `explain` prints it; holders may contain any character but a space).
//! - Functions: `<ns>:<instance path>/<fn>`, with each path segment made a valid resource
//!   path: lowercase, `#n` (n-th sibling) and `=` (loop level) become `-`, and anything else
//!   outside `[a-z0-9_-]` becomes `_` (so `.` is free for the suffixes below). `on event`
//!   members are `<instance>/on.<event>`. Pieces of one function (continuations, branches,
//!   loops) are `<function>.<kind><n>`, its epilogue `<function>.end`. Per-element dispatch is
//!   `<element path>.click`.
//! - Function variables: `#<function path>.<name>` in `<ns>.var`; temporaries `#t<n>`.

use crate::datapack::ResourceId;
use crate::expand::Path;

/// A score: holder and objective.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Holder {
    pub name: String,
    pub obj: String,
}

/// One path segment as a resource-path segment (see the module docs).
pub fn segment(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            match c {
                'a'..='z' | '0'..='9' | '_' | '-' => c,
                '#' | '=' => '-',
                _ => '_',
            }
        })
        .collect();
    if out.is_empty() { "_".into() } else { out }
}

/// A tree path as a resource path: `tiny_hollow/map/garden/area/lamp_post`.
pub fn fn_path(p: &Path) -> String {
    let v: Vec<String> = p.segments().map(segment).collect();
    if v.is_empty() {
        "_".into()
    } else {
        v.join("/")
    }
}

/// A resource path as a scoreboard tag (tags allow `[0-9A-Za-z_.+-]`).
fn tag_safe(path: &str) -> String {
    path.replace('/', ".")
}

/// The tag on every entity of the element at `path` (initial, summoned or spawned):
/// `<ns>.e.<path with dots>`.
pub fn entity_tag(ns: &str, path: &Path) -> String {
    format!("{ns}.e.{}", tag_safe(&fn_path(path)))
}

/// The naming scheme of one map's datapack.
#[derive(Clone, Debug)]
pub struct Names {
    pub ns: String,
    pub state_obj: String,
    pub var_obj: String,
}

impl Names {
    pub fn new(ns: &str) -> Names {
        Names {
            ns: ns.to_string(),
            state_obj: crate::realize::loaded_objective(ns),
            var_obj: format!("{ns}.var"),
        }
    }

    /// `<ns>:<path>`. The path is built from [`segment`]s and fixed suffixes, so it is valid;
    /// an invalid one would be a compiler bug, reported by the datapack writer.
    pub fn id(&self, path: &str) -> ResourceId {
        ResourceId::new(&self.ns, path).unwrap_or(ResourceId {
            namespace: self.ns.clone(),
            path: path.to_string(),
        })
    }

    /// A component instance's state.
    pub fn state(&self, inst: &Path, name: &str) -> Holder {
        Holder {
            name: format!("#{inst}.{name}"),
            obj: self.state_obj.clone(),
        }
    }

    /// A per-element flag in `<ns>.state` (a pickup's `taken`).
    pub fn progress(&self, node: &Path, flag: &str) -> Holder {
        Holder {
            name: format!("#{node}.{flag}"),
            obj: self.state_obj.clone(),
        }
    }

    /// A map-wide flag in the state objective (`#started`, `#checkpoint`).
    pub fn global(&self, name: &str) -> Holder {
        Holder {
            name: format!("#{name}"),
            obj: self.state_obj.clone(),
        }
    }

    /// A variable of the generated function at `fn_path` (a local, param, return value...).
    pub fn var(&self, fn_path: &str, name: &str) -> Holder {
        Holder {
            name: format!("#{fn_path}.{name}"),
            obj: self.var_obj.clone(),
        }
    }

    /// A temporary: `#t<n>`, or `#<fn path>.#t<n>` when `scope` names a function (temporaries
    /// that must survive a call made in the middle of an expression). The second `#` keeps it
    /// apart from a local called `t0`.
    pub fn temp(&self, scope: Option<&str>, n: usize) -> Holder {
        Holder {
            name: match scope {
                Some(f) => format!("#{f}.#t{n}"),
                None => format!("#t{n}"),
            },
            obj: self.var_obj.clone(),
        }
    }

    /// The tag on the interaction entity over an element with `use`/`talk` handlers.
    pub fn click_tag(&self, elem_fn_path: &str) -> String {
        format!("{}.use.{}", self.ns, tag_safe(elem_fn_path))
    }

    /// The tag on every entity a reactive `{% if %}` holds (in any case, nested ones too):
    /// `<ns>.case.<switch path with dots>`.
    pub fn switch_tag(&self, switch_fn_path: &str) -> String {
        format!("{}.case.{}", self.ns, tag_safe(switch_fn_path))
    }

    /// The tag on the markers of a reactive unit whose blocks change (one per chunk it
    /// changes; each also carries `<this tag>.c<x>_<z>`): `<ns>.swap.<unit path with dots>`.
    pub fn swap_tag(&self, unit_fn_path: &str) -> String {
        format!("{}.swap.{}", self.ns, tag_safe(unit_fn_path))
    }

    /// Where a call of a waiting function receives its argument for param `name` (the
    /// param's own score is the running call's, which another call may be using).
    pub fn arg(&self, fn_path: &str, name: &str) -> Holder {
        Holder {
            name: format!("#{fn_path}.{name}.arg"),
            obj: self.var_obj.clone(),
        }
    }

    /// A variable of the frame runtime: `#sys.<name>` in `<ns>.var` (function paths always
    /// have a `/`, so these can't collide with them).
    pub fn sys(&self, name: &str) -> Holder {
        Holder {
            name: format!("#sys.{name}"),
            obj: self.var_obj.clone(),
        }
    }

    /// An objective holding one field of every frame (`fid`, `pc`, `wake`...), or a player's
    /// id (`pid`): `<ns>.<field>`.
    pub fn frame_obj(&self, field: &str) -> String {
        format!("{}.{field}", self.ns)
    }

    /// The objective holding a frame's `i`-th saved variable (1-based): `<ns>.r<i>`.
    pub fn reg_obj(&self, i: usize) -> String {
        format!("{}.r{i}", self.ns)
    }

    /// A tag of the frame runtime: `<ns>.frame` (every frame), `<ns>.new` (due at once),
    /// `<ns>.q` (waiting in a `queued` function's line).
    pub fn frame_tag(&self, what: &str) -> String {
        format!("{}.{what}", self.ns)
    }

    /// The tag on every frame of a call of a function with a policy, per component instance:
    /// `<ns>.u.<function path with dots>`.
    pub fn scope_tag(&self, fn_path: &str) -> String {
        format!("{}.u.{}", self.ns, tag_safe(fn_path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(s: &str) -> Path {
        Path(s.split('/').map(String::from).collect())
    }

    #[test]
    fn segments_become_resource_paths() {
        assert_eq!(segment("lamp_post"), "lamp_post");
        assert_eq!(segment("lamp_post#2"), "lamp_post-2");
        assert_eq!(segment("i=3"), "i-3");
        assert_eq!(segment("Big.Hall"), "big_hall");
        assert_eq!(
            fn_path(&path("tiny_hollow/map/garden/area/i=0/hay_block#2")),
            "tiny_hollow/map/garden/area/i-0/hay_block-2"
        );
    }

    #[test]
    fn holders_and_tags_read_like_the_tree() {
        let n = Names::new("tiny_hollow");
        let h = n.state(&path("tiny_hollow"), "lamp_lit");
        assert_eq!(h.name, "#tiny_hollow.lamp_lit");
        assert_eq!(h.obj, "tiny_hollow.state");
        assert_eq!(n.var("tiny_hollow/light", "x").name, "#tiny_hollow/light.x");
        assert_eq!(n.var("tiny_hollow/light", "x").obj, "tiny_hollow.var");
        assert_eq!(n.temp(None, 2).name, "#t2");
        assert_eq!(
            n.click_tag("tiny_hollow/map/lamp_post"),
            "tiny_hollow.use.tiny_hollow.map.lamp_post"
        );
    }
}
