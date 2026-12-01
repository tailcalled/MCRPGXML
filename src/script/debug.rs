//! `rmlc build --debug`: a debug book for play-testing (docs/SCRIPT.md, "Debug build").
//!
//! Every player is given a written book when the map first places them. Its lines are
//! clickable: each runs `/trigger <ns>.debug set N` (a trigger needs no operator rights and no
//! confirmation), and the tick function runs entry `N` as that player (`1` gives the book
//! again). The entries come from the map, never from a list written for one map:
//! - **Areas**: the map's areas along the route, a teleport to the road nearest each one's
//!   middle;
//! - **Places**: every element with an `#id`, a teleport to where a player can stand at it
//!   (a free floor cell of a room, the road beside a prop; as `teleport_to` picks);
//! - **Events**: every public function without parameters of a component placed with an
//!   `#id` (`fen_shrine.kindle()`, `warden.wake()`, `lens.complete()`), started as the player
//!   who clicked, as an event would start it;
//! - **State**: one line in chat per component instance with runtime state, its values
//!   (scores: a `bool` is 0/1, a `real` in hundredths, an enum its variant's index).
//!
//! Nothing here is compiled without `--debug`, so a normal build's datapack is unchanged.

use crate::datapack::{Function, ResourceId};
use crate::expand::{Kind, Path};
use crate::syntax::ast::Member;
use crate::syntax::rich::{Click, Rich, Style};
use crate::version::commands::{self as cmd, TextPart};
use crate::world::{Book, ItemStack};

use super::{Compiler, MemberRef, UnitKey};

/// One clickable line of the book, for the build report (the smoke test's `{debug:...}`).
#[derive(Clone, PartialEq, Debug)]
pub struct DebugEntry {
    /// The book section: `Areas`, `Places`, `Events`, `State`.
    pub section: &'static str,
    /// What the line says (`fen_shrine`, `fen_shrine.kindle()`).
    pub label: String,
    /// The trigger value the line sets.
    pub number: i32,
    /// The function the line runs (as the player who clicked).
    pub function: ResourceId,
    /// Where a teleport goes (feet position).
    pub at: Option<[f64; 3]>,
}

/// What an entry does.
enum Action {
    Teleport([f64; 3]),
    Call(UnitKey),
    State,
}

/// Entries per book page (a page shows about 14 lines; the section title takes one, and long
/// labels wrap).
const PER_PAGE: usize = 10;

/// The book's functions live under `sys/` (no instance path starts with it).
const DIR: &str = "sys/debug";

/// The trigger value that gives the book again; entries are numbered from the next one.
const BOOK_AGAIN: i32 = 1;

impl Compiler<'_> {
    /// Compiles the debug book and its entries (`areas`: the map's route areas, in order;
    /// `title`: the map's). Called after every function is compiled and before the frame
    /// runtime, so the entries starting waiting functions run their calls ([`super::frames`]).
    pub(super) fn debug_book(&mut self, title: &str, areas: &[Path]) {
        let todo = self.debug_actions(areas);
        let obj = format!("{}.debug", self.names.ns);
        let names = self.names.clone();
        let mut entries = Vec::new();
        for (i, (section, label, action)) in todo.into_iter().enumerate() {
            let n = BOOK_AGAIN + 1 + i as i32;
            let id = names.id(&format!("{DIR}/e{n}"));
            let mut f = Function::new();
            f.comment(&format!("Debug book: {section}, {label}"));
            let mut at = None;
            match action {
                Action::Teleport(p) => {
                    f.cmd(cmd::tp(cmd::SELF, p));
                    f.cmd(say(&format!("[debug] teleported to {label}")));
                    at = Some(p);
                }
                Action::Call(key) => {
                    f.cmd(say(&format!("[debug] {label}")));
                    self.start_unit(&names, &mut f, &key, &[], true);
                }
                Action::State => self.debug_state(&mut f),
            }
            f.cmd(cmd::return_value(1));
            self.emit_fn(id.clone(), f);
            // Run from outside any frame: the calls it starts run before it ends.
            self.top_level.push(id.clone());
            entries.push(DebugEntry {
                section,
                label,
                number: n,
                function: id,
                at,
            });
        }

        // The book, given by `<ns>:sys/debug/book` to the executing player.
        let give_id = names.id(&format!("{DIR}/book"));
        let mut give = Function::new();
        give.comment("Debug book: give it to the executing player.");
        give.cmd(cmd::give(
            cmd::SELF_PLAYER,
            &debug_book_item(title, &obj, &entries),
            1,
        ));
        give.cmd(say(&format!(
            "[debug] a debug build: click the lines of the debug book (/trigger {obj} set {BOOK_AGAIN} gives it again)"
        )));
        give.cmd(cmd::return_value(1));
        self.emit_fn(give_id.clone(), give);

        // The dispatcher: the clicked line's number, the trigger reset, then that entry.
        let var = names.var(DIR, "n");
        let mut run = Function::new();
        run.comment("Debug book: run the line the player clicked (`/trigger <ns>.debug set N`).");
        run.cmd(cmd::store_result(
            &var.name,
            &var.obj,
            &cmd::score_get(cmd::SELF, &obj),
        ));
        run.cmd(cmd::score_set(cmd::SELF, &obj, 0));
        let lines = std::iter::once((BOOK_AGAIN, &give_id))
            .chain(entries.iter().map(|e| (e.number, &e.function)));
        for (n, f) in lines {
            run.cmd(cmd::when(
                &cmd::matches(&var.name, &var.obj, &n.to_string()),
                &cmd::return_run(&cmd::call(&f.to_string())),
            ));
        }
        run.cmd(cmd::return_value(0));
        let run_id = names.id(&format!("{DIR}/run"));
        self.emit_fn(run_id.clone(), run);

        self.load
            .comment("Debug build (rmlc build --debug): the debug book's trigger.");
        self.load
            .cmd(cmd::objective_add_named(&obj, "trigger", "\"debug\""));
        self.tick
            .comment("Debug build: the debug book's lines, and its trigger enabled again.");
        self.tick.cmd(cmd::when(
            &cmd::as_each(&cmd::players_with_score(&obj, "1..")),
            &cmd::call(&run_id.to_string()),
        ));
        self.tick.cmd(cmd::trigger_enable(cmd::ALL_PLAYERS, &obj));
        self.place.comment("Debug build: the debug book.");
        self.place.cmd(cmd::call(&give_id.to_string()));
        self.debug_entries = entries;
    }

    /// The book's lines, in order: areas, places, events, state.
    fn debug_actions(&mut self, areas: &[Path]) -> Vec<(&'static str, String, Action)> {
        let mut todo = Vec::new();
        // Areas, labelled by the component that made them ("road" for a plain stretch).
        let mut seen: Vec<String> = Vec::new();
        for a in areas {
            let mut label = crate::compile::area_label(&a.to_string());
            if label == "map" || label.is_empty() {
                label = "road".into();
            }
            let n = seen.iter().filter(|s| **s == label).count();
            seen.push(label.clone());
            if n > 0 {
                label = format!("{label} {}", n + 1);
            }
            let spot = self.tree.road_spot(a);
            let at = [
                f64::from(spot.x) + 0.5,
                f64::from(spot.y),
                f64::from(spot.z) + 0.5,
            ];
            todo.push(("Areas", label, Action::Teleport(at)));
        }
        // `#id`s, in tree order (the first placement of each).
        let mut ids: Vec<(Path, String)> = Vec::new();
        for n in self.tree.root.walk() {
            if let Some(id) = &n.id
                && !ids.iter().any(|(_, i)| i == id)
            {
                ids.push((n.path.clone(), id.clone()));
            }
        }
        // Only what takes a place in the world (not a quest).
        for (p, id) in &ids {
            if self.tree.own_box(p).is_some() {
                let at = self.stand_spot(p);
                todo.push(("Places", id.clone(), Action::Teleport(at)));
            }
        }
        for (p, id) in &ids {
            for f in self.debug_calls(p) {
                let key = self.canon(UnitKey {
                    inst: p.clone(),
                    member: MemberRef::Fn(f.clone()),
                    elems: Vec::new(),
                });
                todo.push(("Events", format!("{id}.{f}()"), Action::Call(key)));
            }
        }
        todo.push(("State", "show state".into(), Action::State));
        todo
    }

    /// The public functions without parameters of the component instance at `p` (none for
    /// anything else), in member order.
    fn debug_calls(&self, p: &Path) -> Vec<String> {
        let Some(node) = self.tree.node(p) else {
            return Vec::new();
        };
        let Kind::Component { comp, .. } = &node.kind else {
            return Vec::new();
        };
        let Some(members) = self.members(*comp) else {
            return Vec::new();
        };
        members
            .iter()
            .filter_map(|m| match m {
                Member::Fn(f) if f.public && f.params.is_empty() && f.name.name != "build" => {
                    Some(f.name.name.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// One chat line per component instance with runtime state: who it is and each value.
    fn debug_state(&self, f: &mut Function) {
        let mut any = false;
        // Names shown so far, to number the same name shown again (`valve_chamber 2`).
        let mut shown: Vec<String> = Vec::new();
        for n in self.tree.root.walk() {
            let Kind::Component { comp, name, .. } = &n.kind else {
                continue;
            };
            let mut parts = Vec::new();
            for s in &n.states {
                let Some(info) = self.ck.env.comp(*comp).states.get(&s.name) else {
                    continue;
                };
                if Self::num_of(&info.ty).is_none() {
                    continue;
                }
                let h = self
                    .names
                    .state(s.static_at.as_ref().unwrap_or(&n.path), &s.name);
                parts.push(TextPart::plain(&format!(" {}=", s.name)));
                parts.push(TextPart::Score {
                    holder: h.name,
                    objective: h.obj,
                });
            }
            if parts.is_empty() {
                continue;
            }
            let who = match (&n.id, &n.ref_name) {
                (Some(id), _) => format!("#{id}"),
                (None, Some(r)) => format!("{r} ({name})"),
                (None, None) => name.clone(),
            };
            let again = shown.iter().filter(|s| **s == who).count();
            shown.push(who.clone());
            let who = if again > 0 {
                format!("{who} {}", again + 1)
            } else {
                who
            };
            let mut line = vec![TextPart::colored(&who, "gold")];
            line.extend(parts);
            f.cmd(cmd::tellraw(cmd::SELF, &cmd::text_component(&line)));
            any = true;
        }
        if !any {
            f.cmd(say("[debug] the map has no runtime state"));
        }
    }
}

/// A grey line in the executing player's chat.
fn say(text: &str) -> String {
    cmd::tellraw(
        cmd::SELF,
        &cmd::text_component(&[TextPart::colored(text, "gray")]),
    )
}

/// The debug book: a title page, then each section's lines, [`PER_PAGE`] to a page, each
/// running `/trigger <obj> set <n>`.
fn debug_book_item(title: &str, obj: &str, entries: &[DebugEntry]) -> ItemStack {
    let mut pages: Vec<Vec<Rich>> = vec![vec![
        bold(&format!("{title}\n\n")),
        Rich::Text(
            "Debug book. Click a line: teleport (Areas, Places), start an event (Events), \
             or show the state in chat (State).\n\n"
                .into(),
        ),
        Rich::Text(format!("No book? /trigger {obj} set {BOOK_AGAIN}")),
    ]];
    let mut section = "";
    let mut on_page = 0;
    for e in entries {
        if e.section != section || on_page == PER_PAGE {
            pages.push(vec![bold(&format!("{}\n", e.section))]);
            on_page = 0;
            section = e.section;
        }
        let style = Style {
            color: Some("dark_blue"),
            click: Some(Click::Run(cmd::trigger_set_typed(obj, e.number))),
            ..Style::default()
        };
        if let Some(p) = pages.last_mut() {
            p.push(Rich::Span(
                style,
                vec![Rich::Text(format!("> {}\n", e.label))],
            ));
        }
        on_page += 1;
    }
    let mut book = ItemStack::new("written_book", 1);
    book.book = Some(Book {
        title: "Debug".into(),
        author: "rmlc".into(),
        pages,
    });
    book
}

fn bold(t: &str) -> Rich {
    Rich::Span(
        Style {
            bold: true,
            ..Style::default()
        },
        vec![Rich::Text(t.into())],
    )
}
