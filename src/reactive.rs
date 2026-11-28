//! The seam for the reactive stage (LANGUAGE.md §9), which isn't built yet.
//!
//! Expansion keeps every value that reads runtime state as a residual, and every `{% if %}`
//! with a runtime condition as a `Switch` with all its branches. The reactive stage will build
//! the world once per combination of the state those read and diff the variants. Until then,
//! the build, layout and realize stages see **one** variant: the initial state, which this
//! module supplies.
//!
//! - [`Initial::lookup`] gives the initial value of one runtime read: a component's `state`
//!   (its initial value, per instance), a quest's `started`/`active` (its `active` attribute),
//!   a quest's or step's `done` (false). Everything else (entity health, `party.has(...)`)
//!   has no initial value; a condition reading it counts as false.
//! - [`Initial::children`] is an instance's children as the initial world has them: a
//!   `Switch` is replaced by the children of the case that holds initially.
//!
//! The reactive stage replaces `Initial` with one lookup per state combination; nothing else
//! in the later stages should need to change.

use std::collections::BTreeMap;

use crate::expand::value::{Read, Target, Value};
use crate::expand::{Instance, Kind};

/// The initial state of a whole expanded tree.
#[derive(Clone, Debug, Default)]
pub struct Initial {
    /// `(owner path, state name)` -> initial value.
    states: BTreeMap<(String, String), Value>,
    /// Quest `id` -> whether it starts active.
    quests: BTreeMap<String, bool>,
}

impl Initial {
    pub fn new(root: &Instance) -> Initial {
        let mut init = Initial::default();
        for n in root.walk() {
            for s in &n.states {
                init.states
                    .insert((n.path.to_string(), s.name.clone()), s.init.clone());
            }
            if n.kind == Kind::Native("quest".into())
                && let Some(id) = &n.id
            {
                let active = matches!(n.attr("active").map(|a| &a.value), Some(Value::Bool(true)));
                init.quests.insert(id.clone(), active);
            }
        }
        init
    }

    /// The initial value of one runtime read, if it has one.
    pub fn lookup(&self, r: &Read) -> Option<Value> {
        match r {
            Read::State { owner, name } => {
                let v = self.states.get(&(owner.clone(), name.clone()))?;
                // A state initialised from other state: one level of indirection is enough
                // for the examples; deeper chains stay unknown.
                match v {
                    Value::Runtime(res) => res.eval(&|r2| match r2 {
                        Read::State { owner, name } => self
                            .states
                            .get(&(owner.clone(), name.clone()))
                            .filter(|v| !v.is_runtime())
                            .cloned(),
                        _ => None,
                    }),
                    v => Some(v.clone()),
                }
            }
            Read::Field { of, field } => match (of, field.as_str()) {
                (Target::Id(q), "started" | "active") => {
                    self.quests.get(q).map(|a| Value::Bool(*a))
                }
                (Target::Id(q), "done") if self.quests.contains_key(q) => Some(Value::Bool(false)),
                (Target::Step { .. }, "done" | "active") => Some(Value::Bool(false)),
                _ => None,
            },
            Read::Builtin(_) | Read::Call(_) => None,
        }
    }

    /// A value with its runtime reads replaced by their initial values (unchanged when it
    /// reads something without one).
    pub fn value(&self, v: &Value) -> Value {
        crate::expand::interp::resolve_initial(v, &|r| self.lookup(r))
    }

    /// Whether a condition holds initially (unknown counts as false).
    pub fn holds(&self, cond: &Value) -> bool {
        matches!(self.value(cond), Value::Bool(true))
    }

    /// The children of `inst` in the initial world: each `Switch` becomes the children of its
    /// first case that holds (or nothing), recursively, so callers never see a `Switch`.
    pub fn children<'t>(&self, inst: &'t Instance) -> Vec<&'t Instance> {
        let mut out = Vec::new();
        for c in &inst.children {
            self.push_child(c, &mut out);
        }
        out
    }

    /// The case of a `Switch` that holds initially: the first whose condition holds, or the
    /// `else` (none when no case holds and there is no `else`).
    pub fn case<'t>(&self, switch: &'t Instance) -> Option<&'t Instance> {
        switch.children.iter().find(|case| match &case.kind {
            Kind::Case { cond: None } => true,
            Kind::Case { cond: Some(v) } => self.holds(v),
            _ => false,
        })
    }

    fn push_child<'t>(&self, c: &'t Instance, out: &mut Vec<&'t Instance>) {
        if c.kind != Kind::Switch {
            out.push(c);
            return;
        }
        if let Some(case) = self.case(c) {
            for g in &case.children {
                self.push_child(g, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expand::value::Residual;
    use std::rc::Rc;

    #[test]
    fn state_reads_use_the_initial_value() {
        let mut init = Initial::default();
        init.states
            .insert(("m".into(), "lit".into()), Value::Bool(false));
        let read = Read::State {
            owner: "m".into(),
            name: "lit".into(),
        };
        assert_eq!(init.lookup(&read), Some(Value::Bool(false)));
        let not_lit = Value::Runtime(Rc::new(Residual::Unary(
            crate::syntax::ast::UnOp::Not,
            Box::new(Residual::State {
                owner: "m".into(),
                name: "lit".into(),
            }),
        )));
        assert!(init.holds(&not_lit));
        // Unknown reads count as false.
        let unknown = Value::Runtime(Rc::new(Residual::Builtin("party".into())));
        assert!(!init.holds(&unknown));
    }

    #[test]
    fn quests_start_as_their_active_attribute() {
        let mut init = Initial::default();
        init.quests.insert("q".into(), true);
        let f = |field: &str| Read::Field {
            of: Target::Id("q".into()),
            field: field.into(),
        };
        assert_eq!(init.lookup(&f("started")), Some(Value::Bool(true)));
        assert_eq!(init.lookup(&f("done")), Some(Value::Bool(false)));
        assert_eq!(init.lookup(&f("health")), None);
    }
}
