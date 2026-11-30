//! Built-in params the prelude declares but the compiler doesn't implement yet
//! (docs/CHECKER.md, "Unread params"). Writing one is a warning at each use, naming the
//! BACKLOG item; the param audit (`param_audit_tests`) allows exactly these to go unread.

use super::Checker;
use super::env::{Comp, Origin, TagTargetRef};
use super::types::CompId;
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use std::collections::BTreeSet;

/// A declared param no compiler code reads yet.
pub struct NotYet {
    /// The native element, or the vanilla signature (`block`, `item`, `entity`).
    pub element: &'static str,
    pub param: &'static str,
    /// The BACKLOG item that would implement it.
    pub backlog: &'static str,
    /// Why it isn't done.
    pub why: &'static str,
}

pub const NOT_YET: &[NotYet] = &[
    NotYet {
        element: "block",
        param: "locked",
        backlog: "Locked and looted containers",
        why: "a locked container needs its lock written (minecraft-tech.md §15.6) together with `Prop.lock()`/`unlock()` at runtime, or a locked chest could never open",
    },
    NotYet {
        element: "block",
        param: "loot",
        backlog: "Locked and looted containers",
        why: "`loot=\"marsh_trinkets\"` names loot the map would define; the language has no loot tables yet",
    },
];

/// The name [`NotYet::element`] uses for a built-in element: a native's name, a vanilla
/// signature's registry; `None` for user components and tests.
pub fn element_key(comp: &Comp) -> Option<&str> {
    match comp.origin {
        Origin::Native => Some(&comp.name),
        Origin::Vanilla(r) => Some(r.prefix()),
        Origin::User | Origin::Test => None,
    }
}

/// The unimplemented param `param` of `comp`, if it is one.
pub fn lookup(comp: &Comp, param: &str) -> Option<&'static NotYet> {
    let el = element_key(comp)?;
    NOT_YET.iter().find(|n| n.element == el && n.param == param)
}

/// The warning at a use of an unimplemented param.
pub fn warning(n: &NotYet, span: Span) -> Diagnostic {
    Diagnostic::warning(
        span,
        format!("`{}` isn't implemented yet; it has no effect", n.param),
    )
    .note(format!("docs/BACKLOG.md, \"{}\": {}", n.backlog, n.why))
}

impl Checker<'_> {
    /// The unimplemented param `name` reaches when a use of `c` forwards it (through `..rest`,
    /// following chains of forwarding components).
    pub(super) fn forwards_not_yet(&self, c: CompId, name: &str) -> Option<&'static NotYet> {
        let mut seen = BTreeSet::new();
        let mut todo = vec![c];
        while let Some(c) = todo.pop() {
            if !seen.insert(c) {
                continue;
            }
            let Some(rest) = &self.env.comp(c).rest else {
                continue;
            };
            for s in &rest.spreads {
                let TagTargetRef::Sig(sig) = s.target else {
                    continue;
                };
                let t = self.env.comp(sig);
                if let Some(n) = lookup(t, name) {
                    return Some(n);
                }
                if t.origin == Origin::User && t.param(name).is_none() {
                    todo.push(sig);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::check::check_str;

    fn warnings(src: &str) -> Vec<String> {
        let c = check_str(src);
        assert_eq!(c.errors(), 0, "{}", c.program.render_diagnostics());
        c.program
            .diagnostics
            .iter()
            .filter(|d| !d.is_error())
            .map(|d| d.message.clone())
            .collect()
    }

    /// Each use of an unimplemented param warns where it is written, also when forwarded.
    #[test]
    fn an_unimplemented_param_warns_at_each_use() {
        let w = warnings(
            r#"component locker(..rest) -> Prop { <chest {..rest}/> }
component crate_of(..more) -> Prop { <locker {..more}/> }
component c() { <map title="t"><area>
    <chest locked loot="x"/>
    <barrel locked={false}/>
    <locker loot="y"/>
    <crate_of loot="z"/>
    <chest/>
</area></map> }"#,
        );
        let locked = "`locked` isn't implemented yet; it has no effect";
        let loot = "`loot` isn't implemented yet; it has no effect";
        assert_eq!(w.iter().filter(|m| *m == locked).count(), 2, "{w:?}");
        assert_eq!(w.iter().filter(|m| *m == loot).count(), 3, "{w:?}");
    }
}
