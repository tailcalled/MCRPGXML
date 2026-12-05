//! Questions: `choose { "Option" => ..., "Other" if cond => ... }` (LANGUAGE.md §10; the decision
//! "A question inside a function that locks", docs/proposals/script-ir.md).
//!
//! - It is shown to the player the call runs as. Without one, or with no option whose `if` holds,
//!   nothing is chosen and the call goes on after it.
//! - **In a function that locks** (`exclusive` or `queued`, or a function such a one waits for)
//!   it is what the lock is waiting for. Calling the locking function again shows it to that
//!   player too, the same player at most once in [`AGAIN`] ticks.
//! - Everyone it was shown to may answer (an option whose `if` holds for them, now); the first
//!   answer counts. From then on the call runs as whoever answered, and the answer is shown like
//!   a spoken line of theirs, without a pause.
//! - When nobody it was shown to is in the game any more, nothing is chosen.
//! - Outside a lock, a newer question for the same player takes the place of the open one.

use std::collections::{BTreeMap, VecDeque};

use super::{Halt, Machine};
use crate::syntax::ast::{Block, ChooseOption, Policy};

/// The same player is shown an open question again after this many ticks at the earliest.
pub const AGAIN: u64 = 20;

/// An open question of a call.
pub(super) struct Question<'a> {
    options: &'a [ChooseOption],
    /// Who was shown it, and when last.
    shown: BTreeMap<usize, u64>,
    /// Answers given since the call last looked: who, and the option's text.
    answers: VecDeque<(usize, String)>,
}

impl<'a> Machine<'a> {
    /// A player picks an option of the question they were shown last that has it. Whether there
    /// was one.
    pub fn answer(&mut self, player: usize, label: &str) -> bool {
        let q = self
            .calls
            .values_mut()
            .filter_map(|c| c.question.as_mut())
            .filter(|q| q.shown.contains_key(&player))
            .filter(|q| q.options.iter().any(|o| text(o) == label))
            .max_by_key(|q| q.shown[&player]);
        match q {
            Some(q) => {
                q.answers.push_back((player, label.to_string()));
                true
            }
            None => false,
        }
    }

    /// Whether option `o` holds for `player`.
    fn offered(&mut self, id: u32, o: &'a ChooseOption, player: usize) -> Result<bool, Halt> {
        let Some(cond) = &o.cond else {
            return Ok(true);
        };
        let own = self.calls.get_mut(&id).unwrap().player.replace(player);
        let r = self.holds(id, cond);
        self.calls.get_mut(&id).unwrap().player = own;
        r
    }

    /// Shows call `id`'s question to `player`; whether it has an option for them.
    fn show(&mut self, id: u32, options: &'a [ChooseOption], player: usize) -> Result<bool, Halt> {
        let mut lines = Vec::new();
        for o in options {
            if o.styled.is_some() || o.text.as_plain().is_none() {
                return self.unsupported(o.span, "this option's text");
            }
            if self.offered(id, o, player)? {
                lines.push(format!("  [{}]", text(o)));
            }
        }
        if lines.is_empty() {
            return Ok(false);
        }
        self.chat_to(player, "Choose:");
        for l in lines {
            self.chat_to(player, &l);
        }
        // Elsewhere, an open question outside a lock is given up for this one.
        let others: Vec<u32> = self.calls.keys().copied().filter(|c| *c != id).collect();
        for c in others {
            if !self.locked(c)
                && let Some(q) = self.calls.get_mut(&c).and_then(|c| c.question.as_mut())
            {
                q.shown.remove(&player);
            }
        }
        Ok(true)
    }

    /// `choose`: whether the call waits for an answer.
    pub(super) fn ask(&mut self, id: u32, options: &'a [ChooseOption]) -> Result<bool, Halt> {
        let Some(p) = self.player(id) else {
            return Ok(false);
        };
        if !self.show(id, options, p)? {
            return Ok(false);
        }
        self.calls.get_mut(&id).unwrap().question = Some(Question {
            options,
            shown: BTreeMap::from([(p, self.now)]),
            answers: VecDeque::new(),
        });
        Ok(true)
    }

    /// Whether call `id`, or one waiting for it, belongs to a function that locks.
    fn locked(&self, id: u32) -> bool {
        let mut at = Some(id);
        while let Some(c) = at.and_then(|id| self.calls.get(&id)) {
            if matches!(c.policy, Some(Policy::Exclusive | Policy::Queued)) {
                return true;
            }
            at = c.waiter;
        }
        false
    }

    /// `player` called a function that locks while call `id` of it runs: the questions that call
    /// waits for, itself or in a call it waits for, are shown to them.
    pub(super) fn ask_again(&mut self, id: u32, player: usize) -> Result<(), Halt> {
        if let Some(q) = &self.calls[&id].question {
            let options = q.options;
            let again = q.shown.get(&player).is_none_or(|t| self.now >= t + AGAIN);
            if again && self.show(id, options, player)? {
                let now = self.now;
                let q = self.calls.get_mut(&id).and_then(|c| c.question.as_mut());
                q.unwrap().shown.insert(player, now);
            }
        }
        let inner: Vec<u32> = self
            .calls
            .iter()
            .filter(|(_, c)| c.waiter == Some(id))
            .map(|(i, _)| *i)
            .collect();
        for i in inner {
            self.ask_again(i, player)?;
        }
        Ok(())
    }

    /// Whether call `id`'s question is settled, and the body of the option that was chosen.
    pub(super) fn answered(&mut self, id: u32) -> Result<Option<Option<&'a Block>>, Halt> {
        loop {
            let q = self.calls.get_mut(&id).and_then(|c| c.question.as_mut());
            let q = q.unwrap();
            let (options, Some((p, label))) = (q.options, q.answers.pop_front()) else {
                break;
            };
            let allowed = q.shown.contains_key(&p) && self.players[p].online;
            let Some(o) = options
                .iter()
                .find(|o| text(o) == label)
                .filter(|_| allowed)
            else {
                continue;
            };
            if self.offered(id, o, p)? {
                let c = self.calls.get_mut(&id).unwrap();
                c.player = Some(p);
                c.question = None;
                let line = format!("{}: {label}", self.players[p].name);
                self.chat_all(&line);
                return Ok(Some(Some(&o.body)));
            }
        }
        let q = self.calls[&id].question.as_ref().unwrap();
        if q.shown.keys().any(|p| self.players[*p].online) {
            return Ok(None);
        }
        self.calls.get_mut(&id).unwrap().question = None;
        Ok(Some(None))
    }
}

fn text(o: &ChooseOption) -> String {
    o.text.as_plain().unwrap_or_default()
}
