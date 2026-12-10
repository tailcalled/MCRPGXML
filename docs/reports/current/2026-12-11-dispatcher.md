## One event dispatcher: done (branch `dispatcher`, commit 8dc5266)

Built-in and custom events now go through one dispatcher, as the proposal says. A few points needed decisions the proposal didn't cover (E.2–E.5); please look at those.

**Checks:**
- Full `cargo test` passes (lib 1083 passed, 3 ignored), including the safety net and `tests/gallery.rs`.
- Clippy is clean and fmt has been applied.
- All 13 smoke commands in docs/SCRIPT.md passed, one at a time, under the smoke lock with the repo's `server/`. Every one exited 0, the gallery `--steps` runs (plain and dialog/debug) included.
- I didn't touch `src/terrain/`.

### What changed
- **E.1 What was deleted.**
  - The built-ins' own dispatch: `Receiver::Bound` built from `n.handlers` in the click code, in `entities::dispatch_fn`, in pickup (`use` bindings) and in `held::item_uses`.
  - `HandlerBinding` routing in `entity_events`, and `REGION_EVENTS`.
  - On the checker side: `Checker::builtin_firers`, `is_builtin_event`, `placed_inside`, and the interim errors "`on X` as a member never runs" and "`bubble use` does nothing".
- **The walk.**
  - In `src/script/events.rs`: `walk`, `receivers`, `builtin_receivers`, `fired`, `own_chain`, `is_root`, `start_receivers`.
  - Detection is unchanged per event: click box and advancement, hand blocks, traders, the polls, pickups, the held-item advancement.
  - `Receiver::Bound` now records the node it is bound on (`on`).
- **Checker** (`src/check/events.rs`):
  - New: `own_sources`, `fires_inside`, `listens_own`, `check_on`, and `Send` (where an event comes from, with its values).
  - `sent_out` now includes built-in events passed on with `bubble`, so the inferred `sends` and `rmlc api` list them.
- **Items** (`src/items.rs`): `listeners`, `passes_on` and `heard`. They are read from the new `Instance.ons` and `Instance.bubbles`, which expansion fills.
- **Docs:** reference §11.2/§11.7 (the boundary stops an event; nothing catches it), SCRIPT.md "Events", LANGUAGE.md §9, the LANGUAGE.md decision log entry, CHECKER.md, one line in the conventions pitfalls, and the proposal's status.

### Decisions the proposal didn't settle
- **E.2 A component's root is the same thing as the component placed.**
  - Read literally ("out of the component only with `bubble`"), the proposal would break `<npc on:talk={f}/>`, `<lamp_column on:use>` and `<chamber on:enter>`: the binding sits outside the component.
  - So an element's own event is also the event of each component it is the root of. Their members and the bindings on their placements hear it, and it goes on from the outermost placement without `bubble`.
  - Events from deeper inside still stop at the boundary.
- **E.3 When an element sends a built-in event.** It sends one when something listens:
  - a binding on it, or on a component it is the root of; or
  - an `on` member that its walk reaches, provided its kind sends the event.

  Once sent, the bindings around it hear it too (as with `emit`). A binding on an enclosing element does not by itself make the elements inside it send. Otherwise every prop inside an `<area on:enter>` or `<floor on:enter>` would get its own poll.
- **E.4 A member doesn't make a place send a right-click.** Read literally, a member `on use` would put a click box over every area, building, floor or room in the markup. That box catches every click inside, the levers' too; the exhibit inside `<exhibit>` (an area) would have been unusable. So `use`/`talk` on a place is noticed only where it is bound on the place (`check::sends_unbound`); `enter`/`leave` are not limited.
- **E.5 Items.** An item is used in a hand, not where it was placed. Its `use` reaches its root's bindings and the `on use` members of its item components, and leaves the item only with `bubble use;`. An item that passes `use` on is its own instance (it gets its own id), like one that emits.
- **E.6 Members of custom events may now take the source element first** (`on opened(v: ref Prop, n: int)`). Before, the checker rejected that although the runtime already passed it. A handler must fit every sender (built-in and custom of the same name).
- **E.7 A member with nothing reaching it is an error**, for every element event. Before, `on pickup` with no `<pickup>` in the markup was accepted silently. Two checker tests used such a member only to test policies; I added a `<pickup>` to their markup.

### What changes for existing maps
I built all five example maps before and after and compared the output:
- **tiny, village, turns:** byte-identical.
- **Gallery, `events` exhibit:**
  - Before, the exhibit placement's `on:enter={visit}` and its root area's `on:enter={name_it}` were polled separately over the same box.
  - Now one poll runs both.
  - Its smoke line now calls `.../events/exhibit/area.enter` (updated).
- **Gallery, pickups:** only comments changed.
- **Lamplighter, the foreman office (`<chamber on:enter={ambush}>`):** this one runs differently.
  - Detection moved from the component placement to its root building.
  - The enter box is now the building's own (y 64–74) instead of the whole column from the world's bottom to its top. That column was the "outdoor" fallback, applied by mistake because the placement had no shell.
  - Standing on the roof no longer springs the ambush early.
  - The SCRIPT.md smoke call is now `.../foreman_office/office/building.enter`.
- **A bound element inside a place with the same binding (no example map has one):** enclosing bindings now hear the inner element's event.
  - `reactive_tests::a_hidden_place_has_nobody_in_it` has a cell with `on:enter` inside a place with `on:enter`.
  - The outer handlers now also hear the cell's events.
  - I changed the test's outer handlers to take the element and count only their own (`if p == mist`). Each assertion still checks the same thing.
- Nothing that ran before has stopped running. Member `on use/talk/enter/...` handlers were errors before, so no existing map uses them.

### The exhibit
- `lever_bank` in `examples/gallery/scripts.rml`, listed after `<events/>` in the workshop topic, titled "Which lever was it?".
- Three labelled levers with no handlers, and one member `on use(lever: ref Prop)` that sets an enum (`last`) and counts pulls.
- The lamps and the column are in a separate `bank_lamps` component, so the member doesn't put click boxes on them. That shows the component boundary too.
- Its smoke lines (pull green, then blue; check `last`, `pulls` and the two bulbs) passed on the server.

### Tests
`src/script/dispatch_tests.rs` runs maps in the interpreter, with levers used by hand. It covers:
- a member hearing every lever and getting the right element (no click boxes over the area or the levers);
- `bubble use` needed at each component edge (including the "`bubble use`: no `use` event can arrive from inside `vault`" error);
- a villager root's `talk` reaching its component's member and the binding on the placement, with one click box;
- a custom `emit use;` and a bell's own `use` reaching the same member;
- a binding on a lever plus the binding around it on its area both running, while an unbound lever sends nothing.

`src/check/kind_tests.rs` has new member and bubble rules and the custom/built-in name overlap.

### Awkward with the proposal
- E.2 and E.4 are the places where the literal text would have broken existing bindings or made `on use` members unusable. Both are rules about which elements send, documented with their reason. The user may want to confirm them.
- `enter`/`leave` now reach enclosing bindings (E.3, and the `reactive_tests` change above). This follows the proposal ("built-ins bubble like custom ones, through the markup"). For entering nested places it is rarely what an author wants: the outer place's handler runs again with the inner place as the element. If the user would rather `enter`/`leave` not reach enclosing bindings, that is a small change in `walk`/`fires_inside`.


## Main session's review
- **E.8 (a test adapted to new semantics, flagged)** `reactive_tests::a_hidden_place_has_nobody_in_it`: its outer handlers
  now take the element and count only their own (`if p == mist`), because under the new rule an inner cell's
  `enter`/`leave` reach the outer place's bindings. The assertions check the same counts; the test changed because the
  meaning changed, not to pass. Whether `enter`/`leave` should reach enclosing bindings at all is the open question at
  the end of the report.
- **E.9 (fine)** The Lamplighter's foreman ambush changes for the better (its enter box was the whole column by mistake);
  three of five maps are byte-identical.
