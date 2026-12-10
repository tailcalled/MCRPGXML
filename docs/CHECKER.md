# The checker (resolution and type checking)

`src/check/` runs after parsing (`rmlc check <file>`). Types drive resolution, so the two are
one pass: what `<chest/>` means depends on the slot, a string literal becomes an enum value or a
registry id when one is expected, and `on:use={f}` binds by `f`'s signature. This file records
how it works and the language questions found while writing it. `docs/LANGUAGE.md` is the design;
where this file and the design disagree, the design wins and this file lists the question.

## What it does

- **Prelude** (`src/check/prelude.rml`, parsed like any file): element kinds, opaque built-in
  types (`Party`, `Box`...), the prelude enums (`Side`, `Layout`, `Share`, `Difficulty`, `Rarity`,
  `SpawnTrigger`), placement properties, a few standard inherited properties, the native elements
  (`map area group floor room spawner drop trade pickup lore page record`; quests are std code,
  `std/quests.rml`), one
  shared signature per vanilla registry (`native vanilla block/item/entity`), and the script API
  the examples use. It uses `native ...;` declarations, which only the prelude may contain.
- **Scopes**: a file sees its own declarations, then those of files it imports without `as` (their
  own declarations only: no re-export), then the prelude. `import ... as lamp` makes a file's names
  reachable only as `lamp.x`. Two plain imports declaring one name is an error only when the name is
  used. Duplicate declarations in a file are errors.
- **Tags**, by expected type: user component, native element, or vanilla id whose registry's kind
  fits the slot (block = `Prop`, item = `Item`, entity = `Entity`). `item:`/`block:`/`entity:`
  force a registry. A component's declared kind (`-> Item`, `-> Prop`) is its root's expected
  type, so it decides too. Several registries fitting and nothing deciding (a component root
  without `-> Kind`) is an error suggesting the prefixed forms; attributes never decide.
- **Kinds** (user, 2026-12-02): the prelude declares the element kinds; a kind may name **one
  parent kind** declared before it (`native kind Area: Region;`, `native kind Landform:
  Region;`), and fits wherever it or an ancestor is expected (`KindTree`, a bit set of
  ancestors per kind, so `fits` and `join` stay cheap). Every kind fits `Element`. An unknown
  parent, one declared later (which also rules out cycles) or the kind itself is an error.
  Member lookup walks the ancestors (`Area`, then `Region`, then `Element`); "allowed here"
  notes name a kind's subkinds ("`Region` (`Area`, `Landform`)"). `-> Kind` may name an
  ancestor of the root's kind (`-> Region` over a `<hill>`). `Env::is_kind(t, name)` is the
  one subkind-aware "is `t` of kind `name`" test (every alternative of a union must be).
- **Landforms** (native elements of kind `Landform`: `<hill>`, `<sea_stack>`, `<marsh>`...,
  docs/TERRAIN.md) are regions: a landform, and a component whose root is one, is a
  `Landform` whatever it holds, and goes where a `Region` may: the map (`[Region | Turn]`), an
  area and another landform (`[Region | Building | Prop | Entity]`). So a `<hill>` in a room
  is an error. The prelude is the one list of landforms; `terrain::features::NATIVES` maps
  each to its shape, and a test keeps the two in step.
- **`<group>`** is transparent: its children are checked against what the group's parent
  expects, one by one. Its **type is the union of its children's types**
  (`Checker::group_type`), the same whether it spills into its parent or lays out a box:
  through `{% if %}`, `{% for %}`, `{% pick %}` and nested groups; a `{name}` child naming a
  param of the component (`{children}`) adds that param's element types; any other expression
  child is unknown (`Unknown`, which fits anywhere); text adds nothing. A group-rooted
  component (`square` in std: `Prop | Entity`; the lamplighter's `hall`: `Area | Prop |
  Entity`) has that union (kinds only) as its kind, so it goes only where all of it may; its
  element type is the union with `comp` set on every alternative, which keeps its `pub fn`s
  reachable (shown `(Area | Prop | Entity) (<hall>)`). **An empty group holds nothing**: its
  type is the union of no types (`Ty::nothing()`, shown "nothing (an empty group)"), which
  fits anywhere; a component rooted in one needs no `-> Kind`.
- **Content model**: children go to `children` or to the param named by `slot=`, and must fit
  its type; text children only where `children: text`; required params must be given (as an
  attribute or a slot child); a component's kind is its root's kind, or `-> Kind`. A slot is
  filled by a direct child, or by elements inside an `{% if %}` or `{% pick %}` among the
  children when **every branch yields at most one element for that slot** (user, 2026-11-30;
  `Checker::slot_yield`): `{% if alert %}<iron_axe slot="mainhand"/>{% endif %}` fills the
  entity's `mainhand` (reactive too). A branch yielding two is an error; a param that is
  neither optional nor a list must be filled in every branch (an `{% if %}` without `{% else %}`
  is an error there); a slot filled directly and in a block is "given more than once", and one
  filled by an attribute and a child is "given twice: as the attribute `head=` and as a child"
  (`Checker::given_twice`). An attribute written twice on an element is an error. For a
  user component the block must hold only elements for that one slot (it becomes the param's
  value, `Expander::template_slot`); mixed with other children it is an error suggesting
  `<group slot="x">`. `slot=` inside a `{% for %}` stays an error suggesting `<group slot="x">`
  around the block (the group takes the slot's type, and its contents are checked against it).
  `{% pick %}` branches are checked like the children around them.
- **Records** (`<record>`, kind `Record`, LANGUAGE.md §5): a record, or a component whose root
  is one, fits any slot that holds elements (it takes no space), in markup only (not as a
  value; for a union, alternative by alternative: a group of a prop and a record goes where a
  prop does), **except a slot that names record types**: `children: [step | reward]` takes only
  those (any other child is the usual "can't go here" error at its tag, "allowed here: the
  records `<step>`, `<reward>`"). A record type is a **type**: its name in a type
  (`[step]`, `task?`) is `Elem { kind: Record, comp: Some(step) }`, shown as `step`. Record
  types are found before components are collected (`Env::record_types`, from each component's
  markup root), so a param may name one declared later or in an imported file. As a value
  the name is `Ty::Records` (`NameRef::Records`), whose one member `all` is a list of its
  records (`NameRef::RecordsAll`, type `[note]`); any other member is an error saying so.
  Their members are a component's.
- **Public members** (LANGUAGE.md §5): from outside a component, `pub fn`s can be called and
  `pub state` and `pub let` read (`#q.started`, `#q.two.active`; `NameRef::State` /
  `NameRef::Let` on the member expression). Private state, `let`s and refs are still only for
  tests ("`secret` is inside component `counter`; only tests can reach it", suggesting `pub
  state` / `pub let` / a `pub fn`). Assigning another component's `pub state` is an error ("it
  can be read from outside but only assigned inside it"); assigning a `let` member always is
  ("it is computed"). A `let` member's value is checked in the component's scope with `player`
  optional, against its declared type. Params, state, `let`s and functions share one namespace.
- **`#id.name`** (LANGUAGE.md §7): the component's public members first (`pub fn`, `pub
  state`, `pub let`; a test reaches every member), then the element with `ref="name"` that the
  author wrote inside the element `#id` names (between its tags, at any depth, through
  templates; `NameRef::Inner`), typed as that element, then the component's private members,
  which only report that they are private. A public member hides an author's ref of its name
  silently (user, 2026-11-30); a private one doesn't. What a component builds in its own markup
  is never reachable this way (it stays "inside component ..."). Unknown members list the
  component's public members and the refs written inside.
- **Blueprints and refs** (user, 2026-12-02; docs/proposals/blueprints-and-refs.md). An element
  type is markup to place or, as `ref T`, an element in the world: `ElemTy::is_ref`, part of
  the type, so `fits` never takes one for the other and `join` has no common type for them.
  A written type may hold both, anywhere (`Item | ref Item`, `[Prop | ref Prop]`; user,
  2026-12-03): the declaration isn't checked, its uses are. Such a value is tested before it
  is placed or read (`x is Prop`, `x is ref Prop`; the one it isn't is simply false), and can be
  passed on to what takes both (`party.give`).
  - **Instances** come from refs and `#id`s (`Checker::element_ty`), `T.all`, `here` and the
    built-ins the prelude declares with `ref`, the element a handler is called with, and an
    event's `by`. Everything in markup (element values, slots, `children`) is a blueprint.
  - **`x.children`** is `Element.children: [ref Element]`, narrowed when what `x` holds is
    written in sight (`Checker::children_type`: the elements between the tags and the markup
    params placed there, so `parts.children` in a quest is `[ref step | ref reward]`). For a
    user component's element it is its root, typed `ref Element`.
  - **Errors**: a blueprint where a ref is expected and the reverse (`Checker::ref_mismatch`);
    `{x}` placing a ref; any member of a blueprint ("`post` is markup to place, so it has no
    `lit` yet"); a `for` over blueprints in runtime code or a `build`
    (`Checker::markup_loop`; in a plain function, which may run either way, the script compiler
    reports it when the function runs in the game); a value that may be either, placed, read
    or given where only one goes, without a test; an element given to a type that has it on the
    other side only (`ref Prop | Entity` given an entity in the world: "`ref` goes with one name;
    did you mean `ref Prop | ref Entity`?", in `ref_mismatch`); `ref` before something that is no element type; `-> ref T`. A param read through an element says to
    expose a `pub let`.
- **`x is T`, `x is ref T`**: `x` must be an element (or a union of element types), `T` a record
  type, a component (`x is lamppost`, `x is lib.lamppost`: `check::expr::component_type`, the
  component's kind with `comp` set; only here is a component name a type) or an element kind.
  Markup is tested with `T`, an element in the world with `ref T`; the wrong one is an error
  giving the right spelling, and so is testing markup in code that runs in the game.
  The test is valid when the two types **overlap, either way round** (a `Region` may be an
  `Area`; else "`x` is a `[...]`, so it is never a `T`"), and a warning when it is always true
  (`x` is a `lamp`, so always a `Prop`); the result is a `bool`. Like `x != none` narrows
  optionals, the test narrows `x` (a local, a param or the component's `state`) in the `then` branch of an `if`, in the body of a
  `while`, inside a markup `{% if x is T %}`, and on the right of `&&` (`Scope::types`, alongside the presence
  facts), so `s is ref step && s.ready` finds `ready` on `step`. It narrows to the **narrower**
  type (`FileTables::narrowed`): each alternative of `x`'s type that is a `T`, or `T` where it
  is the narrower (a `Region` becomes an `Area` after `is Area`; an `Entity` stays an `Entity`
  after `is Element`). In both (`script::lower`'s `is_a`, `expand::elements`) a kind test
  accepts subkinds, and a group-rooted component is what its group holds (every alternative
  must be a `T`); a component rooted in a placeholder is only an `Element`.
- **`join`** (the type of `if`/`else` branches, `|` alternatives, list items): one component's
  elements keep the component (`if c { #a } else { #b }` over two lighthouses keeps their
  `pub fn`s); elements of different components of one kind give the kind; different kinds give
  their union (`Prop | Entity`), or the wider one when one fits the other (`Area` and `Region`
  give `Region`). A union of element types has the members of their common ancestors.
- **`for` members** (`for s in parts.children { when ... }`): the list must be a list of elements
  in the world (`x.children`, `T.all`); each `when` is checked with the loop variable bound to
  the element type, like a `when` block.
- **Styled text** (LANGUAGE.md §3, "Text"; `check::text`): a `<text>` element is a `text`
  value, as an expression, an attribute value, a text child of an element or a `choose` label.
  It isn't resolved as an element: its content is checked instead. Inside it go quoted strings
  (interpolations print), `{...}` values that print, nested `<text>`, and style elements: the
  sixteen colours, `<b>` `<i>` `<u>` `<s>` (no attributes), `<hover text={...}>` (text, styled or
  not) and `<click run|url|copy|suggest="...">` (exactly one, a bare string), and `{% if %}`/
  `{% for %}`/`{% pick %}` around any of these (checked like in markup: a `bool` condition, a
  range or list to loop over, the loop variable in scope). Anything else is an error at its tag
  listing what is allowed. A hover text may read runtime values. A click's value is a plain
  string in the game, so a **number that changes at runtime in a click** is an error saying
  why (it would need one command per value; a `bool` or an enum is fine): an `int`/`real`
  `{...}` in a click attribute that reads state, a `let` member, a built-in value, a call or,
  inside a function, a local (`check::text::click_number`). Plain
  string literals are plain text: a `<` in them is a `<`. **Where the game needs a bare
  string**, a `<text>` written there is an error ("`command`'s `line` takes plain text, not
  styled text"): every native param of type `text` except those that show text to players
  (`check::text::rich_param`: item and entity `name`, a building's `sign`, `Box.sign`,
  `party.say`, `party.title`, `player.tell`, `player.actionbar`, `Entity.show_name`), and every
  placement. User components' `text` params take either; styled text that reaches a bare-string
  use through one (a book's `title` from a param) is shown as its plain text.
- **Static members** (`static fn`, `static on`, `static state`, `static let`, `static when`; LANGUAGE.md §5):
  belong to the component type, so inside one, a name that resolves to a param, a non-static
  state, `let`, function or ref of the component, or `here`, is an error at the name: "`static
  on join` can't read `title`, a param of each `quest`", with a label at `static` and notes
  (what a static member may use: other static members, `T.all`; drop `static` or make the
  other member static). A static state's initial value is checked the same way. `emit` in a
  static member is an error (an event leaves where one instance was placed). Non-static
  members use static ones freely; from outside, `pub static` members are reached through any
  instance (`#c.total`), like other public members, or through the type name
  (`quest_journal.open()`, `note.count`; `NameRef::Type` on the name, `check::expr::type_member`).
  Through the type name, a non-static member (function, state, `let`, ref, param) is an error
  "`x` belongs to each `note`; reach it through an instance" (with `for x in note.all` for a
  record type); a static one that isn't `pub` says so (the component itself and tests reach
  any); an unknown one lists the `pub static` members. A name that is a local or a member of
  the enclosing component wins over a component type of that name. `T.all` of a record type is
  unchanged. A `static when`'s value and block are checked as a static member's.
- **Runtime values and the sinks of places** (`check::places`, SCRIPT.md "Where reactive
  `{% if %}` works"; user, 2026-11-30): every place a value is written declares a sink (whole,
  re-apply, display, decided, fixed). While checking markup the checker keeps the context of
  each element (`Checker::places`: the world, an entity, its equipment, a container, a drop, a
  pickup, a spawner, a trade, an item, with the element's tag); `Ctx::attr` gives an
  attribute's sink (only params and placements are places: a property's value, or a user
  component's param, flows on), `Ctx::presence` the sink of a child a reactive `{% if %}`
  chooses, and `Ctx::text` that of a `<lore>`/`<page>`'s text. A value reading state, a `let`
  or a built-in directly (`runtime_read`; markup locals are template loop variables, not
  runtime) in a fixed place is an error with one wording ("`` `<emerald>`'s `name` `` can't
  change once its stack is made; this value depends on runtime state: the state `lit`") and
  what to do instead: an attribute expression, a `{...}` in a string or `<text>`
  (`check_printable`, under `Checker::text_place`), an `{% if %}` in `<text>`, an `{% if %}`
  in markup whose context's sink is fixed. Among an entity's children an `{% if %}` is judged
  by what it holds (`Checker::entity_if`): equipment (a `slot` item, `<group slot>`) is
  re-applied, a `<drop>` decided at the death, a `<trade>` fixed. An attribute filling an
  element-typed param of a native element (`Comp::holds_element`: `head={...}`, a trade's
  `cost={...}`) is judged as that slot's child, and so are the elements written in it
  (`Ctx::slot_attr`). A `{% for %}` whose range or
  list reads runtime state is an error in markup and in `<text>` (in runtime code too: a local
  there may hold anything, so only state, `let`s and built-ins count). Values that arrive
  through a param are judged after expansion (`expand::places`) with the same functions and
  words. Each pass keeps its own walk (source elements vs instances) but they share the
  classification (`places::elem`, from `places::Is`: a vanilla item/entity/block, a native
  element, or a component use by its *kind*; whether `slot=` is written; whether it is a use)
  and the step into an element (`Ctx::enter`), so the two can't judge the same element
  differently (expansion used to classify a use by its first child, so an item component
  rooted in a reactive `{% if %}` was "other" there and an item here). A use filling an
  entity's slot (`<blade slot="mainhand"/>`) is equipment for both, its markup included. That pass also reports a runtime number in a re-applied or decided place ("not yet":
  those follow the state only by choosing between values known when compiled).
- **Reactive sources** (`check::sources`, SCRIPT.md "Reactive sources"; user, 2026-11-30): a
  value that follows the state must read only what announces its changes. While checking, the
  values written directly in a watched place are collected (`Checker::reactive`): an `{% if %}`
  condition in markup whose context's sink is whole or re-applied (not among an entity's
  children, where each child decides; the script compiler checks those), an attribute or text
  with a whole or re-apply sink (`Sink::is_watched`), every `when` value. After the scripts are
  checked (every call table filled), `check_reactive_sources` walks each: a read the runtime
  can't observe (`party.any`, `party.near`, `party.size()` but of `party.inside(x)`,
  `player.holds`, `party.random()`, `room.random_edge()`, an entity's `room`, `party.take`;
  which ones, and why, is the field table's: `check::fields`, SCRIPT.md "Fields") is an
  error "this value depends on `<x>`, whose changes the runtime can't observe", worded from
  the table (`fields::Unseen`), the same in the script compiler; a call of a user
  function needs it to be **pure**: each function's findings (`FnReads`: the first impure
  statement or expression, and the first unobservable read, through the functions it calls,
  memoised; recursion adds nothing) are computed for every function (`Checked::fn_reads`, which
  the script compiler reuses) and an impure one is an error naming the statement ("this value
  calls `count()`, which isn't pure: it assigns the state `lit`: `lit += 1;`", labelled there).
  A call of a function run when the map is compiled (`check::CompileTime`, the rule expansion
  uses: no state read, arguments known) isn't a runtime read. `let` members are followed into
  their values.
- **Properties a component reads** (`FileTables::prop_reads`): every property its source names
  (bare, `gloom`, or dotted, `palette.wall`) in its markup, members and handlers. A usable
  item's id hashes their values with its params (SCRIPT.md, "Which instance a stack came from").
- **`when` blocks** (`when value { }`, LANGUAGE.md §9): `value` is checked as a condition (a
  `bool`), the block like a handler in which `player`
  may be none. In `when value changes { }` the value is anything kept in a score: an `int`,
  `real`, `bool` or enum (an error otherwise: "`when ... changes` watches a number, a true/false
  or an enum value, found `text`"); both are reactive values (sources, below).
- **What a `when` block reaches** (`FileTables::box_writes`, `member_calls`;
  `Checked::when_writes_box`, `box_kept_reads`): each `box.set`/`fill`/`clear` on the build's
  box is noted with the member it is in (a function, a `when` block by its number), and so is
  every call from a member to a component's function. A `when` block writes the box when it or
  a function it reaches does. The build stage reads a build's runtime number at its initial
  value only if a `when ... changes` block writing the box watches it (SCRIPT.md, "What a build
  may read").
- **`error` / `warning`** (prelude `native fn error(message: text, at: Any = none, notes: [text]
  = [])`): `Any`, only in the prelude, takes any value. They run in expansion (EXPANSION.md,
  "Errors from library code"); called from runtime code they're unsupported there (a warning).
- **Attributes**: fixed (`ref id slot style`, `on:`), then a param, then a placement
  property, then a declared inherited property, then (on a use of a component with `..rest`) a
  forwarded param. No component may declare a param named like a fixed attribute; a `ref`
  script must name can't be a script keyword. `style=` is accepted on every element (native,
  vanilla, component, `<group>`, placeholder); `style` is also a script keyword, so a param
  named `style` gets the parser's keyword error and the checker's fixed-attribute error.
- **`length`** is a param of `<area>` (and of components that declare it or forward `..rest` to an area); anywhere else it is an error
  saying how a component passes it on (user, 2026-12-03). The placements (`side`, `at`, `facing`, `weight`) fit any
  element that stands in the world; on an element whose every kind is `Item`, `Drop`, `Trade`, `Lore`, `Page`, `Record`,
  `Road` or `Map` they are an error saying why (user, 2026-12-07). One that no layout reads is an error of the build
  (LAYOUT.md, "Placement attributes nothing reads").
- **`layout`** is an ordinary enum param (user, 2026-12-07): `<group>`'s is a `Layout` (`contents route room stack
  grid scatter overlay`), `<area>`'s an `AreaLayout` (`route village`); a component may declare one and pass it on
  (std's `<fenced>`). On anything else it is an error ("`<map>` takes no `layout`") whose note says how to arrange
  children otherwise or, on a component, how to take the param. The defaults are LANGUAGE.md §8's table, which a test
  reads against the code and the prelude's params (`check::layout_table_tests`).
- **Forwarding** (`..rest`, user decision 2026-11-29; `src/check/rest.rs`). After tags are
  resolved, every element with a `{..rest}` is found (any number, inside `{% for %}` too, user
  decision 2026-11-29 "forwarding follow-up"): of the component's own rest name, not on an
  element written as a value and not on `<group>` (each an error; a declared rest that is never
  spread too). Each target's candidates are its params minus the component's own, minus
  `children`, the fixed attributes and placements; for an item component target they include
  `count`, and a component target's own forwarded params chain through (with a cycle guard).
  `rest`'s type is the candidates **every** target has, with the same type; a placeholder
  target accepts anything (so it doesn't narrow the others; with only placeholder targets,
  anything is forwarded). At a use, an attribute that is none of the above but one of these is
  recorded as `AttrTarget::Forwarded` and checked against that type. Each target gets a copy
  of every forwarded value (expansion sets them on each spreading element). A param some
  target takes but that can't be forwarded is an error at the use saying why
  (`Forward::refused`): the component writes it on one of its targets itself, per target
  ("`<locker>` can't take `locked`: it sets `locked` on its `<chest>` itself"; the written one
  is never silently overridden); another target doesn't take it ("it forwards its attributes
  to `<chest>` too, which takes no `main`"); or the targets take it as different types. A
  forwarded param is required at the use (and not at the targets) when any target requires
  it. Slot children are not forwarded (only attributes); the slot error says so. A
  misspelt attribute's "did you mean" and the `params_note` include the forwarded params; an
  unknown attribute that is no near-miss stays a placeholder property (one warning), as on any
  element, since the standard properties aren't all declared yet.
  Using `rest` as a value (`{rest}`, `loot={rest}`) is an error: it can only be spread.
- **Names**: locals, then the component's params, state, `let`s, refs and functions, then declarations,
  then built-ins. A dotted name's first segment decides: import alias, enum, property namespace,
  or a value whose member follows; a first segment that is two of the first three is an error. Where it
  is the name of a property too (`road`, `road.width`), the longest dotted name that is a property comes
  first.
- **Expressions and statements**: bidirectional checking. See "Numbers" and "String literals".
- **Events** (one walk for every event, docs/SCRIPT.md "Events"): the events that can arrive at a component's
  markup from the components placed in it are, for each, that component's `emit`s plus what it `bubble`s (if that can
  arrive inside it, custom or built-in: `Checker::sent_out`), each from that placement (`Send::from`). A member `on x`
  also hears the built-in `x` of the elements of its own markup that send it (`Checker::own_sources`: by kind,
  `check::events::sends_unbound`, which leaves out a right-click on a place unless it is bound there; a `<pickup>`'s
  `use` and `pickup`; an item's `use` only as the component's root, since an item is used in a hand). `on x(params)`
  must take every way it arrives: optionally the element it comes from first, then a prefix of its values; with
  nothing arriving it is an error ("no `use` event can arrive at the markup of `m`"). `bubble x` must name one that
  can arrive. Events have no declarations (user, 2026-12-07): what a component sends is inferred from its `emit`s
  and, transitively, what it `bubble`s (`Checker::sent_out`; `rmlc api` lists the same as "events it sends").
  `on:x={f}` must name an event the element sends: the built-in events of its kind (`check::events::builtin_senders`:
  `talk` on entities, places and props; `use` also on items; `enter`/`leave` on places and props; `spawn`, `hurt`,
  `death`, `tick` on entities; `pickup` on what can hold a `<pickup>`; any of them on an unknown or plain `Element`),
  plus the placed component's outgoing events and those of the components written inside the element (an `emit`
  passes every element around it on its way out). Otherwise: "`<zombie>` never sends `pickup`", with the events it does
  send and why. `start` and `join` go to `on` members only. `f` must take: optionally the firing element (a
  first param it fits, never optional), then any prefix of the event's values, in order (user,
  2026-11-29). Built-in events send values too (`check::events::builtin_values`):
  `hurt(by: ref Entity?, amount: real)`, `death(by: ref Entity?)`, `join(first: bool)` (an `on join`
  member: the player joins, the first time or again); the others none. An `on hurt` member
  takes an element param, then the same values. A mismatch says what the event sends
  ("then any of `death`'s values from the start, in order: (by: ref Entity?)"). A member's element
  param must fit **every element the event can come from** (`Checker::own_sources` and the placements that pass it
  on): `on talk(p: ref Prop)` over a `<zombie/>` is an error: "the element that fired it (here a `ref Prop | ref
  Entity`)". A custom event named like a built-in (`emit talk;`) is one more sender: the handler must fit both. A
  binding's element param must fit its own element and each element inside it whose event passes it: one that sends
  it (`Checker::fires_inside`: bound there, or heard by a member of its component or of one it is the root of, or
  passed on by `bubble`; conservative where the runtime decides per placement).
- **A block's own state** (`powered`, `open`; `src/check/block_state.rs`): an attribute of every vanilla block's signature and a
  member of `Prop`, but an error on a block that hasn't got it, by the version layer's table ("`<chest>` has no `open`:
  doors, trapdoors and fence gates have it"), also through a `ref` to a known element. In code these fields (and
  `locked`) are the block's own (user, 2026-12-10): through a component, even one rooted in the block, or an element
  holding one, they are an error ("`.powered` through component `knob`: ..."), with the state pattern as a note. For
  a `ref Prop` param the script compiler says so, per element (a wrong block: a warning, the statement is left out; a
  component or a non-block: an error). Assigning one (`valve.powered = false;`) is a side effect like an assignment to state: a function
  doing it isn't pure, and it ends checks. 
- **`share`** is a param of the container (user, 2026-11-30): `<drop share=...>` (required, no
  default), `<pickup share=...>` (`each` by default) and std's `<reward share=...>` (required);
  a missing one is the ordinary missing-param error. `share` written on an item is an error
  saying where it goes ("`share` goes on the container, not on `<emerald>`").
- **`#id`s**: unique in the whole program; unknown ones are errors with a suggestion. An id is
  visible in the file that declares it and in files that import that file directly (with or
  without `as`: ids aren't qualified); using one from elsewhere is an error naming the declaring
  file and the `import` line to add (as a path relative to the using file). A component that sets
  an `id` inside its own markup and is placed twice (or in a `{% for %}`) in one world (the map, or
  one test) is an error naming both placements. A component placing itself is an error.
- **Ids on element values** (user, 2026-12-01): an element given as a value in markup
  (`post={<lamppost id="x"/>}`) is the slot form (`<lamppost slot="post" id="x"/>`) written
  another way, so it may have an `id`. It may not have a `ref` (a `ref` is the writer's lexical
  name; the slot form keeps its `ref`). An element made by code (`spawn_near(boss, <x/>)`, `give`,
  a `let` or a param default) has neither: it is made at run time, maybe many times. Ids of
  element values are declared while the markup is resolved, so uses anywhere find them.
- **The placement graph** (`events.rs`, `markup_seen`) walks a component's markup *and* the
  element values in its attributes and `{value}`s, with the same counting rules as children: a
  component reachable only through `post={<lamppost/>}` is placed (its ids exist, its own id
  uses are checked, `<road post={<road/>}>` is a cycle). An element given to a param (as a value
  or a slot child, `children` included, or an attribute a `..rest` forwards) is placed as often
  as the receiving component *uses* that param in its markup (`param_count`, static, from the
  source; user, 2026-12-01): each `{children}`/`{post}`, each `post={post}` passed on (times
  how often that component places it), each `{..rest}` spread; a use inside a `{% for %}`
  counts as many, two uses as many, and an `{% if %}`/`{% else %}` (or `{% pick %}`) counts its
  busiest branch, so a pair placing it once per branch is once. A use anywhere inside an
  expression counts (a sound over-approximation). This count feeds `#id` uniqueness, the one
  `<spawn/>` rule and the walk of placed components: an `id` on an element placed more than once
  by one placement of its component (in a loop, or given to such a param) is an error naming
  why, and a component placed more than once keeps the error above. Components and
  `<spawn/>`s written directly in the markup count the same way (user, 2026-12-01): each
  placement of a component is the busiest branch of every `{% if %}`/`{% else %}` or
  `{% pick %}` (per component: `Tally` in `events.rs`, memoized per component), so
  `{% if c %}<x/>{% else %}<x/>{% endif %}` places `x` once, in a `{% for %}` many times. The
  same `#id` may be set on the same tag in different branches of one `{% if %}`/`{% pick %}`
  of one markup (`check_duplicate_ids`; anywhere else, or on different tags, it is a
  duplicate id); such a pair in a loop is reported once, as placed more than once. A
  compile-time function that receives an element value isn't followed (counted as placed once).
- **Ids per world**: each world (the map, or one test's markup) must place every `#id` used by
  its root's markup and script and by every component placed in it (transitively), or the id
  names nothing at run time. Missing in the map, or used by a test's own markup or script: an
  error. Used only by a component a test places: a warning (the test may never reach that code;
  Emberwick's gate watches the main quest), suggesting to place the declaring component too.
  Element values in markup count where they are placed; element values made at run time
  (`spawn_near(boss, <x/>)`) aren't followed. One report per id
  and world.
- **Concurrency policies** (`exclusive`/`queued`/`restarting`/`concurrent` before `fn`, `on` or
  `when`, `src/check/policy.rs`; LANGUAGE.md §10): code that can wait must have one (an error with
  a label at the statement that waits, through the calls to it, and a note per word). Code that
  comes back to itself while it runs without waiting (`src/check/reentry.rs`: recursion, or through
  a `when` a store wakes or an `emit` whose handler calls it, per component) needs none (it runs
  `concurrent`); a function with a result there can only be `concurrent` (an error with the chain).
  On code that neither waits nor comes back, and on `on start` (once per world), one is a warning. "Waits" is the script
  compiler's rule (`Checker::block_wait`): a `wait`, `wait until`, dialogue line or `choose` (also
  inside `parallel`/`cutscene`/`if`/loops), or a call statement of a user function that waits;
  `fork` and `emit` don't count. An `exclusive` or `queued` function that reaches a call statement
  of itself, through its component's own functions, is an error at that call; another instance's
  function of that name is another function.
- **Leniency**: an unknown tag, attribute or built-in API member that isn't a near-miss of
  something defined is a *placeholder*: one warning per name (later uses are counted in a note),
  typed `Unknown`, which fits everything and has every member. A near-miss (edit distance 1, or 2
  for names of 8+ characters) is an error with "did you mean". **A near-miss tag** (user,
  2026-12-01) is an error only if everything written on it fits the near component (each
  attribute one of its params, a placement, a fixed attribute or a declared property; `slot=`
  children naming its params; other children only if it takes `children`): `<hil rise={10}/>`
  and a bare `<hil/>` are typos of `<hill>`, while `<hall size={21x15} pillars={2x3}>` (`hill`
  has no `pillars`) is a placeholder whose warning still says "did you mean `<hill>`?".
  Members of user components and unknown names in script are always errors.
- **Output** (`Checked`): the program, the declarations (`Env`), and per-file tables keyed by
  `NodeId`: expression types, element targets and types, attribute targets, child slots, name
  references, calls with their argument-to-param mapping, handler bindings, resolved type
  annotations, and the conversions applied.

### Optional values

Decided (user, 2026-11-29; `src/check/expr.rs`, `src/check/flow.rs`). A value of type `T?`
may be none.

- **Reads give optionals without ceremony**: `by.health` (with `by: ref Entity?`) is `int?`, and a
  read through that is optional too (`by.room` is `ref Room?`).
- **Actions are explicit**: any method call on a value that may be none (`by.effect(...)`,
  `by.room.lock_doors()`, `player.give(x)` where `player` may be none) is an error: "`by` may be
  none, so calling `effect` on it needs `?.`", suggesting `by?.effect(...)` and checking it
  first. The arguments are still checked.
- **`x?`** goes only before `.` (`by?.effect(...)`) or as a call argument (`hurt_it(by?)`,
  `f(amount: x?)`); anywhere else it is an error suggesting `x ?? default`. It strips one `?`
  from `x`'s type. Once written, the whole chain after it runs only if `x` is there
  (`by?.room.lock_doors()`), like Swift. The outermost link of a chain is optional
  (`count(h?)` is `int?`); an action stays without a value. `?` on a value that is never none
  is a warning ("(it was checked above)" when narrowing made it so).
- **`x ?? d`**: `x`'s inner type; `d` must have it (`int`/`real` widen as in arithmetic); a
  fallback that may be none keeps the result optional. `??` on a value that is never none is
  a warning.
- **Mismatch notes**: an optional where its inner type is expected gets notes. As a call
  argument, the three ways: `x?`, `x ?? default`, or check it first. Elsewhere (assignment,
  `let` with a type, operands of `<`/`+`, text interpolation, which no longer accepts an
  optional): `x ?? default` or checking first.
- **Conditions** (`if`, `else if`, `while`, `wait until`, `choose` option conditions, both
  sides of `&&`/`||`): a `bool`. A `bool?` is an error (user, 2026-12-07), whose note offers
  `x == true` (false when none) and `x != false` (true when none).
- **Narrowing**: inside the region a condition proves, an optional name has its inner type.
  `x != none` proves `x` when true, `x == none` when false; `!` swaps; `a && b` proves both
  when true (and `b` is checked with `a`'s facts); `a || b` proves both sides' false facts when
  false (and `b` is checked with `a`'s false facts); a `bool?` read compared with a `bool`
  (`by.alive == true`, `player?.holds(x) == false`) proves its base names when equal. An `if` chain narrows each branch by its condition and the failed
  ones before it, the `else` by all failed ones; after the `if`, the rest of the block is
  narrowed when the other paths leave: every branch ends in `return` and there is no `else`
  (`if by == none { return; }`), or a single branch whose `else` returns. `while c` narrows its
  body. `{% if %}`/`{% elif %}`/`{% else %}` in markup narrow their branches the same way
  (`{% if years != none %}<stone n={years}/>{% endif %}`). Only plain names narrow:
  locals, params, the component's own `state` (in code that runs in the game) and `player`. Narrowing
  ends at an assignment to the name (whose value is still checked with it: `if x != none { x = x + 1; }`)
  or a new `let` of it (conservatively also an outer one of the same
  name), and for `player` at the next wait. **A loop** comes back to its start, so a name its
  body assigns, at any depth, loses what was proved about it where the loop starts: in the body, in
  a `while`'s condition and after the loop (`flow::assigned`, `Checker::enter_loop`; `x is T` too). A
  `while` whose condition proves it again narrows its body as always, and a name the body doesn't
  assign stays narrowed. The error's note says which line assigns it. Of an `if`'s branches only
  one runs, so an assignment in one doesn't end it in the others, but does after the `if` (unless the
  branch returns).
  **Waiting** needs nothing more for locals and function params: nobody else can change them (a
  `parallel` branch has its own copies).
- **Until a side effect** (user, 2026-12-03; `check::flow`, `Checker::stmt_effect`). A component's param may
  follow something that changes (`<gauge n={#boss.health}/>`), and its `state` is assigned by other
  functions, so a check on one (`!= none`, `is ref T`, a `bool?` read) holds only until the next side effect:
  a wait (`wait`, `wait until`, a dialogue line, `choose`), an assignment to state, an `emit`, a `fork`, or a call
  that isn't pure. Pure is the notion reactive values use (`FnReads`: a function that assigns state,
  waits, emits, says or draws at random isn't, nor one that calls such a function); a built-in used as a statement
  (`party.say(...)`, `sound(...)`) and `take` have side effects, other built-ins in an expression and a draw written
  right there (`1~6`) don't; assigning a local doesn't. Every param counts, also one that could not
  change in this map: what it is given is another file's business.
  - It ends where it runs: later in the same expression or condition (`n != none && bump() > 1 && n > 2`
    is an error, `bump() > 1 && n != none && n > 2` isn't), from the start of a loop whose body or
    condition has one, and after an `if` with one in a condition or a branch that goes on (one that
    returns ends nothing). `wait until`'s condition and a `choose` option's are checked again later, so they
    start without.
  - The error names what ended it and suggests the copy: "`n` was checked above, but `wait 2s;` (line 12)
    came after the check ...; keep the value instead: `let m = n;`".
  - Compile-time code has no such changes: in markup, in `build` and in functions with a `Box` param a
    param stays narrowed, and `state` doesn't narrow there.
  - Whether a call is pure may depend on functions checked later, so scripts with such a check are checked
    twice (`Checker::check_scripts`): the first pass finds what every call is, the second starts over knowing it.
  - Tests: `check::effect_tests`.
- **`player` may be none** in: `on` handlers of `spawn`, `tick`, `start`, `started`, `done`
  (no player) and `hurt`, `death` (the attacker only when a player attacked); functions bound
  to those events (`on:tick={f}`); functions of the same component called (or forked) by name
  from a place where it may be none (a fixpoint over the component's functions); and anywhere
  after a statement that can wait (`wait`, `wait until` (its condition too), a dialogue line,
  `choose` (its options' bodies), a call statement of a function that waits, and a loop body
  that waits, from its start), since the player who started the call may have left. The error
  note says which. `talk`, `use`, `enter`, `leave`, `pickup` have a player. A `pub fn`, a
  custom event's handler (`on rang { }`, and a function bound with `on:rang={f}`) and a `when`
  block may have none (user, optional values follow-up: the caller is unknown, and there is no
  cross-component analysis); a function that needs a player takes a `Player` param, so the
  requirement is checked at each call (`gift(player)` after a wait is the usual error;
  `gift(player?)` runs only if there is one). Calls through refs aren't followed. Tests and
  compile-time code see `player` as present.
- **Tables**: `FileTables::guarded` holds every member access and call that may not run (a link
  after an `x?`, a read of an optional, a call with an `x?` argument, and links after those);
  expansion and the script compiler test presence from it (see SCRIPT.md, "Optional values").

### Numbers

Decided (user, 2026-11-29): `int` widens to `real` implicitly (exact: the fixed-point value is the int × 100), in arguments,
assignments and mixed arithmetic (`0.3 + 1` is `real`); the widening is recorded as
`Conversion::IntToReal`. `real` never becomes `int` implicitly. `int / int` stays `int` (rounds
down). A `real` literal with more than two decimals is an error. Durations: `d + d`, `d - d`,
`n * d`, `d * n`, `d / n` are durations, `d ~ d` too; comparisons need two numbers or two
durations. `text + text` joins text.

### String literals and item names

A string literal where an enum, a registry id (`Block`, `EntityType`, `Sound`, `Particle`,
`EffectType`, `Biome`) or an `Event` is expected is checked as one and recorded as a
conversion. With `{...}` interpolation it is an error there. A list written in place has no such
expectation (`["stone", "tuff"]` is `[text]`) unless something says its type: a param, a `let x:
[Block]`, or the loop over it (`for b: Block in ["stone", "tuff"]`, in markup, `<text>` and scripts:
the list is checked as a `[Block]` by what checks a `let`, `Checker::loop_list`; a range gives `int`s).

`ItemType` is the exception (user, 2026-11-29): a vanilla item is its bare name, like an item
component (`p.count(emerald)`, `p.has(oswins_lantern)`), recorded as `NameRef::VanillaItem`. The
bare name is tried after locals, the component's members and declarations (so those shadow it),
and only where an `ItemType` is expected; elsewhere `emerald` is an unknown name whose error says
where it would work. A string literal where only an `ItemType` fits is an error ("write
`emerald` without quotes", or a did-you-mean), so there is one way to write it. Block states (`lantern[hanging=true]`)
are accepted and only the id before `[` is checked. The id lists are the real 26.3 registries
(`data/26.4/`, from the server jar's data generator; regenerate with `scripts/gen-registries.sh`).

**`place`** (the prelude's `place(what: Prop | Entity | Building | Record, at: Vec, ...) -> ref
Element`) is allowed in `fn build` only, and gives `ref` of exactly what it was given (`place(<lamp/>,
...)` is a `ref lamp`), like a `ref` on it. An element written in a `build` may have an `id` (not
a `ref`): it is declared before any body is checked, so uses anywhere find it. The placement graph
counts what a `build` may place as placed once, wherever the call is; how often it really runs is
known in the late phase, which reports an `#id` or a `<spawn/>` placed twice. A component whose
`build` places the component itself is allowed (the late phase's caps stop an endless one); in
markup it stays an error.

## Unread params

A param that is accepted, type-checked and then read by nothing does nothing, silently: the
lamplighter's `tunnel` once declared `climb`, every use wrote it, and no code looked at it. Two
checks catch this, one for code written in the language and one for the compiler's own
built-ins.

- **The lint** (`check::unread`, after every other pass): a param of a user or std component
  that nothing reads is a warning at its declaration, "`climb` is declared but `tunnel` never
  reads it", with a note to use or remove it. A param is read when any expression of the
  component names it, or it speaks a dialogue line (`witness: "...";`, `FileTables::speakers`): its markup (attribute values, `{children}`, a slot's `{head}`, `{% if %}`
  and `{% for %}`), string interpolations, its members (`build`, handlers, `let`s, state
  initialisers, `when` blocks) or another param's default. Each such name is a
  `NameRef::Param` in the tables (nothing reads a param from outside). `..rest` isn't a param here (a rest never spread is already an
  error, and what it forwards belongs to the targets); a value handed on to a placeholder
  (`<wishing_well depth={weight}/>`) is a read; an undefined component has no params to lint.
  Tests: `check::unread_tests` (including that all of `std/` is clean).
- **The param audit** (`param_audit_tests`, a unit test): every param the prelude declares for
  a native element or vanilla signature (`<room door>`, `<item chance>`), and every placement
  property, must be read by the compiler while building every example and every
  `tests/maps/*.rml` probe on real terrain. Under `cfg(test)`, `Instance::attr` (the one way
  layout, realize, items, entities, spawners and terrain read an attribute) and
  `Instance::slot_in` (a child filling a native's param with `slot=`) record
  (element, attribute) per thread; normal builds don't record. `children` counts as read
  (layout and realize walk the tree); the fixed attributes (`ref id slot style on:`)
  aren't params. A param known to be unread is listed in `check::not_yet::NOT_YET` with why and
  a BACKLOG item; writing one is a warning at each use ("`locked` isn't implemented yet; it has
  no effect", the note naming the BACKLOG item; also where a `..rest` forwards it), and the test
  allows exactly those. An entry that becomes read, or is no longer declared, fails the test,
  so the list can't rot. A param read only on a branch no map takes needs a probe that takes it:
  `tests/maps/param_probe.rml` holds such uses (`<ridge>`, every equipment slot, `<map
  difficulty>`). Not implemented today: a block's `loot` (BACKLOG, "Looted
  containers").

## Not checked yet

- Compile-time-only vs runtime-only features (`box` in a handler, `player` in `build`).
- The limits of reactive attributes (§9: few-valued state only; no reactive terrain shape).
  What a reactive `build` may read is checked by the build stage, not the checker (it depends on
  the values that reach the build through params and properties): a runtime value other than
  true/false or enum state used by a build, `chance`/`a~b` with runtime arguments in a build,
  and draws that differ between a build's looks are errors there (docs/SCRIPT.md, "Reactive
  blocks", "What a build may read").
- Static quest checks (§13: a step nothing can complete).
- Block state property names and values.
- The NPC lint (an entity with a `talk`/`use` handler that doesn't write both `ai` and
  `invulnerable`) is a build warning (`src/script/events.rs`), since only expansion knows which
  entity a component placement ends up as.

## Open questions from the checker

Each lists the options seen and what is implemented now (the narrowest reading).

1. **Ambiguous vanilla roots.** *Decided (user, 2026-11-29): (a) and (b), never (c).*
   `component oswins_lantern() { <lantern .../> }`: `lantern` is a block and an item, and a
   component root has no slot to decide. The prefix (`<item:lantern>`) stays allowed, and a
   declared `-> Item` (or `-> Prop`) decides it too; guessing from the attributes and children
   (`name=`, `<lore>` → item) was rejected as too unpredictable. The example now uses `-> Item`
   for `oswins_lantern` and `sluice_key` and `-> Prop` for `drowned_bell`, so the tags read as
   plain vanilla names.
2. **Floors that are one room.** *Decided (user, 2026-11-29): strict.* `<floor>` has
   `children: [Room]`; a floor whose children aren't rooms is an error, not an implicit room. The
   lighthouse wraps its floors' contents in `<room>`s (the loop floors get a second room, "the
   landing").
3. **Items lying in rooms.** *Decided (user, 2026-11-29): strict.* An item in a world slot must be
   in a `<pickup>`; it is not implicitly one. Under placeholder parents (`<ruined_chapel>`,
   `<tunnel_mouth>`) the examples still place `<journal_page>` directly; that becomes an error
   once those components exist and say what they take.
4. **Vanilla items as values.** *Decided (user, 2026-11-29): bare names.* `p.count(emerald)`
   resolves `emerald` against the 26.4 item list where an `ItemType` is expected, the same as
   `player.holds(oswins_lantern)`. String literals are no longer accepted there (one way to write
   it; the error says to drop the quotes). See "String literals and item names".
5. **Event names as values.** `sim.emitted(shrine, lit)` named an event as a bare word. Options:
   (a) an `Event` type that string literals adapt to, validated against every emitted or built-in
   event; (b) bare event names in `Event` slots; (c) check against the events of the first
   argument's component (dependent on the other argument). **Implemented: (a)**, written `"lit"`.
6. **Ids in partial worlds.** *Decided (user, 2026-11-29): ids follow imports.* An id is visible
   in its own file and in files that import it directly, so the main quest moved into a shared
   file (`lib/quests.rml`, component `<main_quest>`) that Emberwick, Gull's Tooth, the map and the
   walkthrough import; nothing imports the map any more, and the example has no import cycles
   (`tests/examples_parse.rs` checks that). On top of visibility, the checker does (b), the
   narrowest per-world check: an id used in a world must be placed in it; in a test, a placed
   component's use is a warning, the test's own use an error (see "Ids per world"). Emberwick's
   tests place `<group><main_quest/><emberwick/></group>`: the quest takes no space, and it is
   what the gate and Mira's hint talk about, so the test world is complete without the map.
7. **`count` on item components.** `<glowcap count={4} slot="cost"/>`, but `glowcap` declares no
   params. Options: (a) item-kind components take `count` (stack size) implicitly; (b) `count` is a
   placement property for every element ("place N"), shadowed by a declared param (`murk_shade`'s
   `count` means something else); (c) item components must declare it. **Implemented: (a).**
8. **Placeholder or typo?** An unknown attribute that is a near-miss of a param, placement or
   property is an error; anything else is a placeholder property (one warning). Options: (a) this
   edit-distance rule; (b) the standard library's future property names listed up front; (c) every
   property must be declared (strict, many errors today). **Implemented: (a)**, with the threshold
   tuned so e.g. `spacing` isn't taken for `facing`.
9. **`side="on"`.** `on` is now a script keyword, so `Side.on` can't be written. Options: rename
   the variant (`center`, `middle`, `road`); or let enum variants be keywords since they're mostly
   written as strings. **Implemented: `center`** (matching `at="center"`); `<wrecked_cart>` uses it.
10. **`p.choose(...)` in tests.** `choose` is a keyword, so the sim method is now `p.answer(...)`
    (walkthrough test and LANGUAGE.md §13 updated).
11. **Mixed `int`/`real`.** *Decided (user, 2026-11-29): int widens to real (exact) everywhere*;
    LANGUAGE.md §3 says so. See "Numbers".
12. **Ambiguous tags under placeholders.** Inside an undefined component nothing says what a slot
    takes, so `<chest/>` there picks block, then entity, then item, silently. Revisit when those
    components exist (then the slot decides).
13. **Handler shapes for events with values.** *Decided (user, 2026-11-29)*: the element, then
    the values; built-in events send values the same way. Decided here: any prefix of the values
    (custom events too). `by` is an ordinary optional now (see "Optional values").
14. **New id types.** LANGUAGE.md lists `Block`, `ItemType`, `EntityType`, `Sound`, `Particle`.
    The examples also need mob effects (`effect("speed")`) and biomes (`biome="meadow"`), so the
    checker adds `EffectType` and `Biome` (and `Event`, item 5).
15. **Standard properties in the prelude.** `wear`, `moss`, `clutter` (`real`), `biome` (`Biome`)
    and the palette roles the examples use (`palette.wall/roof/post/frame/stone/floor/trim/glass/
    path`, `Block`) are declared in the prelude so their values are checked. `light`, `time`,
    `edge` and the rest stay placeholders: their value sets aren't designed. These belong in the
    standard library once it exists.
16. **Same property, two types.** `water={0.45}` (Mirefen) and `water="sea"` (Gull's Tooth) use one
    undefined property with a number and a word. When it is defined, one of them changes.
17. **`biome` on a villager** (`<villager biome="plains">`) is the inherited `biome` property, so
    it also sets the biome for anything inside the villager. Probably fine (it reads as the
    villager's type), but it is the property, not a villager param.
18. **Tests reaching inside.** Tests may read state and refs of placed components (§13) and also
    call their private functions; ordinary code reaches only `pub fn`s.
19. **Element values carry no `ref`.** *Decided (user, 2026-12-01).* An element value in markup
    may have an `id` (it is the slot form), never a `ref`; one made by code
    (`spawn_near(boss, <murk_shade/>)`) has neither, since it is made at run time.
20. **Durations** that aren't a whole number of ticks (`0.01s`) are a lexer error rather than
    rounded.
21. **A component's param that follows the state stayed narrowed over a wait.** *Decided (user,
    2026-12-03): a check on a component's param holds until the next side effect*, and the same for
    its `state`, which never narrowed before. See "Optional values", "Until a side effect".
