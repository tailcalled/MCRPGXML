//! Reactive sources (docs/SCRIPT.md, "Reactive sources"): how a reactive value (a reactive
//! `{% if %}`, a reactive build, a re-applied value, a `when` block) notices that what it reads
//! changed.
//!
//! Every readable thing declares a [`Source`], and a reactive value watches the union of its
//! sources ([`Compiler::observe`]), found in its function ([`super::flow::value`]):
//!
//! - **state** ([`Source::Score`]): every assignment calls the score's watchers
//!   (the store's watchers, [`super::flow::print`]). The runtime announces the scores it sets itself the same way: an
//!   element's only entity dying (`#<element>.dead`, which `.alive` reads) or coming back.
//! - **inventories** ([`Source::Items`]): checked after an `inventory_changed` (`sys/poll`).
//! - **entity fields**: `x.alive` of an element's only entity is the score above; `x.health`
//!   ([`Source::Health`]) is noticed by the entity poll (`sys/ent/watch`, every 5 ticks), which
//!   calls the watchers when the health it reads differs from the last poll's.
//! - **regions** ([`Source::Region`]): which players are in an element's box
//!   (`party.inside(x)`), noticed by the region poll (`sys/regions`): its `enter` and `leave`
//!   call the watchers. Every element a reactive value reads this way gets a box in the poll.
//! - **functions**: a call of a user function is watched through its **dependency set**: the
//!   sources of everything its body reads, through the functions it calls
//!   ([`Compiler::fn_sources`]). It is called as is in the update (not inlined). It must be
//!   pure (the checker's [`crate::check::FnReads`]): no assignments to state, waits, commands
//!   or draws at random.
//!
//! Anything else (a check of the world like `party.any(near: ...)`, what a player holds, a
//! draw at random each time) can't be watched: an error with one wording
//! (`crate::check::unobservable`).

use std::collections::BTreeSet;
use std::rc::Rc;

use super::flow::value::ValFn;
use super::names::Holder;
use super::{Compiler, UnitKey};
use crate::check::fields::Unseen;
use crate::datapack::ResourceId;
use crate::expand::Path;
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// How changes to one thing a reactive value reads are noticed.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Source {
    /// A score: component state (assignments announce it), or one the runtime sets and
    /// announces itself (`#<element>.dead`).
    Score(Holder),
    /// Players' inventories: checked after any of them changed.
    Items,
    /// The health of an element's only entity: the entity poll.
    Health(Path),
    /// Which players are inside an element's box: the region poll.
    Region(Path),
}

/// A function's dependency set, or why it can't be watched.
pub type FnDeps = Result<Rc<BTreeSet<Source>>, Blocked>;

/// Why a reactive value can't be watched: an error at `span`.
#[derive(Clone, PartialEq, Debug)]
pub struct Blocked {
    pub span: Span,
    pub why: Why,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Why {
    /// It depends on a read the field table says can't be observed.
    Unseen(Unseen),
    /// It depends on something whose changes the runtime can't observe (in words: a call the
    /// compiler can't follow, a value it can't lower).
    Unobserved { what: String },
    /// It calls a function that isn't pure: the function and the offending statement.
    Impure {
        func: String,
        finding: crate::check::Finding,
    },
}

impl Blocked {
    pub fn new(span: Span, what: impl Into<String>) -> Blocked {
        Blocked {
            span,
            why: Why::Unobserved { what: what.into() },
        }
    }

    /// A read the field table says can't be observed.
    pub fn unseen(span: Span, u: Unseen) -> Blocked {
        Blocked {
            span,
            why: Why::Unseen(u),
        }
    }

    /// What lowering a value found it can't follow.
    pub fn from_unsup(span: Span, u: &super::Unsup) -> Blocked {
        match u.unseen {
            Some(x) => Blocked::unseen(span, x),
            None => Blocked::new(span, u.what.clone()),
        }
    }

    /// The error (the checker's wording: `crate::check::unobservable_read`,
    /// `crate::check::impure`).
    pub fn diagnostic(&self) -> Diagnostic {
        match &self.why {
            Why::Unseen(u) => crate::check::unobservable_read(self.span, *u, None),
            Why::Unobserved { what } => crate::check::unobservable(self.span, what),
            Why::Impure { func, finding } => crate::check::impure(self.span, func, finding),
        }
    }
}

impl<'a> Compiler<'a> {
    /// Whether the checker found nothing that a call of this function changes (and no draw).
    pub fn is_pure(&self, key: &UnitKey) -> bool {
        let (super::MemberRef::Fn(n), Some(c)) = (&key.member, self.comp_of(&key.inst)) else {
            return false;
        };
        self.ck
            .fn_reads
            .get(&(c, n.clone()))
            .is_some_and(|r| r.impure.is_none())
    }

    /// The unit whose function is `id`.
    /// condition), the entity poll, the region poll.
    pub(super) fn watch_sources(
        &mut self,
        update: &ResourceId,
        sources: &BTreeSet<Source>,
        guard: Option<String>,
    ) {
        for s in sources {
            match s {
                Source::Score(h) => {
                    let ws = self.watchers.entry(h.clone()).or_default();
                    if !ws.contains(update) {
                        ws.push(update.clone());
                    }
                }
                Source::Items => {
                    if !self.polled_switches.iter().any(|(u, _)| u == update) {
                        self.polled_switches.push((update.clone(), guard.clone()));
                    }
                }
                Source::Health(p) => {
                    self.ents.watched.insert(p.clone());
                    self.ents
                        .health_watchers
                        .entry(p.clone())
                        .or_default()
                        .insert(update.clone());
                }
                Source::Region(p) => {
                    if !self.ents.regions.contains(p) {
                        self.ents.regions.push(p.clone());
                    }
                    self.ents
                        .region_watchers
                        .entry(p.clone())
                        .or_default()
                        .insert(update.clone());
                }
            }
        }
    }

    /// A reactive value whose reads can't be lowered: the error (it can't follow them).
    pub(super) fn unwatchable(&mut self, span: Span, u: &super::Unsup) {
        if u.wrong {
            self.diags.push(Diagnostic::error(u.span, u.what.clone()));
            return;
        }
        self.diags.push(Blocked::from_unsup(span, u).diagnostic());
    }

    /// Lowered reactive conditions or numbers: watched by `update` through their sources, or
    /// an error saying what can't be observed. `false` on an error.
    pub(super) fn watch(&mut self, update: &ResourceId, values: &[&ValFn], span: Span) -> bool {
        let mut sources = BTreeSet::new();
        for v in values {
            match self.value_sources(v, span) {
                Ok(s) => sources.extend(s),
                Err(b) => {
                    self.diags.push(b.diagnostic());
                    return false;
                }
            }
        }
        let guard = match values {
            [v] if sources.contains(&Source::Items) => self.poll_guard(v),
            _ => None,
        };
        self.watch_sources(update, &sources, guard);
        true
    }
}
