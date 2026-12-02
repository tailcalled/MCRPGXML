//! Params a component declares but never reads (docs/CHECKER.md, "Unread params").
//!
//! A user (or std) component's param is *read* when an expression anywhere in the component
//! names it: its markup (an attribute value, `{children}`, a slot's `{head}`, an `{% if %}`
//! or `{% for %}`), a string interpolation, its members (`fn build`, handlers, `let`s, `when`
//! blocks, state initialisers) or the default of another param. Every such name resolves to
//! `NameRef::Param(component, name)` in the checker's tables, so this pass only looks there.
//! From outside, compile-time code reads a param through the element
//! (`NameRef::ElemParam`: `x.height` after `x is lamppost`), which counts too. A param
//! nobody reads is accepted at every use and changes nothing: a warning at its declaration,
//! so an author doesn't believe it does something.
//!
//! `..rest` is not a param here: a rest that is never spread is already an error
//! (`check::rest`), and what it forwards is read by the targets.

use std::collections::BTreeSet;

use super::env::Origin;
use super::{Checker, NameRef};
use crate::syntax::diag::Diagnostic;

impl Checker<'_> {
    pub(super) fn check_unread_params(&mut self) {
        let read: BTreeSet<(u32, &str)> = self
            .tables
            .iter()
            .flat_map(|t| t.names.values())
            .filter_map(|r| match r {
                NameRef::Param(c, p) | NameRef::ElemParam(c, p) => Some((c.0, p.as_str())),
                _ => None,
            })
            .collect();
        let mut diags = Vec::new();
        for (i, comp) in self.env.comps.iter().enumerate() {
            if comp.origin != Origin::User {
                continue;
            }
            for p in &comp.params {
                if read.contains(&(i as u32, p.name.as_str())) {
                    continue;
                }
                let Some(span) = p.span else { continue };
                diags.push(
                    Diagnostic::warning(
                        span,
                        format!("`{}` is declared but `{}` never reads it", p.name, comp.name),
                    )
                    .note(format!(
                        "a value given for `{}` changes nothing; use it in the component (its markup, `build` or a member) or remove it",
                        p.name
                    )),
                );
            }
        }
        self.diags.extend(diags);
    }
}
