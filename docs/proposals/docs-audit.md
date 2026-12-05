# Documentation audit (2026-12-05)

Step 1 of `docs/proposals/docs-restructure.md` (accepted). Every claim in `docs/LANGUAGE.md` and the module notes, checked
against the code at master `9873853`, against `docs/proposals/script-ir.md` ("Decisions", "Rulings") for the script semantics,
and against each other. Read-only: no doc but this one was changed. Probes were run with the handed-over `rmlc` on small maps.

**Verdicts:** **impl** (the compiler does it; where), **settled** (decided, not implemented), **open**, **obsolete** (superseded;
by what), **contradicts** (the code does something else; what and where). **Goes to:** **ref** (reference), **conv**
(conventions), **design**, **module** (module notes), **drop**.

Line numbers: `LANGUAGE.md:N` is the doc; code is `file:line`.

---

## 1. `docs/LANGUAGE.md`, section by section

### Header and §1 Goals (1-47)

| Claim | Verdict | Goes to |
|---|---|---|
| Status: "draft, provisional; `examples/lamplighter/` is the real spec" (3-10) | obsolete: the compiler and its tests are the spec now; the lamplighter is one example among the idiomatic ones | design (rewrite) |
| "Revision 3 (2026-11-28)" (12-14) | obsolete: there have been dozens of decisions since | drop |
| Goals: compositional, markup is world content, no coordinates, generator fills details, one expression language, deterministic (18-31) | impl / principles | design (the principles); one line each on determinism and "markup is world content" in ref |
| "layout's choices are keyed by tree path"; compile-time random expressions draw from map-wide shuffle bags (28-31) | impl: `src/expand/bags.rs:1-30`, `src/rng.rs` | ref (one short rule), design (why bags) |
| Kept/dropped from HTML/CSS/Vue/Jinja table (33-46) | rationale | design |

### §2 Files and lexical rules (48-76)

| Claim | Verdict | Goes to |
|---|---|---|
| A file is declarations; markup is a component body or an element value in expressions | impl (`src/syntax/parser/mod.rs`) | ref |
| C-style comments everywhere, also between markup elements; `;` ends statements | impl (`src/syntax/lexer.rs`) | ref |
| Imports per file, static, relative to the importing file, not re-exported; `import "x" as lamp;` → `lamp.x` | impl (`src/syntax/loader.rs`, `src/check/env.rs`) | ref |
| `std/` is a reserved prefix for the bundled library (only in the decision log, 1084-1085) | impl (`src/check/prelude.rml:8` imports `std/roads.rml`) | ref (missing from §2) |
| `snake_case` identifiers, `PascalCase` types | impl only as a convention (nothing enforces it; enums like `RoadSide` follow it) | conv |
| Script keyword list (62-64) | **contradicts**: `src/syntax/lexer.rs:47-87` also reserves `is` (missing from the doc) and `native` everywhere (the doc says "if the prelude uses it"); `changes` is contextual (`src/syntax/parser/mod.rs:1213`) | ref (list from the lexer) |
| `on` is a name after `.` (`valve.on`) | impl (`src/syntax/parser/mod.rs:210`) | ref |
| Markup names unaffected by script keywords; template keywords inside `{% %}`; fixed attribute names (`ref id slot style layout on:`) no component may declare | impl | ref |
| A ref/param script must name can't be a keyword; the error suggests a rename | impl (`src/check/env.rs:1354`) | ref |
| Strings verbatim, no line breaks, adjacent strings join, `{expr}` interpolates, escapes `\n \{ \" \\`, `r"..."` raw (may span lines) | impl (`src/syntax/lexer.rs:613-717`, tests at 779-802) | ref |

### §3 Types (78-194)

| Claim | Verdict | Goes to |
|---|---|---|
| Type table: `int` (32-bit), `bool`, `text`, `real` (fixed-point, hundredths, floor rounding), `duration` (units `t s m h`, largest first, decimals only last), `Size` (`7x7`) | impl (`src/syntax/lexer.rs:93-95`, `src/expand/value.rs`) | ref |
| Minecraft id types `Block`, `ItemType`, `EntityType`, `Sound`, `Particle` | **incomplete**: the checker also has `EffectType`, `Biome` (`src/check/env.rs:459-469`), plus `Style` and `Event` (`env.rs:548-578`). `EntityType` is declared but no prelude signature uses it | ref (full list) |
| Element kinds `Map, Region (Area, Landform), Building, Floor, Room, Prop, Entity, Item, Record...` | **incomplete**: the prelude also has `Element`, `Drop`, `Trade`, `Lore`, `Page`, `Turn`, `Road` (`src/check/prelude.rml:14-41`) | ref (from the prelude) |
| Opaque types (`Party`, `Player`, `Box`, `Shell`, `Ground`, `Mark`, `Roads`, `Stretch`, `Spot`, `Effect`, `Vec`, `Camera`, `Sim`, `SimPlayer`) | not in LANGUAGE at all; impl (`prelude.rml:44-57`) | ref (`rmlc api`) |
| Optional values: reads give optionals, actions need `?.`, `f(x?)`, `??`, narrowing by `!= none`, `is`, a `bool?` condition; the error lists three ways | impl (`src/check/flow.rs`, `src/check/expr.rs`; CHECKER.md "Optional values") | ref |
| "`by.health` is an `int?`" (100) | impl (`prelude.rml:527` `Entity.health: int`); **the decision log at 1181 says `real?`: wrong** | ref; fix the log |
| A check on a component's param or `state` holds until the next side effect | impl (decision 2026-12-03; CHECKER.md "Until a side effect") | ref |
| Styled text `<text>`: colours, `b i u s`, `hover`, `click url/copy/suggest/run`; `{% if/for/pick %}` inside, compile-time except a runtime `{% if %}` in text shown at runtime | impl (`src/syntax/rich.rs`, `src/check/text.rs`) | ref |
| A click value with a runtime number is an error; a runtime bool/enum is one command per value | impl (decision 2026-11-30) | ref |
| Item `name` is `item_name` (not italic) | impl (`src/version/`), decision 2026-11-30 | ref (one line) |
| `x is ref T` / `x is T`, narrowing, never widening, always-true test is a warning | impl (`src/check/expr.rs:1536`) | ref |
| `x is T` "can't be used in code that runs in the game" | impl per the 2026-12-02 decision (checker) | ref |
| String literals adapt to enums and registry ids; items are bare names, a string for an `ItemType` is an error | impl | ref |
| `int` widens to `real` exactly; the only two implicit conversions | impl | ref |
| Element kinds are the content model; component kind = root's kind; `-> Prop` for build-only components; a kind fits where its parent fits; `<group>` is the union of its children; `-> Item` decides a block/item root | impl (`src/check/markup.rs`, `src/check/kind_tests.rs`) | ref |
| Randomness: `a~b`, `x \| y`, precedence; bags for ≥3 outcomes, independent draws for two; compile time vs runtime | impl (`src/expand/bags.rs:1-30`); runtime `\|` of numbers and text impl (`src/script/lower.rs:470-525`; probe: no warning) | ref; the bag mechanics to module |

### §4 Markup (196-287)

| Claim | Verdict | Goes to |
|---|---|---|
| Attribute values `"string"` or `{expr}`; bare attribute is `{true}` | impl | ref |
| Children: elements, `{% %}`, `{expr}`, quoted strings; `children` / `slot=` params; `children: text` | impl | ref |
| An attribute and a slot child are two ways to write one param; both ways is an error | impl (`src/check/markup.rs:1304,1483` `given_twice`) | ref |
| Vanilla ids as tags, resolved by the expected type; `item: block: entity:` prefixes | impl | ref |
| Items are components; the compiler tags each with its component | impl (`src/items.rs`) | ref |
| No NPC/mob distinction; a talk/use handler without `ai`/`invulnerable` written warns | impl (`src/script/events.rs:469`) — **note: the warning is in the script compiler (at build), not the checker** | ref |
| Event bindings `on:x={f}`: element first, then a prefix of the event's values; `hurt(by, amount)`, `death(by)` | impl (`src/check/events.rs:23-45`) | ref |
| `<group>`: no blocks, sets properties, layout `contents` by default | impl (`src/layout/spots.rs:84`) | ref |
| Templating: `{% for %}` (with `: Type`), `{% if/elif/else %}`, `{% pick %}`/`{% or weight N %}` | impl | ref |
| "`{% pick %}` ... seeded by tree path like every random pick" (245) | **obsolete**: a pick draws from its shuffle bag like any random expression (`src/expand/bags.rs:15,297`); the line predates the bags. Same stale wording in `examples/tiny/map.rml` ("each placed lamp post gets its own pick, keyed by where it sits in the tree") | ref (fix) |
| Runtime `{% if %}` is reactive; "replaces a separate `when` attribute" | impl; the history part is design | ref / design |
| Markup vs `ref T` (blueprints and instances): what each can do; refs inferred; `ref` per name; mixed types allowed | impl (decisions 2026-12-02/03; `src/check/ref_tests.rs`) | ref |
| `x.children`: placed elements in order, no text, none under a reactive `{% if %}`; a `for` over the `children` param in runtime code or a build is an error | impl (`prelude.rml:512-517`; SCRIPT.md "Records at runtime") | ref |
| A build reads `pub let`s of what is placed in it | impl (road styles; `std/roads.rml:25-35`) | ref |
| `{% for x in children %}` loops markup, picks redrawn if `{children}` places them again | impl | ref |
| `ref=` lexical, `id=` global per imports, `#id.name` the author's ref | impl | ref |
| An element value in markup may have an `id` but no `ref`; code-made elements have neither | impl (trusted; not probed) | ref |

### §5 Declarations (289-395)

| Claim | Verdict | Goes to |
|---|---|---|
| Declaration table: `component`, `inherit property` (namespaced), `style ... extends`, `enum`, `test` | impl (parser); `test` is parsed, checked and expandable (`src/expand/markup.rs:310`) but **never run** (see §13) | ref |
| Member table: `state`, `pub state`, `static ...`, `pub let`, `let`, `fn`, `pub fn`, `on`, `when`, `for x in list { when }`, `bubble`, `fn build(box)`, `fn build(box, ground)` | impl | ref |
| Member table is missing `fn build(box: Box, shell: Shell)` (attachments) and `fn build(box: Box, roads: Roads)` (road designs) | gap: both impl (`prelude.rml:443-466`; STRUCTURES.md, LAYOUT.md "Road styles") | ref |
| `static` members: rules, reached through the type name or an instance, no `static for`, `static when` exists, a static member can't `emit` | impl (`src/check/expr.rs:873`); the "can't emit" rule is only in the decision log (1299) | ref |
| Params with defaults are optional; random defaults draw one per instance | impl | ref |
| Records: `<record>` anywhere, no space; record types; `T.all` in source order, runtime only (compile time is an error) | impl (probe: "`note.all` is only known at runtime", at build, not at `check`) | ref |
| "A record type's only member is `all`" (337) | **obsolete**: static members of a record component are reachable through the type name too (decision 2026-11-30, 1316-1335); only a record type with no static members keeps "has no member" | ref (fix) |
| `error(message, at:, notes:)` / `warning(...)` reported where the user wrote the value | impl (`prelude.rml:375-381`; EXPANSION.md "Errors from library code") | ref; how the value is followed back: module |
| Forwarding `..rest`: opaque, spread any number of times, type = params every target accepts, never `children`/`style`/placement/inherited properties; required if any target requires; an attribute the component writes itself can't be forwarded; `explain` shows "forwarded from" | impl (CHECKER.md "Forwarding"; `src/check/rest.rs`) | ref (rules); explain output: module |

### §6 Properties (396-439)

| Claim | Verdict | Goes to |
|---|---|---|
| An attribute is a param, an inherited property, or a placement property (`side at facing weight`), plus fixed attributes | impl (`prelude.rml:104-107`) | ref |
| "the standard library declares `wear`, `moss`, `light`, `clutter`, `biome`, `time`, `road` and `road.*`, `palette.*`" (402) | **contradicts**: `light` and `time` are declared nowhere (`prelude.rml:110-111` says so; probe: "property `light` is not defined yet: treated as a placeholder"). Declared and missing from the doc: `roughness`, `edge`, `cave`, `lintel`, `stone_mix` (`prelude.rml:112-158`), `palette.gate` (`std/places.rml:7`), `palette.cloth` (`std/rooms.rml:10`). And they are the prelude's, not std's, except the last two. The Lamplighter's styles also set undeclared `light`, `flowers`, `cobwebs`, `broken` (`examples/lamplighter/lib/lamplight.rml:66-68`) | ref (list from `rmlc api`) |
| A placement property nothing reads is an error at build | impl (`src/layout/unread.rs:64`) | ref |
| `length` is a param of `<area>`; a wrapper forwards it | impl (`prelude.rml:167`) | ref |
| `style=` on every element, never a param; style bundles, attributes win, later styles win, `extends` | impl | ref |
| A property may hold an element; a style may set it | impl (`prelude.rml:139` `road: Road = <simple_road/>`) | ref |
| Reading a property is lexical per component; param defaults see the instance's properties | impl (EXPANSION.md) | ref |
| "(`.` separates property namespaces; `:` separates import namespaces.)" (439) | **contradicts** §7, GRAMMAR Choice 1 and `src/syntax/parser/expr.rs:356-390`: import aliases use `.`; `:` in an expression is an error | drop |
| Namespaced properties; a property may be named like a namespace (`road` and `road.width`); palettes are styles | impl | ref; "palette is not a separate concept" → design |
| Std components declare placement names as params (`weight: int = 1` on every room in `std/rooms.rml:189-284`; attachments' `at: text = "window"` in `std/buildings.rml:27-250`) | **undocumented**: LANGUAGE says placement properties are read by the parent's layout and may be written on any element; nowhere does it say a component may declare one as a param, nor what that means (for attachments `at` names a shell mark) | ref, or an open question for design |

### §7 Names (441-473)

| Claim | Verdict | Goes to |
|---|---|---|
| Declarations visible in the file and files importing it; two imports with one name is an error only on use, asking for `as` | impl (`src/check/env.rs:904-907`) | ref |
| Qualified names with a dot in markup and expressions | impl | ref |
| A colon only for registry prefixes in tag names | impl (`src/syntax/parser/expr.rs:381`, `markup.rs:201` give the hint) | ref |
| Dots resolved by the checker by the first segment; an alias that is also a property namespace is an error | **partly impl**: reported in expressions (`src/check/expr.rs:2866`); **not** in markup: probe with `import "lib.rml" as palette;` accepted `<barrel palette.wall="stone">` and `<palette.thing/>` silently | ref; a bug to file or fix |
| `ref` lexical; `#id` unique, follows imports, error naming the file to import | impl (`src/check/events.rs:930`) | ref |
| Shared ids live in a shared file (the main quest in `lib/quests.rml`) | impl as an idiom | conv |
| A component that sets an `id` inside itself can be placed once | impl (`src/check/events.rs:552`) | ref |
| `#id.name`: public members first, then the author's `ref` inside `#id`'s markup | impl (decision 2026-11-30, 1263) — **§4 line 284 states only the ref half** | ref (once) |
| An id names something only in a world that places it; test worlds warn | impl (`src/check/events.rs:684-728`) | ref |

### §8 Layout (475-614)

| Claim | Verdict | Goes to |
|---|---|---|
| Two passes, seeded by tree path | impl (layout v0; LAYOUT.md) | module (one line in ref) |
| Layout table (`route cluster building floor room stack contents grid scatter overlay`), defaults, "also allowed on" | impl; a test reads the table (`src/check/layout_table_tests.rs`, `src/layout/spots.rs:81-90`) | ref |
| Elements without a default pack children in rows | impl (`spots.rs:88` `"pack"`) | ref |
| "everything off it is filled with the inherited `edge` terrain (`forest` or `cliffs`, never mixed in one place)" (503, and again 614) | **contradicts**: `Edge` has `sea` too (`prelude.rml:67`), and the Lamplighter's map sets `forest`, `cliffs` and `sea` per area, blended where it changes (`examples/lamplighter/map.rml:22-24`); TERRAIN.md v2/v3 | ref (fix) |
| Roads implied; each area paves its half with `palette.path`; `road.width` 1/3/5/7, default 3; lanes half or `road.lanes`; widening a block at a time | impl (`src/layout/width.rs:196`; `prelude.rml:120-125`) | ref |
| Road styles: `road.*` properties, `road={<road>}` with `<along>`, own designs on `<road_bed>`, `<boardwalk/>` | impl (`std/roads.rml`; LAYOUT.md "Road styles") | ref (properties, `<road>`, `<along>`, `<boardwalk>`); writing a road design → `rmlc api` part 2 |
| `<turn dir angle align>`; self-intersection error with a picture | impl (`src/layout/crossing.rs:226`) | ref |
| "A route that runs into itself (or comes back within 10 blocks of itself) is an error" (524) | impl for "runs into itself"; the 10-block figure not verified in `crossing.rs` (the clearance constant lives in `src/terrain/shape.rs:107`, "the playable strip keeps this far from the line midway between two stretches") — the agent's LAYOUT audit below has the number | ref |
| `<spawn/>`: at most one; else the road's start | impl (`prelude.rml:188-190`) | ref |
| An `<area>` inside a site is a side path | impl (LAYOUT.md) | ref |
| "Things that don't fit are an error saying how much is missing" | impl (`src/layout/room.rs:447`) | ref |
| Non-spatial elements take no space | impl (records) | ref |
| Generated props measure themselves; `box.mark` names spots | impl | ref |
| "A generated thing that should fill whatever space it is given declares `stretch` and reads `box.size`" (535-536) | **not implemented / obsolete**: no `stretch` anywhere in `src/check`, `src/layout`, `prelude.rml` or `std/` (grep). Builds that want a given size are a `<group layout="room" size=...>` root, or a positioned build (`box.size` is the room it got) | ref (drop or replace) |
| Placing from a build: `place(what, at, facing, size, blocked)`; height 0 on the ground; road spots; returns `ref`; state-following attributes; not areas/landforms/turns; up to 12 rounds; `#id` once; `T.all` lists late ones last | impl (`prelude.rml:362-372`; `src/late/mod.rs:52,290-296,597`) | ref |
| Positioned builds `fn build(box, ground)`; `ground.height(x, z)`; not on a plain `<group>` root | impl (`prelude.rml:454-459`) | ref |
| Written facing forward (-z), layout turns in quarter turns, `facing=` values, spots to face | impl (LAYOUT.md "Named spots"; `src/layout/spots.rs:76` directions) | ref |
| `at` names a mark or a built-in spot; per-layout spot lists; reserved names; unknown spot is an error (warning in a placeholder) | impl (`src/layout/spots.rs:40-73`, `src/layout/cluster.rs:49-54`). The doc's list misses that a `cluster` area offers `center edge road_entry road_exit` (no `corner`), and that `slope` is only on landforms with a top (`src/layout/landform.rs:38`) | ref (table from the code) |
| Reactive things reserve their largest variant | impl | ref |
| No spatial constraints between distant elements | principle | design |
| Terrain from landforms; native list `hill mountain sea_stack lake marsh shore ridge river` | **incomplete**: `shallows` is native too (`prelude.rml:293`) | ref (from `rmlc api`) |
| "The road's height follows the landforms beside it" (612-613) | **obsolete** since terrain v7/v8: only a landform the road crosses sets it (`src/terrain/profile.rs:3-11`) | ref (fix) |
| "keeps the map linear without invisible walls" (503) | **contradicts** TERRAIN's barriers (invisible barriers where the land doesn't keep players in) | ref (fix) |
| Road climbs at most 1 in 3 | impl (`prelude.rml:261`) | ref |
| Areas set `biome`, `roughness`, `edge` | impl | ref |

### §9 State, events, reactivity (616-720)

| Claim | Verdict | Goes to |
|---|---|---|
| State per instance, the map's state is global, shared by the party | impl (SCRIPT.md "State") | ref |
| Runtime state types | **missing from LANGUAGE**: only `int`, `real`, `bool`, enum state works at runtime; `text`, lists and optional state (`int?`) are a warning and their assignments are left out (probe; SCRIPT.md:84) | ref (as a limit) |
| Spawners: children are slots, respawn in the slot, no `count` | impl (`prelude.rml:238-242`) | ref |
| Events: `talk use enter leave spawn hurt death tick pickup`, broadcast `start`, `join(first)`; std quests emit `started progress done abandoned`, steps `completed`; custom `emit` | impl (`src/check/events.rs:23-28`; `std/quests.rml:15-17`) | ref; the quest events go to `rmlc api` |
| Items in hand: `on:use` on the root item; per instance; items with `state` are their own; `has`/`count`/`take` by type; state per component instance, not per stack; `bound` | impl (SCRIPT.md "Items", "Which instance a stack came from") | ref |
| `emit` leaves its component; events stop at the boundary unless `bubble`; slotted children belong to their author | impl (SCRIPT.md "Events") | ref |
| Blocks with a state of their own (`on`, `open`): attribute = start or follow; read and assigned; last writer wins; `on:use` after the block acts; no redstone | impl (`prelude.rml:299-303,534-537`; SCRIPT.md "Blocks with a state of their own") | ref |
| Reactive attributes and `{% if %}`: few-valued state; terrain shape never reactive; swap size warning at 10 000, error at 100 000 | impl (`src/swaps.rs:29,33`) | ref |
| "Blocks of an `{% if %}` inside another change only with the outer one, for now" (694) | **obsolete**: nested switches are dimensions of the outer unit, drawn in every combination up to 64 variants (`src/switches.rs:15-22,78`); only past that cap do they change with the outer one (a warning) | ref (fix) |
| A runtime `{% if %}` inside something made once is an error; SCRIPT.md lists the places | impl (`src/check/places.rs`) | ref (the list, short) |
| `when value { }`: turns true; on first load; `/reload` doesn't rerun; `player` optional; needs a policy if it waits | impl (SCRIPT.md "`when` blocks"; decision 2026-12-04) | ref |
| `when value changes { }` | impl | ref |
| Reactive sources: state, inventories, `alive`/`health`, `party.inside(...)`, pure functions; `chance(level)` draws at compile time; others an error | impl (`src/check/sources.rs`) | ref |

### §10 The script language (722-797)

| Claim | Verdict | Goes to |
|---|---|---|
| Compile time vs runtime; `box.set/fill/clear` at runtime | impl (SCRIPT.md "`box` at runtime") | ref |
| Statement list (`let`, `=`/`+=`/`-=`, `if`, `for`, `while`, `return`, `wait`, `emit`, `fork`, `parallel`, calls, `if` expression) | impl | ref |
| Runtime limits not stated in LANGUAGE: `wait` durations must be known when compiled (`wait if c { 8s } else { 15s }` is the way); passing text to a function is unsupported (std's `quest.hint` is a no-op for this, `std/quests.rml:97-99`); lists at runtime only as unrolled `for` over `T.all` / `x.children`; recursion of a function that doesn't wait is unsupported (probe: "a recursive call isn't supported at runtime yet") | impl as limits (SCRIPT.md:84,182,234-236,1806-1811) | ref ("not supported yet" list) |
| Policies `exclusive queued restarting concurrent`; needed on code that can wait (functions, handlers, `when`s); a warning on one that can't; `on start` needs none; helpers need their own; waiting for a call of itself needs `concurrent`/`restarting` | impl (`src/check/policy.rs:7,59`) | ref |
| **script-ir "Decisions"**: a policy is needed whenever calls can overlap: when the function waits **or comes back to itself while running** (recursion, through a `when` or an `emit`); a function with a result that comes back to itself can only be `concurrent`; "no warnings for the old compiler" | settled (new compiler). **Differs from today**: LANGUAGE (758-760) and `policy.rs:7` tie the policy to waiting only, and warn on a policy where nothing waits; recursion is rejected today | ref (write the new rule) |
| `parallel`: branches copy the locals, "can read them but not change them" (767-768) | **contradicts mildly**: changing one is a warning, the change is lost (SCRIPT.md:225-228), not an error | ref |
| "A conversation that ends in a `choose`": let lines be `exclusive` and the question a `restarting fn` of its own, started with `fork` (769-772) | **obsolete** by script-ir "Decisions" (2026-12-04): a `choose` inside a locking function is shown again to whoever calls while it waits; "a conversation with a question is one plain `exclusive fn` again". Today's code and the examples still use the forked `restarting fn offer()` (`examples/lamplighter/areas/emberwick.rml:150-181`), so the idiom changes with the rewrite | ref (new rule), conv (after the rewrite) |
| Operators list; precedence in GRAMMAR.md | impl | ref (precedence table belongs in the reference too) |
| `&&`, `\|\|` evaluation | **differs**: today both sides are evaluated and only pure calls are allowed on the right (SCRIPT.md:1424-1428); script-ir "Decisions": strictly left to right, `&&`, `\|\|`, `??`, `if` run only the side they need, `x += f()` is `x = x + f()` | ref (the new rule) |
| Dialogue: `speaker: "line";` (ref, `#id`, quoted name; also a local, a param); waits until read (0.5 s + 25 chars/s, at most 8 s); 32-block radius | impl (SCRIPT.md:207-215); the timing and radius are not in LANGUAGE (only the stale 1053 figures) | ref (briefly) |
| `choose { "x" => ..., "y" if c => ... }` to the chooser; chat by default, `--choices dialog` | impl (`src/main.rs:102-105,290-295`; SCRIPT.md "Choices") | ref |
| **script-ir "Rulings"**: after a `choose`, `player` is whoever answered; everyone who was shown it may answer, first answer counts; the answer is echoed like a spoken line (no reading pause); a newer question to the same player replaces the open one outside a lock | settled (new). **Today** only the chooser may answer and a newer `choose` makes the open one pick nothing (SCRIPT.md:1970-1978) | ref (new rule) |
| Choice labels: LANGUAGE §3 lists `choose` labels among styled text | impl for styled labels known when compiled (`src/script/choose.rs:45-80`); SCRIPT.md:1979 "Option texts must be plain text (no `{...}`)": runtime values in a label are unsupported (a warning, the `choose` left out) | ref |
| Context values `here`, `player`, `party`, `party.random()`; where `player` is optional; `Player` params | impl (`src/check/flow.rs:43`; SCRIPT.md "Events") | ref |
| `command("raw")` escape hatch, runtime only | impl; script-ir: an opaque step until the completeness pass | ref |
| **script-ir "Rulings"**: starts run in place (a `fork`, a handler, a `when` runs up to its first wait before the starter goes on); `restarting` stops the old call at once; `queued` runs before the ender's caller goes on; several `when`s on one state in tree then source order | settled (new). **Today** starts of waiting functions are deferred to the end of the piece (SCRIPT.md:271-279) | ref (ordering rules) |

### §11 Multiplayer (799-827)

| Claim | Verdict | Goes to |
|---|---|---|
| `player.*` vs `party.*` (`has count take give tell say title checkpoint size near any effect inside random`); `take` all or nothing; `holds` either hand | impl (`prelude.rml:383-410`) | ref (`rmlc api` for the list) |
| `share` on `<reward>`, `<drop>` (no default), `<pickup>` (`each` default); `share="one"` with no player goes to a random member | impl (`prelude.rml:245-248`; `std/quests.rml:209-227`; `src/check/markup.rs:1949`) | ref |
| `give` takes an item type, an item element, or an item in the world | impl (`prelude.rml:393,410`) | ref |
| `set_max_health` heals to full, 1..1024 | impl (`prelude.rml:526`) | ref |
| Dialog screens in multiplayer: research notes, "to be tested in-game" | rationale | design (or research) |

### §12 Cinematics (829-839)

| Claim | Verdict | Goes to |
|---|---|---|
| `cutscene { }`, `camera.fly/look_at`, `npc.walk_to/look_at/swing` | **mostly not implemented**: `cutscene` parses (`src/syntax/parser/stmt.rs:190`) and is left out with a warning, as are `party.fade_out/in` and `swing` (SCRIPT.md:1806-1808); `camera` has no compiler support at all (no use in `src/script/`); `walk_to` teleports with a warning; `look_at`, `teleport_to` impl (SCRIPT.md:1099-1113) | ref: only what works (`teleport_to`, `look_at`); the rest → design (aspirational) |

### §13 Compiler and tooling (841-879)

| Claim | Verdict | Goes to |
|---|---|---|
| Pipeline (843-845) | **obsolete**: misses terrain, late placement, the splice (ARCHITECTURE.md has the current one) | drop (module notes have it) |
| `check`, `render`, `explain <path>` | impl (`src/main.rs:48-126`) | conv (how to work) |
| "`render`: a top-down map PNG plus a 3D view per site" | **contradicts**: `rmlc render` writes `top.png` and `oblique.png` for the whole map (`src/main.rs:121-126`; RENDER.md) | conv |
| Tests: `tests/` folder by convention; `rmlc test <map dir>` runs them | folder impl as convention; **`rmlc test` does not exist** (`src/main.rs` has `parse check explain build demo-world render gen-colors`) | conv (folder); design (the runner, settled not implemented) |
| A test: markup world, then a script; a non-map root goes on a small flat area; tests reach refs and state inside components | **checked and expanded only**: `test` declarations parse and check (`src/check/expr.rs:3066` "only tests can reach it"; `src/check/expr.rs:881` "a test can't `emit`"), but nothing runs them | ref (syntax, marked "checked, not run yet") or design |
| Simulator of players, inventories, quests, time; `sim.*` / `p.*` API | **settled, not implemented**: the prelude declares `Sim`/`SimPlayer` (`prelude.rml:551-565`); `src/script/sim.rs` is an mcfunction interpreter for the compiler's own unit tests, not this simulator; `src/reference/` is the new reference interpreter for the safety net | design |
| "rmlc check should fail on a quest step nothing can complete, or an `#id` nobody declares" | `#id`: impl; the quest-step check: not implemented (no such diagnostic) | design |
| In-game tests in a separate optional datapack | open | design |
| `server/` note | dev info | drop |

### §14 Decision log (881-1543)

Goes to **design** as outcomes (per the user's rule: record decisions, not discussion steps). Entries that are superseded or wrong
and must not be copied as they stand:

| Entry | Problem |
|---|---|
| 2026-11-28 "No journey/stage/road" (894) | `road` is a property and std component now (road styles, 2026-12-04); the entry means the old `<journey>` structure. Reword |
| 2026-11-28 follow-ups "No `when`: reactive `{% if %}`" (958) | `when` exists as a member (2026-11-29 quests in std); the entry meant a `when=` attribute |
| 2026-11-29 later: "Event names as values are bare names. (Not yet applied.)" (944) | still not applied: `sim.emitted(shrine, "lit")` takes a string (`src/check/events.rs:331`; `examples/lamplighter/tests/wayshrine.rml:20`). Settled, not implemented |
| 2026-11-29 open "relief=/biome= ... water=" (935-936) | settled by landforms (terrain v1-v3) |
| 2026-11-29 runtime semantics, concurrency default concurrent (1036-1049) | superseded by 2026-12-04 (a policy is required) and by script-ir "Decisions" |
| 2026-11-29 dialogue defaults "1 s plus 1 tick per character capped at 10 s" (1053-1055) | superseded by the same day's play-test: 0.5 s + 25 chars/s, at most 8 s (1107-1108; SCRIPT.md:211-215) |
| 2026-11-29 items: `share="one"` reward with no player is a compile error (1064-1067) | superseded by revision 3: goes to a random party member (1244) |
| 2026-11-29 first play-test: quest sidebar, `/trigger quests`, `choose` as a dialog by default (1098-1116) | superseded: no sidebar (1157), std journal (1268-1273), chat by default (1155) |
| 2026-11-29 second runtime play-test: quest journal native, last hotbar slot (1157-1163) | superseded by std's `quest_journal` (first free slot) |
| 2026-11-29 optional values: "`by.health` is `real?`" (1181) | wrong: `int?` (`prelude.rml:527`) |
| 2026-11-29 quests in std: "The port of the quest system itself is not done" (1230-1231) | superseded by revision 3 (1233), done |
| 2026-11-30 trigger regions "(Not yet applied; BACKLOG.md, Runtime.)" (1246-1248) | applied: SCRIPT.md:1073-1077 (story-high boxes in buildings, whole columns outside) |
| 2026-11-30 quest port: "`{% %}` blocks aren't allowed inside `<text>`" (1257) | superseded the same day (1305-1310) |
| 2026-11-30 language follow-ups: "no `static when`", "from outside through an instance, not through the type name" (1299-1300) | superseded by the static follow-ups (1316-1319) |
| 2026-11-29 forwarding: "spread onto **one** element", "`rest`'s type is the target element's own params" (1000-1005) | superseded by the follow-up (1008-1011) |
| 2026-11-29 layout questions: "the user is unsure whether the `at` system pays off" (991-992) | the named spots are applied and used everywhere; drop the doubt or keep as history |
| Unsorted order: 2026-11-28 follow-ups after 2026-11-29 entries (954); 2026-12-01 "randomness per event" before 2026-11-30 "reactive sources" (1367-1373); 2026-12-01 `health` after 2026-12-02 (1447-1451) | sort by date in design.md |
| "Still open" 1-5 (964-972) | 1 (failure and death): open (BACKLOG); 2 (primitive set): settled in practice by std; 3 (fog): open; 4 (scale): open guidance; 5: research list |

---

## 2. Module notes

**Tests read the docs: change them in the same commit as the docs.** `src/check/layout_table_tests.rs:8-9` reads the
default-layout tables with `include_str!` from `docs/LANGUAGE.md` (header `| Layout | Places children... | Default for |`) and
`docs/LAYOUT.md` (header `| Element (its default layout) or layout | Layout |`). `src/check/places.rs:600-604` reads
`docs/SCRIPT.md` and asserts it holds the sink table's rows. Moving those tables to `reference.md` (or removing LANGUAGE.md) breaks
the build until the tests follow.

### GRAMMAR.md

**To the reference.** Lexical rules (comments; reserved keywords and where they count, `.on`; markup names free; template words
only in `{% %}`; numbers, ranges `1..5`; durations `h m s t`, largest first, each once, decimals only last, whole ticks; `7x7`; `#id`;
strings, escapes `\n \{ \} \" \\`, adjacent join; `r"..."`). Declarations: `..rest` last and only on components; member order `pub`,
`static`, policy; `static` on state/let/fn/on/when, no `static for`, no `pub static when`; `changes` contextual. Types: `|`, postfix
`?`, `ref` binds to one name, `T??` = `T?`. Markup grammar; bare attribute is `true`; pick weight 1..1 000 000; `<pick>` is an error;
the closing tag repeats the full name; `{..rest}` only among attributes. Statements; `parallel`/`cutscene`/`choose` need `{`;
`;` optional in a `choose` option. **The precedence table**, non-chaining levels, `<` starts an element at the start of an operand,
`if` as a value needs `else`, positional before named arguments, `??` right-associative. One markup root right after `{`.

**Obsolete or contradicting.**
- Choice 12 (287) "units are only `s` and `t`": contradicts its own Lexical section (30) and `src/syntax/lexer.rs:94` (`h m s t`).
- Choice 9 (281) "the examples don't use `wait until`": `examples/gallery/scripts.rml:855` does.
- "Notes for the type checker" (295-336): pre-checker advice, all settled (lookup order: CHECKER "Names"; interpolation rejected:
  CHECKER "String literals"); "`emit`'s argument types come from the matching `on` handlers" (327) is backwards: handlers take a prefix
  of what every `emit` sends (CHECKER "Events"). Drop the section.
- Error recovery member starts (93-94, 247) omit `static`, `when`, `on e(` (`src/syntax/parser/mod.rs:316-342`).
- "`x is T` sits with the comparisons" (228): `src/syntax/parser/expr.rs:81` tests `is` only after the first unary/postfix operand, so
  `a + b is T` doesn't parse. The reference should say: the left side of `is` is a postfix expression.
- Code comment `src/syntax/parser/stmt.rs:5-6` says `parallel`/`cutscene`/`choose` are keywords only before `{`; GRAMMAR (189) and
  the lexer reserve them always. The comment is stale.

**Said twice.** Keywords (GRAMMAR, LANGUAGE §2: LANGUAGE's copy is the wrong one); strings (GRAMMAR, LANGUAGE §2, EXPANSION
"Templating" + Q6); durations (GRAMMAR, LANGUAGE §3, CHECKER Q20); pick (GRAMMAR, LANGUAGE §4, EXPANSION); `..rest` (GRAMMAR,
LANGUAGE §5, CHECKER, EXPANSION); colons (GRAMMAR Choice 1, LANGUAGE §7); optionals, styled text, `x is T`, policies, `static`,
fixed attributes (GRAMMAR, LANGUAGE, CHECKER); the precedence table also in `src/syntax/parser/expr.rs`'s module doc (consistent).

### CHECKER.md

**To the reference.** Nearly all of "What it does": scopes and imports (own, then imports, then prelude; ambiguity only on use);
tags by expected type, prefixes, `-> Kind`; kinds and parents; where landforms go; `<group>` transparency; content model and slots
(in `{% if %}`/`{% pick %}`, given twice, `<group slot>` for loops); records and `T.all`; public members and `#id.name` order;
blueprints and refs; `x is T`; `join`; `for` members; styled text rules; static members; runtime values in fixed places (the rule,
not the internals); reactive sources and purity; `when`/`when changes` value types; `error`/`warning`; attribute resolution order;
`length`; placements; `layout=` per native; forwarding; events and handler shapes (the element param must fit every firer); block
state; `share`; `#id` uniqueness, visibility, ids on element values, placements counted by the busiest branch, ids per world;
policies; leniency and the near-miss rule; optional values (including "Until a side effect", "`player` may be none"); numbers;
string literals and item names; `place`; unread params (the lint); "Not checked yet" as limits. Decided open questions 1-4, 6, 7, 9,
11, 13, 19-21 are rules (their history to design).

**Obsolete or contradicting.**
- Prelude (13-15) native element list: misses `turn road_bed verge spawn building wing roof stilts` and every landform
  (`prelude.rml:162-293`). Enum list (12-13): misses `Edge Cave Roof Outline Stairs Enclosure Color Wood Walls Windows Align Corner
  TurnDir Snap RoadKind RoadSide Blocked` (`prelude.rml:67-99`).
- Landforms (38-39): an area holds `[Region | Building | Prop | Entity | Turn]` (`prelude.rml:169`); the doc omits `Turn`.
- "Not checked yet" (547) "`box` in a handler": now a feature (`src/check/expr.rs:2286-2298`, `NameRef::BuildBox`). `player` in a
  `build` still looks unchecked (no check found in `src/check/`).
- "Not checked yet" (548) "limits of reactive attributes": checked later, by other stages (`src/build.rs:54` 16, `src/switches.rs:78`
  64, `src/reactive.rs:184,544` 16, `src/swaps.rs:29,33`), observability by `check::sources`. Reword.
- Open Q3 (577-580) journal pages under placeholder parents: obsolete; `ruined_chapel`, `tunnel_mouth` are defined
  (`examples/lamplighter/lib/lamplight.rml:323,504`), pages are in `<pickup>`s.
- Open Q15 (623-627) "`light`, `time`, `edge` stay placeholders": `edge` is declared (`prelude.rml:119`), as are `roughness road.* cave
  lintel stone_mix`. The placeholders now are `broken cobwebs flowers half_buried light time trees weather`
  (`tests/check_examples.rs:12-21`).
- Open Q16 (628-629) `water={0.45}` vs `water="sea"`: obsolete (`edge="sea"`; `<lake water>` is a bool).
- Unread params (537) example "`locked` isn't implemented yet": it is; `src/check/not_yet.rs:23-28` holds only `block.loot`.
- Leniency (373-374) near-miss distances: `src/check/suggest.rs:37-43` also never suggests for names of 2 characters or fewer.
- `player` may be none (457-464): omits `join` among events with a player (`src/check/flow.rs:43`); lists `started`/`done` beside
  `spawn`/`tick` as built-ins, but they are std's custom events (custom-event rule, `flow.rs:57-59`).
- Scopes (18-21) omit that `std/` paths go to the std folder (`src/syntax/loader.rs:120-127`) and that `std/roads.rml` is part of
  every program (`src/check/mod.rs:386-391`, `loader.rs:106`).
- Open questions 1-4, 6, 7, 9-11, 13, 14, 19-21 are decided: not open. Only 12, 17, 18 are notes; 16 is obsolete.

**Said twice / soft contradictions.**
- Id types: CHECKER Q14 lists `EffectType`, `Biome`, `Event`; LANGUAGE §3 doesn't (LANGUAGE is wrong).
- Implicit conversions: LANGUAGE §3 (163) "string literals and int to real are the only ones"; the checker also has
  `Conversion::AbsentFalse` (`bool?` as a condition, `src/check/mod.rs:366-368`) and bare item names.
- Forwarding: LANGUAGE §5 (387) "an unknown attribute at a use must be a forwarded param" (an error); CHECKER (285-287): one that is
  no near-miss stays a placeholder property (a warning). The code follows CHECKER.
- Everything listed under "To the reference" is also in LANGUAGE §3-§11 and often in EXPANSION (records, blueprints, errors from
  library code, `let` members, `place`, item `count` Q7, placeholder vs typo Q8 / EXPANSION Q5).

### EXPANSION.md

**To the reference.** Param binding order (attributes, slots, children, defaults; defaults see earlier params and the instance's
properties; `children: text` eager); attribute/slot sugar for element-typed native params, a runtime choice becomes a switch, any
other runtime element is an error; forwarded values evaluated once per use; blueprints at compile time (templating decided in the
writer's scope, picks redrawn when placed again, 100 000 elements per markup value, `x is T` static, what a `build` reaches, `T.all`
and `x.children` runtime-only outside builds); `place` gives a ref, a left-out one reads as none; numbers (32-bit wrapping, two
decimals, `/` floors, `%` takes the divisor's sign, division by zero an error when known else the left operand); which draws are
bagged; properties (order, lexical per component); templating; what is runtime, which user functions run at compile time,
`for`/`style`/`layout` must be compile time; guards (limits); where library errors are reported.

**Obsolete or contradicting.**
- `kind` (30-31) "`Native` (`map`, `area`, `room`, `group`, `quest`...)": `quest` is std (`std/quests.rml:22`); `Kind::Component`
  also has `attachment` and `roads` flags (`src/expand/mod.rs:112-121`).
- `rmlc explain` samples (396-398, 416-417) show `<village>` as a placeholder and `<quest>`/`<step>` as native: all std now.
  Regenerate.
- Reactivity (207-208) compile-time natives list misses `stairs slab wall_of log_of leaves_of dyed error warning`
  (`src/check/compile_time.rs:14-29`).
- Q9 (515-521) "`real * real` exact in 64 bits, unverified": superseded by "Numbers" (158: 128 bits, verified).
- Q11 (540) "nothing checks that yet": superseded by `check::sources` and the variant caps.
- All 13 open questions are decided (428-429 says so): move to design.
- Header usage (3) omits `--depth --find --outline --out --summary` (documented later, 402-424; match `src/main.rs:66-90`).

**Said twice.** Randomness (EXPANSION, LANGUAGE §3, CLAUDE.md rule 5, ARCHITECTURE); **contradiction**: LANGUAGE §4 (244-245)
"pick seeded by tree path" vs EXPANSION (313-324: identity is the expression's place in the source); LANGUAGE §8 (478) "everything
is seeded by tree path" holds for layout only. Properties (EXPANSION + Q1/Q2, LANGUAGE §6); pick, text joining, forwarding, records,
blueprints, numbers (EXPANSION, LANGUAGE, CHECKER, GRAMMAR); `explain` options (EXPANSION, CLAUDE.md, `main.rs` help).

### ARCHITECTURE.md

**To the reference.** Nothing (38-40 restates determinism).

**Obsolete or contradicting.**
- Modules table misses `zip` (`src/zip.rs`), and many submodules go unnamed: `check::{block_state fields flow not_yet rest suggest
  text types unread}`, `expand::{elements places reads}`, `layout::{canvas crossing frame unread width}`, `terrain::{cave dig grid
  streets}`, `version::{climate commands families loot moving structure text_style texture_colors}`, `syntax::{rich loader}`.
- `check` row: `policy` also errors on missing policies and on exclusive/queued self-calls (`src/check/policy.rs:5-9`).
- `render` row (71) colours "hand-made, plus family rules": wrong; generated by `rmlc gen-colors` (`src/version/texture_colors.rs`,
  `data/26.3/block_colors.txt`). RENDER.md is right.
- Pipeline (28-29) realize "reactive variants and diffs later" and (16) "one variant for now": obsolete (`src/swaps.rs:1-12`,
  `src/realize.rs:37,360`); the `switches` stage (`src/compile.rs:700`) and the `overlay` layout (18) are missing.
- Testing (87-90) "the lamplighter builds, mostly as placeholder markers": contradicts `tests/build_examples.rs:145,165` (no
  placeholder markers left). Omits `tests/gallery.rs`, `tests/examples_parse.rs`, the village, `check_examples.rs`'s not-yet warnings.
- Pipeline order (script compile before realize) matches `src/compile.rs:704-708`; LANGUAGE §13 has it the other way (stale).

**Said twice.** Pipeline (ARCHITECTURE, LANGUAGE §13, `src/lib.rs` header); each module row restates its module note; the testing list
(ARCHITECTURE, CLAUDE.md, COVERAGE).

### RENDER.md

**To the reference.** Nothing; `rmlc render` usage → conventions (how to look at a map).
**Checked:** file names, APIs, the 64 Mpixel cap (`src/render/oblique.rs:27`) match. Gap: `--look`/`--cut` do nothing with
`--demo` (`src/main.rs:406-407`). ARCHITECTURE's `render` row contradicts it (colours); LANGUAGE §13 "a 3D view per site" is stale.

### COVERAGE.md

**To the reference.** Nothing. "A new exhibit" is a repo convention (it and CLAUDE.md's gallery paragraph say the same).
**Stale (a dated snapshot):** "16 maps" (21) is now 19; `main.rs` "259 lines" (107) is 482. `scripts/coverage.sh` subcommands match;
CLAUDE.md's command list omits `clean` and lists `coverage.sh` twice. Every function named under "Looks dead" etc. still exists.

### LAYOUT.md

**To the reference.** `build` scripts (36-62: the frame, 0,0,0 bottom centre, front at -z; statements; caps: 10 000 iterations per loop,
1 000 000 statements, 200 000 blocks, coordinates within ±256, `src/expand/interp.rs:55-63`); reactive builds (67-76: bool/enum, 16
combinations, footprint the union, draw check); the layout table (87-106) and "others pack in rows" (108); "An area" (113-135);
"Spare length" (137-156); "The road's width" (158-204); "Road styles" (206-311); "Decks" (313-368); skirts and access roads (370-392);
side paths (394-418); turns (420-473, the 10-block gap); the spawn (487-495); late placement limits (12 rounds, 20 000 elements, 2 000
`place` calls per build, `src/late/mod.rs:52-54`, `src/expand/late.rs:31`; an attachment can't place, `expand/late.rs:140`);
overlay and the fixed space (566-579); facing (581-611); named spots (613-676); placement attributes nothing reads (688-697);
reactive footprints (699-713); limits (827-838); open questions 6 and 7.

**Obsolete or contradicting.**
- Version labels "v0" (1, 78, 713, 822): stale.
- 20-34 "the reactive stage doesn't exist yet; everything after expansion sees one variant": obsolete (`src/build.rs:9-36`,
  `src/realize.rs:15-22`, swaps, switches). `src/reactive.rs:1-19`'s module comment is stale too.
- 47 "`box.size` needs `stretch` (an error says so)": no `stretch` exists. In a plain build `box.size` is 1x1
  (`src/expand/eval.rs:855-863`, `interp.rs:407-415`); in a positioned build it is the room; at a mark, the mark's size. The note at
  `interp.rs:685` is stale. Same claim in LANGUAGE §8.
- 53-54 "calls to the component's own functions are an error in a build": wrong; builds call them (`interp.rs:6-8`, depth 32,
  `interp.rs:59`).
- 45-48 Box API lists only `set clear mark`: incomplete (prelude 419-453).
- 72 "any other runtime value is an error": misses the `when … changes` exception (`src/build.rs:23-27`).
- 105 (table) and 839 "spawners are markers": a spawner is `Thing::Zone` (`src/layout/mod.rs:743-751`) with a runtime
  (`src/script/spawners.rs`); the doc comment on `Thing::Marker` (`layout/mod.rs:99-100`) is stale too.
- 685 "no example component has both markup and build; most sit in placeholders": stale (`spawn_point`, `wrecked_cart`, std
  `counter square plaza fenced`).
- 732 `FlatGround` "gravel roads": roads are drawn by road designs (`src/layout/ground.rs:122-140`).
- 748 biome "filled over its footprint": only on flat ground (`src/realize.rs:309`); on terrain per 4x4 cell, blended.
- 758 "`ai={false}` (no AI, invulnerable)": wrong; `invulnerable` is separate (`src/realize.rs:1445-1449`).
- 764-766 "one load function; handlers aren't compiled yet": obsolete.
- 775 "two areas 10 blocks apart": contradicts 89 and `src/layout/route.rs:53` (12 to 24). 781 "about a hundred markers": stale.
- 824 "nothing stands along a village's streets": contradicts 307, `std/roads.rml:17,230`, `src/roads.rs:437`.
- 834 "only boolean reads are tried both ways": enums too (68, `src/build.rs:13`).
- 5 "LANGUAGE.md §8 is the design; the design wins": risky now that §8 is stale. LANGUAGE §8 (613) "the road's height follows the
  landforms beside it": since terrain v7/v8 only a landform the road **crosses** sets it (`src/terrain/profile.rs:3-8`); §8's "without
  invisible walls" contradicts the barriers.
- Prelude/std comments also stale: `prelude.rml:260-262` ("the road beside a hill ... runs at its top"); `prelude.rml:463-464`
  ("streets have none" stretches: they have, `src/roads.rs:426-447`); `std/landforms.rml:2-3` lists natives without `shallows`;
  `std/buildings.rml:63` "(With the `??` operator ...)" (it exists).
- Open questions 2, 3, 4, 5, 9, 10 are decided and implemented (design log); 1 is open.

**Said in more than one place.** Default-layout table (LAYOUT, LANGUAGE §8: both test-read); road width (LAYOUT, LANGUAGE §8, TERRAIN
"Its width" 778-802, prelude 120-125); road styles (LAYOUT, LANGUAGE §8, TERRAIN 270, prelude); skirts/access roads (LAYOUT, TERRAIN
v7 103-124, 252-260); landform layout (LAYOUT 734-737, TERRAIN 250-260); side paths (LAYOUT, TERRAIN "Underground", LANGUAGE §8);
turns (LAYOUT, LANGUAGE §8, TERRAIN "The route", prelude 170-175; the 10-block gap also TERRAIN); late placement (LANGUAGE §8, LAYOUT,
prelude 362-370, TERRAIN "Ground contact"); building ground contact (LAYOUT 739-742, TERRAIN, STRUCTURES); facing and spots (LAYOUT,
LANGUAGE §8); attachment marks aren't spots (LAYOUT 623-625, STRUCTURES 276-280); contents-group defaults (LAYOUT table, Q6,
STRUCTURES 398-400); overlay (LAYOUT, LANGUAGE, STRUCTURES `fenced`, prelude); cluster (LAYOUT, STRUCTURES, LANGUAGE); reactive
footprints (LAYOUT x2, LANGUAGE §8, TERRAIN v8); spawn (LAYOUT x2, LANGUAGE §8); decks (LAYOUT, TERRAIN "Marshes"); grid-snapped
turns (LAYOUT 831-832, TERRAIN 847-849).

### TERRAIN.md

**To the reference.** "In the language" (220-272): landforms are `Landform: Region` containers and where they go; heights in blocks
above y 62 except a hill's `rise` and a mountain's `height` from the land round it; the native table with defaults (`hill rise=10`,
`mountain height=40`, `sea_stack height=20`, `lake depth=3 water`, `marsh level=1 wet=0.75`, `shore sea=right`, `ridge height=30
toward=left`, `river width=5 depth=2`, `shallows depth=1`); how each is laid out; std's `islet pool beach causeway`; ambience `biome`,
`roughness` (0.3), `edge` (forest/cliffs/sea, default forest), palette roles for bridges. `<area underground>` (382-403). Author-facing
ground contact (buildings dig in, footings, `box.pave` eased, `<stilts>`, props levelled, `at="slope"`). Water facts (marsh `wet`,
decks, shallows). Limits (825-857).

**Obsolete or contradicting.**
- Title "(v8)" vs "Limits (v1)" (825); the v2-v8 changelog (9-208) is history → design.
- "How it works" §2 (291-292) "a plateau, peak or pillar *beside* the road is a hard requirement; the road runs at its top":
  contradicts v7/v8 (91-97, 157-160) and `src/terrain/profile.rs:3-11,330` (only a crossed landform is hard). "Locality" (818) repeats it.
- Limits 842 "rivers always cross north-south": contradicts 847 and `src/terrain/features.rs:774-788` (square to the road).
- "Its width" 801-802 "bed and paving are always equal": with a border the bed is width+2 (`std/roads.rml:66`), a `<verge>` widens it;
  LAYOUT 176 is right.
- Limits 854-855 "the `trees` property is ignored": no `trees` property exists (an undeclared placeholder).
- 5 "decided answers in docs/proposals/terrain.md": that proposal's status still says "for discussion".
- Open questions 2-5 answered (design); 1 (`edge` naming) and 6 (locality) open.

**Said twice (within the file and with others).** Sea-stack bridge (157-175, 735-765); underground (v4-v8 bullets, 380-473); building
digging (78-81, 502-518); prop foot (189-197, 532-546); marsh spread (137-154, 339-341); streets and lanes heights (TERRAIN 552-559,
STRUCTURES 431-432, LAYOUT); `box.footing`/`box.pave` contact (TERRAIN 522-529, STRUCTURES 498-499, 262-274); landform list (TERRAIN,
LANGUAGE §8 without `shallows`, prelude, `std/landforms.rml`); `edge`/`roughness` (TERRAIN, LANGUAGE §8, prelude 116-119).

### STRUCTURES.md

**To the reference.** "The standard library" (28-92: components, params, slots, attachments, rooms, places, trees, palette roles with
`palette.cloth`, `palette.gate`; better generated by `rmlc api`); "Writing a building component" (94-152: `<building floor roof wing
stilts>` and every attribute: `shape`, `story` 4, `stairs`, `walls`, `windows`, `sign`, roof `kind`/`overhang` 0-2, `below`,
`open_sides`, `jetty`, room `door`/`weight`; `lintel`, `stone_mix`; foundations); wings table; attachments (176-283: `build(box,
shell)`, `shell.marks/mark/claim`, `box.at(mark)`, mark members, scoping, "first wins", "the shell wins", runtime limits, mark table
235-246) → `rmlc api` part 2; functions for blocks (285-294); `room` layout spots and order (381-389); paved places (391-400); the
cluster's `walls`, gate at `road_entry`/`road_exit`; the Box helper table (489-503) and "At runtime" (505-512); limits (574-603).

**Obsolete or contradicting.**
- 231-233 "with the `??` operator (optional values, in progress)": done; std uses it (`std/buildings.rml:64`, `std/roads.rml:60,170,268,
  279`). The chimney fallback text is out of date.
- 40 `house` row misses `jetty` (`std/buildings.rml:296`, `jetty: bool = chance(0.4)`).
- 79-88 places list misses `lamppost(height, light)` (`std/places.rml:107`), `bench(length)` params.
- `std/roads.rml` (`along road boardwalk simple_road`) is not in the std list; only LAYOUT documents it, with some params missing
  (`<along>` `offset room blocked`; `<road>` `surface step path_mix lane_border rail`). `road.every`'s default 16 (`prelude.rml:135`)
  is stated nowhere.
- 595 "`count` on a vanilla block in a room places one block": stale; blocks have no `count` (`prelude.rml:296-303`).
- 600-601 "underground areas are laid on the surface": stale (`src/terrain/cave.rs`, TERRAIN "Underground").
- 363: a broken sentence fragment in stairs step 6.
- 500 Box table "the build's own box: 1 x 1, 4, false": incomplete (a positioned build's `box.size` is its room); the table omits
  `box.mark`, `box.clear`, `box.floor/side/toward_front`, `box.at(spot)`.
- Title "(v2)", "Limits (v2)": the text reaches v6 (529-530).
- Open Q2, Q3 decided (design); Q1 (`walls` on `<area>`) open.

**Said twice.** See LAYOUT; also STRUCTURES 398-400 = LAYOUT Q6; "Functions for blocks" 285-294 = prelude 336-346; the stilts/footing
through water rule three times in STRUCTURES (149-152, 262-266, 455-456) and TERRAIN 563-564.

### SCRIPT.md: the language semantics an author needs (only these; the doc is being rewritten)

To the reference, from SCRIPT.md (today's behaviour unless marked; **[new]** where script-ir changes it):
- **State** (78-85): runtime state is `int`, `real`, `bool`, enum; set on first load only (`/reload` keeps it); `text`, list and optional
  state are unsupported (a warning).
- **Events** (87-155): `start` once per world on the first tick with a player online, as the server (`player` none); `join(first)`;
  custom events resolved at compile time, bubbling through the placer's markup; bindings don't stop bubbling; events *start*
  handlers and don't wait. **[new]** started handlers run in place up to their first wait (script-ir "Rulings").
- **Who `player` is** per event (130-155): clicker, enterer, joiner; attacker if a player for `hurt`/`death`; nobody for `tick`,
  `spawn`, `start`, quest and step events; optional after a wait, in `pub fn`s, custom-event handlers, `when` blocks; `Player`
  params must be given `player`.
- **Optional values at runtime** (157-184): what works (`??`, `== none`, as a condition, `let x: int? = ...`, `n: int?` params);
  text, elements and lists that may be none, optional state, optional results and optional handler params are unsupported.
- **Statements** (186-236): conditions in order; `for` bounds computed once; a loop without a wait runs in one tick (65 536 command
  cap); wait durations known when compiled; a waiting call resumes as its player if online; `fork` doesn't wait;
  `parallel` branch changes are lost (a warning); dialogue timing and the 32-block radius; recursion of non-waiting functions
  unsupported. **[new]**: recursion allowed with a policy; strict left-to-right order; short-circuit.
- **Policies** (285-298): exact meaning of the four words for a caller that waits. **[new]** `queued` runs before the ender's
  caller goes on; `restarting` stops the old call at once.
- **Reactive** (311-513, 596-822): which places follow the state (blocks, entities, re-applied values, display-time text) and which
  are errors; build variants only over bool and enum reads (cap 16, `src/build.rs:54`), an int read is an error unless a
  `when x changes` block writes the box; the draw check; swap budgets; containers update per element.
- **`box` at runtime** (514-595): `box.set/fill/clear` in handlers, coordinates may be runtime, the block must be known.
- **Reactive sources** (823-913): what a reactive value may read; `player.holds` and a non-player's `room` can't be watched.
- **Entities** (1022-1183): which entities a script can name (one-entity elements anywhere; spawner/`spawn_near` mobs only in
  their own handlers); `hurt`/`death` are polled every 5 ticks (several hits between polls are one `hurt`); methods
  (`teleport_to` lands inside a building, `walk_to` teleports with a warning, `look_at`, `show_name` constant text, `wake`).
- **Spawners, timers** (1184-1283): `respawn`, `leash`, `trigger`, `radius`; `tick={...}` periods.
- **Locked containers, doors, trades** (1345-1415).
- **Numbers and random choices** (1416-1446): runtime arithmetic equals compile time; runtime `|` of numbers and text works, of
  anything else is a warning. **Contradiction inside SCRIPT.md**: the "Not supported yet" list at 1806-1808 still names
  "runtime `|` choices", which "Random choices" (1434-1446) and the code (`src/script/lower.rs:470-525`) support.
- **Text** (1447-1501): where styled text shows; runtime numbers in fixed places are errors.
- **Items** (1502-1717): `has/count/take/holds` by type, `give` by type, element or item in the world; per-instance usable items;
  bound items and their limits; watching inventories (checked the tick after a change).
- **Pickups** (1718-1749).
- **Built-ins** (1750-1814): what works (`say`, `tell`, `actionbar`, `title`, `sound`, `particles` with shapes and limits,
  `checkpoint`, `command`, `chance`, `party.random()`), and the "not supported yet" list (`cutscene`, `fade_out/in`,
  `lock_doors` on a runtime room, `swing`, text params, lists, text state).
- **`when` blocks** (1815-1875): on load, `changes`, in `for` members.
- **Records at runtime** (1876-1892): `for` over `T.all` and `x.children` is unrolled; other runtime `for` over lists unsupported.
- **Quests** (1893-1940): belongs to the std API (`rmlc api`), not the reference.
- **Choices** (1941-1987): chooser only, conditions, no timeout, nothing chosen when the chooser leaves or starts another one;
  plain-text labels. **[new]**: re-shown inside a lock; anyone shown may answer; `player` = who answered; echoed answer.
- **Debug build** (1988-2050): `rmlc build --debug` → conventions (how to play-test).
- **Open questions** (2700-): not audited (being rewritten).

---

## 3. `docs/proposals/`

| File | Status | Evidence | Result documented in |
|---|---|---|---|
| attachments-vs-builds.md | **done**; header "Awaiting the user's decisions" stale | `build::build_job` shared (`src/build.rs:341`); pave follows the ground, a mark warns (`src/layout/marks.rs:88`), footings, runtime `box.at(mark)` | STRUCTURES "Attachments" |
| blueprints-and-refs.md | **done**, except `take(T)` | `place` returns `ref Element` (`prelude.rml:371`); no `take(T)` (only `Party.take`/`Player.take`) | CHECKER "Blueprints and refs", LANGUAGE §4; `take(T)` nowhere |
| build-order-and-roads.md | **superseded** (status still "under discussion") | replaced by late-placement rev 4 and road-styles; §6 hubs/road graph in BACKLOG | LAYOUT "Late placement", "Road styles"; LANGUAGE §8 |
| build-order-and-roads-redteam.md | **superseded** (review input) | folded into the above | same |
| index-audit.md | **superseded/done** (input); "Awaiting sign-off" stale | a splice instead of `add()` per index (`src/late/mod.rs:17-18`, `src/reactive.rs:204`) | LAYOUT "Late placement" |
| kind-subtyping-audit.md | **done** | `Area: Region`, `Landform: Region` (`prelude.rml:18-36`) | CHECKER "Kinds", TERRAIN "In the language" |
| late-placement-audit.md, -3, -4 | **done** (inputs) | `src/late/`, kept blueprints in `src/expand/late.rs` | LAYOUT "Late placement" |
| late-placement.md | **§1-8 done, §9-10 superseded** by road-styles; status "tentatively accepted" stale | `MAX_ROUNDS` 12, `MAX_LATE` 20 000 (`src/late/mod.rs`), `MAX_PLACES` (`src/expand/late.rs:31`) | LANGUAGE §8 "Placing from a build"; LAYOUT "Late placement" |
| moving-things-audit.md | **open** (input to pictures.md) | nothing built; BACKLOG.md:87 cites it | nowhere else |
| parallel-implementations-audit.md | **partly done**; "Awaiting sign-off" | #1, #2, #4, #8, #9 done; #3, #5-7, #10-21 pending | nowhere (no BACKLOG entry) |
| pictures.md | **accepted, pending** | no `<picture>` in prelude, std or `src/` | nowhere |
| quests-in-std.md | **done** | `std/quests.rml` | SCRIPT "Quests"; LANGUAGE log 2026-11-29/30 |
| road-styles.md | **accepted; steps 1-5 done, step 6 pending** (road trees: branches as full areas, land following them) | `std/roads.rml`, `src/roads.rs`; side paths still cells (LAYOUT 303) | LAYOUT "The road's width", "Road styles", "Decks"; STRUCTURES "`cluster`"; TERRAIN "Its width" |
| structures.md (rev 2) | **done** (its Q1, `walls` on `<area>`, open) | `src/layout/building.rs`, `src/structure/`, std buildings | STRUCTURES.md |
| terrain.md | **done (v1-v8)**; status "for discussion" stale; open: locality, `<scenery>`, `cliffs` naming | `src/terrain/` | TERRAIN.md |
| script-ir.md | **accepted, in progress** (another agent) | `src/reference/` exists (the reference interpreter) | its "Decisions" and "Rulings" are documented only there; audited against in §1 above |
| docs-restructure.md | accepted, step 1 = this file | | |

Moving to `proposals/done/`: attachments-vs-builds, blueprints-and-refs (note `take(T)`), build-order-and-roads(+redteam),
index-audit, kind-subtyping-audit, the four late-placement files, quests-in-std, structures, terrain. Stay: moving-things-audit,
parallel-implementations-audit (or file its pending items in BACKLOG and move it), pictures, road-styles (until step 6), script-ir.

---

## 4. The std library and the prelude (input for `rmlc api`)

### Part 1: making maps

**Prelude (no import):**
- Kinds: `Element Map Region Area Landform Building Floor Room Prop Entity Item Drop Trade Lore Page Record Turn Road`.
- Types: `Party Player Effect Vec Size` (`.w .d`); ids `Block ItemType EntityType Sound Particle EffectType Biome`; `int real bool text
  duration`; `Style`, `Event`.
- Enums an author writes: `Side Layout Share Difficulty Rarity SpawnTrigger Edge Cave Roof Outline Stairs Enclosure Color Wood Walls
  Windows Align Corner TurnDir Snap Blocked` (`RoadKind`, `RoadSide`: road properties).
- Placement properties: `side at facing weight`.
- Inherited properties: `wear moss clutter biome roughness edge cave lintel stone_mix`, `road.width road.lanes road.border road.mix
  road.mix_share road.winding road.thing road.every road.side road`, `palette.wall roof post frame stone floor trim glass path`.
- Native elements: `map area turn spawn building wing roof stilts group floor room spawner drop trade pickup lore record page`;
  landforms `hill mountain sea_stack lake marsh shore ridge river shallows`; the vanilla signatures (block, item, entity).
- Script: `party player here`; `chance stairs slab wall_of log_of leaves_of dyed sin cos vec sound particles effect spawn_near command
  error warning`; `Party.*`, `Player.*`, `Entity.*` (`walk_to teleport_to look_at swing wake show_name effect set_max_health health
  alive room`), `Player.room`, `Prop.on/open/lock/unlock`, `Room/Floor/Building.lock_doors/unlock_doors`, `Room.random_edge`,
  `Element.children`, `List.len`.

**std (import each file):**
- `std/quests.rml`: `quest` (`title main active`; `start advance complete abandon`; `started completed running`; events `started
  progress done abandoned`), `step` (`done`, text child; `active completed`; event `completed`), `reward` (`share`).
- `std/places.rml`: `village square plaza well bench lamppost signpost milestone notice_board notice gate fence_line plaque tree
  thicket patch fenced`; enums `PlazaShape TreeShape`; property `palette.gate`.
- `std/buildings.rml`: `house farmhouse cottage smithy tavern tower stilt_hut chapel`, and the attachments as decoration
  (`window_sill door_hood chimney woodshed dormer pentice balcony gallery`), placed as children of a building.
- `std/rooms.rml`: furniture `bed table chair shelf counter desk hearth forge anvil_stand candle_cluster pews altar pedestal`; rooms
  `bedroom storeroom study living_room kitchen workroom forge_room common_room nave`; property `palette.cloth`.
- `std/landforms.rml`: `islet pool beach causeway`.
- `std/roads.rml`: `road`, `along`, `boardwalk` (as values of `road`).

### Part 2: writing one's own components

- Prelude: `Box` (`set clear mark size fill wall roof door window sign footing pave at height round floor side toward_front`),
  `Shell` (`marks mark claim`), `Mark` (`size height round floor side toward_front beside`), `Ground.height`, `Roads`
  (`cells stretches`), `Stretch` (`kind start end at`), `Spot` (`kind out side edge half bridge deck water under clear distance`),
  `place`, `RoadKind RoadSide Blocked`, natives `road_bed` and `verge`.
- std internals that are `pub` only because another std component reads them: `along`'s `things step phase on_left on_right on_lanes
  in_turn column keep taken` (read by `road`'s build), `step`'s `text ready begin stop forget finish` and `quest`'s `show is_main`
  (read by `quest`, `quest_journal`), `causeway_bed`'s `w e` and `causeway_bed` itself (used by `causeway`), `simple_road` (the
  default `road`), `quest_journal` (given automatically). They should be marked so `rmlc api` can sort them (a doc-comment tag or a
  naming rule; there is none today).
- Test-only: `Sim`, `SimPlayer`, `sim`, `assert` (and `Camera`/`camera`, which nothing compiles): mark as not usable yet.

### Doc comments missing or wrong

- `std/quests.rml:1-2` points to "docs/LANGUAGE.md §9 'Quests'": there is no such section (quests are in §5 "Records" and SCRIPT.md
  "Quests").
- `std/quests.rml:97-99` `quest.hint(line)` is an empty function kept so calls check; the Lamplighter calls it
  (`examples/lamplighter/areas/emberwick.rml:166`). An author reading the API would expect it to work: hide it or say so in the API.
- `std/quests.rml:161` cites docs/SCRIPT.md "Using items": a table row and a bold paragraph exist (SCRIPT.md:34, 1593), no section.
- `std/places.rml:4,21,50,337` say "anchored"; the `anchor` layout was renamed `room` (decision 2026-11-30).
- `std/roads.rml:9` "This file is part of every map. Import it to write its components": true (the prelude imports it,
  `prelude.rml:8`), but imports aren't re-exported, so `road={<boardwalk/>}` needs the import (`examples/lamplighter/areas/
  mirefen.rml:7`); the comment could say that plainly.
- `prelude.rml:110-111`: "Named in LANGUAGE.md §6 ... (The others it mentions, `light` and `time`, have no designed value set
  yet.)": accurate, but it points at a doc that will go; `rmlc api` needs comments that stand alone.
- `prelude.rml:362` refers to "docs/LANGUAGE.md §8, 'Placing from a build'"; `prelude.rml:250` to "docs/LANGUAGE.md §5,
  'Records'": both will dangle once LANGUAGE.md goes.
- `prelude.rml:4-5`: "Anything the examples use that isn't here is a placeholder (a warning, accepting anything) until the standard
  library defines it" — still the behaviour (probe), worth a line in the reference.
- No doc comment on: `Party.say title fade_out fade_in checkpoint has count`, `Player.actionbar has count`, `Entity.walk_to teleport_to
  look_at swing wake show_name effect health alive room`, `Room.random_edge`, the `lock_doors` family, `List.len`, `Camera.*`,
  `command`, `assert`, `sound`, `spawn_near`, `effect`, `chance`, `Sim*`; and the enums `Difficulty Rarity SpawnTrigger Share`. The
  entity attributes (`dormant`, `sitting`, `bossbar`, `profession`, `variant`, `burns_in_daylight`, `tick`) and item attributes
  (`stack`, `glint`, `rarity`, `title`, `author`) have none either. `rmlc api` will show these bare; they need a line each.
- `prelude.rml:527` `Entity.room: ref Room` is not optional, while `Player.room: ref Room?` is (none outside every room); an
  entity outside every room has the same problem. Check or comment.
- `std/rooms.rml:185-186` "Each takes the room's `weight`" — `weight` is a placement property every element accepts
  (`prelude.rml:107`); why rooms redeclare it as a param is unexplained (see §6 above).

---

## 5. Conventions found (lamplighter, tiny, village, std)

**Project layout** (lamplighter):
- `map.rml` is the root: imports, then **one component whose root is `<map>`**, named after the map (`last_lamplighter`,
  `tiny_hollow`, `village_map`). The compiler takes "the one component in the root file whose kind is `Map`"
  (`src/expand/mod.rs:449`; "more than one map component" is an error, `src/expand/markup.rs:292`).
- `lib/` for what several files share: the map's own properties, enums, styles (palettes), items, props
  (`lib/lamplight.rml`); and `lib/quests.rml` for the things many files talk about by `#id` (the main quest), placed once by the map.
- `areas/<name>.rml`: one component per area (root `<area>` or a landform round it), with that area's NPCs, buildings and local
  components in the same file, below it.
- `tests/<topic>.rml`: `test` declarations, importing with `../`.
- tiny and village: one file.

**Imports**: every file imports what it uses (no re-exports), std first, then `lib/`, then areas; a trailing comment says why when
it isn't obvious (`import "../lib/quests.rml";   // the gate and Mira talk about #the_road_dark`). `as` aliases are not used
anywhere outside the gallery.

**Naming**: components, params, state, refs `snake_case`; enums and their types `PascalCase`, variants `snake_case`
(`Ending { beacon, bell }`); an NPC is a component named after them whose root entity has `ref` = the same name (`component mira()
{ <villager ref="mira" ...> }`), so dialogue reads `mira: "...";`. Ids are `snake_case` nouns (`#the_road_dark`, `#biscuit`,
`#pips_house`).

**Idioms** (consistent across the examples and std):
- **An NPC**: `<villager name="..." ai={false} invulnerable on:talk={talk}/>` plus `exclusive fn talk()` with `if` branches on quest
  state (`#biscuit.started`, `#q.step.active`) and `party.has(item)`. A question is a forked `restarting fn offer()` with `choose`
  today; **after the script rewrite it becomes part of the `exclusive fn`** (script-ir "Decisions").
- **A quest**: `<quest id="..." title="...">` with `<step ref="..." done={...}>"text"</step>` and `<reward share="...">`, placed
  inside the NPC who gives it or in `lib/quests.rml` when many files talk about it; driven by `#q.start()`, `#q.advance()`,
  `#q.complete()`; steps read with `#q.step.active`.
- **State that changes the world**: a `state` (often `bool`) in the component, an attribute or a reactive `{% if %}` reading it
  (`<lamp_post lit={lamp_lit}/>`, `{% if #biscuit.started %}<cat .../>{% endif %}`), and a handler assigning it. Not `when` blocks
  for appearance.
- **Items**: an item component rooted in a vanilla item, with `name`, `<lore>`, and `consumable={false}` where the base use would
  break the story (`lib/lamplight.rml:78-118`); `-> Item` when the root is also a block.
- **Palettes**: a `style` per look setting `palette.*`, extended per area (`style fen_stilts extends hollowmere`); areas set `style=`,
  `edge=`, `gloom=`.
- **Props drawn by code**: a `-> Prop` component with `fn build(box: Box)` reading `palette.*` and `wear`, `box.mark` for spots;
  random params as defaults (`height: int = 3~5`).
- **Rooms**: a component rooted in `<room>`, taking `weight` and `..rest`, furniture with `at="wall"`/`"corner"`, children last
  (`std/rooms.rml`, `examples/lamplighter/areas/emberwick.rml:134`).
- **Roads**: `road.*` properties on the map or an area (`road.thing={<road_lamp/>} road.every={26} road.side="alternate"`);
  `road={<boardwalk/>}` over water.
- **Events up and out**: `emit` in the small component, `bubble name;` in each area, `on name { }` in the map.
- **Comments**: each component has a comment saying what it is in the world; dialogue functions get one saying why their policy.

**Written down as "the one way" already**: verbatim strings joined by adjacency; `{% pick %}` instead of random attributes;
`share` on the container; `x ?? d` / `x?` / a check for optionals (the error lists the three); refs through a `ref` on the root for
`children` in code; `place` for late things; a policy word on code that waits (the error lists the four with when to use each).

**Not consistent / to settle for conventions.md**: whether rooms take `weight` as a param (std does) or rely on the placement
property; `concurrent` on helpers (rare in the examples); test files (`examples/lamplighter/tests/`) can't be run, so whether a map
project should have them yet.

---

## 6. Summary

**The worst contradictions**
1. **Script semantics are about to change under the docs**: policies on re-entrant (not only waiting) code, short-circuit `&&`/`||`,
   left-to-right order, starts run in place, `choose` inside a lock re-shown, `player` after `choose`. LANGUAGE §10, SCRIPT.md and
   the examples (`restarting fn offer` + `fork`) all describe the old behaviour. The reference must be written for the new
   compiler and the examples changed with it.
2. **`test` declarations and the simulator** (LANGUAGE §13, `rmlc test`, `sim.*`) read as a working feature; nothing runs them.
3. **§6's list of standard properties** names two that don't exist (`light`, `time`) and misses nine that do; the Lamplighter sets
   four undeclared ones.
4. **`edge`** is "forest or cliffs, never mixed" in two places; `sea` exists and areas mix them.
5. **`stretch`** (§8) doesn't exist.
6. **Nested reactive `{% if %}`s** don't "change only with the outer one" any more (up to 64 variants).
7. **`{% pick %}` "seeded by tree path"**: it uses the shuffle bags.
8. **The decision log** has at least a dozen superseded or wrong entries (concurrency default, dialogue timing, quest sidebar,
   `share="one"` error, `real?` health, trigger regions "not applied"...).
9. **Alias/namespace ambiguity** is caught in expressions but not in markup.
10. **SCRIPT.md contradicts itself** on runtime `|` (supported in "Random choices", "not supported" in "Built-ins").
11. **LAYOUT.md** says a build can't call its component's own functions (it can), that `ai={false}` makes an entity invulnerable (it
    doesn't), that the reactive stage doesn't exist, and that `box.size` needs `stretch`. **TERRAIN.md** still says a landform
    *beside* the road sets its height (only a crossed one does).
12. **The module notes' "open questions" are mostly closed**: CHECKER (all but 3), EXPANSION (all 13), LAYOUT (all but 1), TERRAIN
    (all but 2), STRUCTURES (all but 1). They belong in design.md's log.

**Mechanical traps for the rewrite**: `src/check/layout_table_tests.rs:8-9` (`include_str!` of LANGUAGE.md and LAYOUT.md tables) and
`src/check/places.rs:600-604` (reads SCRIPT.md's sink table) must move with the tables. Code comments citing "LANGUAGE.md §N"
(`prelude.rml:110,250,362`, `std/quests.rml:1`, `src/check/places.rs:2`, `src/syntax/lexer.rs:45` ...) will dangle when it goes.

**What a reference must cover that no doc covers today (or only in passing)**
- The full type list (`EffectType`, `Biome`, `Vec`, `Effect`, `Style`, `Event`, the opaque script types) and kind list.
- **Runtime limits in one place**: state types, text params, lists, recursion, optional state/results, constant wait durations,
  constant volumes/counts in commands, labels with runtime values; and what happens (a warning and the statement left out).
- How a map project starts: the root file, the `<map>` component, what `std/` holds and that each file imports it.
- That a component may declare a placement name as a param (`weight`, attachments' `at`) and what it means.
- The members of build components besides `build(box)`: `build(box, shell)` for attachments, `build(box, roads)` for road designs.
- Who `player` is per event, in one table (today spread over LANGUAGE §10, SCRIPT.md "Events", "Entities").
- Ordering guarantees (script-ir "Rulings"): starts in place, `when` order, same-tick calls unordered.
- Undefined names are placeholders (a warning) — the leniency rule, which authors meet constantly.
- Dialogue reading time and radius; `hurt` polling granularity (several hits between polls are one `hurt`).
- The operator precedence table (only GRAMMAR.md has it).
