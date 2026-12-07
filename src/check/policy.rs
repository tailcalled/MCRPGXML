//! Concurrency policies (`exclusive`, `queued`, `restarting`, `concurrent` before `fn`, `on` or
//! `when`; LANGUAGE.md §10): what a call does while another one of the same function runs. Calls
//! overlap when the code waits, or when it can come back to itself while it runs (recursion, or
//! through a `when` or an `emit`; docs/proposals/script-ir.md, "Decisions"), so:
//!
//! - code that can wait, by itself or through what it calls, must have a policy (an error names
//!   the statement that waits and explains the four words);
//! - so must code that comes back to itself (the error gives the chain, from
//!   [`super::reentry`]); one with a result can only be `concurrent` there;
//! - on code that does neither it changes nothing: a warning;
//! - `on start` runs once per world, so it needs none, and one on it is a warning too;
//! - an `exclusive` or `queued` function can't wait for a call of itself (an error).
//!
//! "Can wait" is [`Checker::block_wait`], the script compiler's rule. Per component, not per
//! instance: a function waits the same way wherever its component is placed. A function that
//! only one `exclusive` function calls needs a word of its own like any other (`concurrent`:
//! its caller decides): whether one is needed never depends on who else calls it.

use std::collections::{BTreeMap, BTreeSet};

use super::reentry::{Reentry, Step, UnitRef};
use super::types::CompId;
use super::{Checker, flow};
use crate::syntax::ast::{self, Member, Policy};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// A function, handler or `when` block of a component.
struct Code<'a> {
    unit: UnitRef,
    policy: Option<(Policy, Span)>,
    body: &'a ast::Block,
    /// `fn rec`, `on opened`, `when`.
    what: String,
    /// Where its name is.
    at: Span,
    /// A function with a result.
    result: bool,
}

impl<'a> Checker<'a> {
    pub(super) fn check_policies(&mut self) {
        let re = self.reentry();
        for c in self.user_comps() {
            let Some((file, members)) = self.comp_members(c) else {
                continue;
            };
            let when = |unit, w: &'a ast::WhenDecl| Code {
                unit,
                policy: w.policy,
                body: &w.body,
                what: "when".to_string(),
                at: w.kw,
                result: false,
            };
            let mut all: Vec<Code<'a>> = Vec::new();
            for (i, m) in members.iter().enumerate() {
                match m {
                    Member::Fn(f) => all.push(Code {
                        unit: UnitRef::Fn(f.name.name.clone()),
                        policy: f.policy,
                        body: &f.body,
                        what: format!("fn {}", f.name.name),
                        at: f.name.span,
                        result: f.ret.is_some(),
                    }),
                    Member::On(o) => all.push(Code {
                        unit: UnitRef::Member(i, 0),
                        policy: o.policy,
                        body: &o.body,
                        what: format!("on {}", o.event.name),
                        at: o.event.span,
                        result: false,
                    }),
                    Member::When(w) => all.push(when(UnitRef::Member(i, 0), w)),
                    Member::For(fw) => all.extend(
                        fw.whens
                            .iter()
                            .enumerate()
                            .map(|(k, w)| when(UnitRef::Member(i, k), w)),
                    ),
                    Member::State(_) | Member::Bubble(_) | Member::Let(_) => {}
                }
            }
            self.check_self_calls(c, members);
            for code in all {
                let wait = self.block_wait(Some(c), file, &code.body.stmts);
                let once = code.what == "on start";
                let back = if once {
                    None
                } else {
                    re.chain(&(c, code.unit.clone()))
                };
                let what = code.what.as_str();
                match (code.policy, &wait, &back) {
                    (Some((p, span)), _, _) if once || (wait.is_none() && back.is_none()) => {
                        let why = if once {
                            "`on start` runs once per world".to_string()
                        } else {
                            format!("`{what}` never waits and never comes back to itself")
                        };
                        self.error(
                            Diagnostic::warning(
                                span,
                                format!("`{}` changes nothing here: {why}", p.word()),
                            )
                            .note("a policy says what a call does while another one runs, which only happens to code that waits (`wait`, `wait until`, a dialogue line, `choose`, or a call of a function that waits) or comes back to itself while it runs (recursion, or through a `when` or an `emit`); remove it"),
                        );
                    }
                    (Some((p, span)), None, Some(steps))
                        if code.result && p != Policy::Concurrent =>
                    {
                        let d = Diagnostic::error(
                            span,
                            format!(
                                "`{what}` comes back to itself while it runs and has a result, so it can only be `concurrent`"
                            ),
                        );
                        let d = with_chain(&re, d, steps).note(format!(
                            "`{}` would ignore, delay or stop the inner call, which then has no result to give back; `concurrent` runs it with its own variables",
                            p.word()
                        ));
                        self.error(d);
                    }
                    (None, Some(chain), _) if !once => self.needs_policy(what, code.at, chain),
                    (None, None, Some(steps)) => {
                        self.reenters_without_policy(&re, what, code.at, steps, code.result)
                    }
                    _ => {}
                }
            }
        }
    }

    /// The error for code that comes back to itself without a policy (and never waits).
    fn reenters_without_policy(
        &mut self,
        re: &Reentry<'_>,
        what: &str,
        at: Span,
        steps: &[Step],
        result: bool,
    ) {
        let d = Diagnostic::error(
            at,
            format!(
                "`{what}` can come back to itself while it runs, so its calls can overlap: say what happens then"
            ),
        );
        let mut d = with_chain(re, d, steps);
        if result {
            d = d
                .note(format!(
                    "`concurrent {what}`: {}",
                    Policy::Concurrent.explain()
                ))
                .note("it has a result, so it can only be `concurrent`: an `exclusive`, `queued` or `restarting` call made while one runs would have no result to give back");
        } else {
            for p in Policy::ALL {
                d = d.note(format!("`{} {what}`: {}", p.word(), p.explain()));
            }
        }
        self.error(d);
    }

    /// An `exclusive` or `queued` function that waits for a call of itself (by name, in its own
    /// component, perhaps through others): the inner call comes while the outer one runs, so it
    /// would always be ignored, or wait for ever.
    fn check_self_calls(&mut self, c: CompId, members: &'a [Member]) {
        let fns: BTreeMap<&str, &ast::FnDecl> = members
            .iter()
            .filter_map(|m| match m {
                Member::Fn(f) => Some((f.name.name.as_str(), f)),
                _ => None,
            })
            .collect();
        for f in fns.values() {
            let Some((p @ (Policy::Exclusive | Policy::Queued), _)) = f.policy else {
                continue;
            };
            let name = f.name.name.as_str();
            // Every call statement reached from `f`, and the function it stands in.
            let mut seen = BTreeSet::new();
            let mut todo = vec![name];
            let mut found = None;
            while let Some(n) = todo.pop() {
                let Some(g) = fns.get(n) else { continue };
                if !seen.insert(n) || found.is_some() {
                    continue;
                }
                flow::call_stmts(&g.body.stmts, &mut |callee, span| {
                    if callee == name {
                        found = found.or(Some(span));
                    }
                    todo.extend(fns.get_key_value(callee).map(|(n, _)| *n));
                });
            }
            let Some(span) = found else { continue };
            if self
                .block_wait(Some(c), self.env.comp(c).file, &f.body.stmts)
                .is_none()
            {
                continue;
            }
            let what = match p {
                Policy::Exclusive => "is always ignored",
                _ => "waits for ever",
            };
            self.error(
                Diagnostic::error(
                    span,
                    format!(
                        "this call of `{name}` {what}: it comes while `{name}` runs, which is `{}`",
                        p.word()
                    ),
                )
                .note(format!("a function that calls itself is `concurrent` (the function that starts it says what a second start does), or `restarting` when nothing comes after the call; `fork {name}();` doesn't help, it comes while `{name}` runs too")),
            );
        }
    }

    /// The error for code that can wait without a policy; `chain` is [`Checker::block_wait`]'s.
    fn needs_policy(&mut self, what: &str, at: Span, chain: &[Span]) {
        let mut d = Diagnostic::error(
            at,
            format!(
                "`{what}` can wait, so it may be started again while it runs: say what happens then"
            ),
        );
        for (i, s) in chain.iter().enumerate() {
            let text = match (i, i + 1 == chain.len()) {
                (0, true) => "it waits here",
                (0, false) => "it waits for this call",
                (_, true) => "which waits here",
                (_, false) => "which waits for this call",
            };
            d = d.label(*s, text);
        }
        for p in Policy::ALL {
            d = d.note(format!("`{} {what}`: {}", p.word(), p.explain()));
        }
        self.error(d);
    }
}

/// `d` with the chain by which code comes back to itself: a note in words, a label per step.
fn with_chain(re: &Reentry<'_>, d: Diagnostic, steps: &[Step]) -> Diagnostic {
    let mut d = d.note(format!("its calls can overlap: {}", re.describe(steps)));
    for (s, text) in re.labels(steps) {
        d = d.label(s, text);
    }
    d
}
