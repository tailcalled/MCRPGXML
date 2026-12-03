# Proposal: blueprint types and ref types (2026-12-02)

Status: **implemented** (decided by the user 2026-12-02, applied 2026-12-03: LANGUAGE.md §4, CHECKER.md
"Blueprints and refs"; `take(T)` and `place` come with late placement). Settles an inconsistency: one element type
(`ElemTy { kind, comp }`) is used today both for **instances** (a `ref` name, an `#id`, a `T.all` entry:
things that exist, with state and `pub fn`s) and for **blueprints** (a param holding markup, such as
`post: lamppost` or `children: [Prop]`: things to place). The checker doesn't tell them apart, which let
an implicit conversion (a blueprint param read as its placed instances) and compile-time blueprint
reading creep in.

## The rule

- **Element types are blueprints by default** (user): `lamppost`, `Prop`, `[Prop | Entity]` written as a
  type mean markup to place. Blueprints are written far more often, and they are the source.
- **`ref T` is an instance**: an element that exists in the world.

| | Blueprint (`T`) | Instance (`ref T`) |
|---|---|---|
| Comes from | element literals, markup params (`children`, slots), element-valued properties and record fields | `ref="x"`, `#id`, `T.all`, `take(T)`, `x.children`, the result of `place` (all inferred) |
| Can be | placed (`{x}`), passed on, in a list that templating iterates (`{% for x in children %}`: a markup param is a list of blueprints, one per element after the writer's templating; a single blueprint's own children are one of its params, so not readable), given to `place` | read (state, `pub` members), called (`pub fn`), tested (`x is ref T`), iterated (`for s in steps.children`) |
| Can't be | read: no `x.tag`, `x.param`; no members (only the static `x is T`) | placed (nothing in the tree moves) |
| Written as a type | `post: lamppost`, `children: [Prop]` | `fn light(l: ref lamp)`, a record field `target: ref chest`, `[ref step]` |

- **`is` follows the same spelling** (user, 2026-12-02): `x is ref lamp` tests an instance;
  `x is lamp` tests a blueprint. `is` today works only on elements (and unions of element types), not on
  ints or enums. A blueprint test is static and cheap: it looks only at the element's tag, resolved to
  its component and kind as written, with no expansion, no draws, no params. (Reading a blueprint's
  params stays out; that is the can of worms.)
- **Event params** are instances: `on hit(by: ref Entity)`.
- **No params on either side:** an instance is read through its own `pub` members and state, never its
  params (user).

## What goes away

- **Implicit blueprint → placement conversion**, at runtime (`for s in children` unrolled to the
  instances placed from the param, `script::param_elements`) and in `fn build` (a `children` param the
  component placed read as instances, stage 2). Instead, put a ref on the element the markup is placed
  into and use `.children`:
  ```
  <group ref="steps">{children}</group>
  ... for s in steps.children { ... }
  ```
  (or the ref on the component's root, e.g. a quest's `<record>`). The error for `for s in children` in
  runtime code or a build says so.
- **Compile-time blueprint reading** (`x.tag`, `x.param`, stage 2's shallow prototype; `x is T` stays,
  as a static tag test): not needed. The terrain reads a road style through its per-area *instance* (late-placement
  revision 4, D4); measuring a dressing's prototype for the strip is internal to the compiler.
- With reading gone, the stage 2 question "should `{children}` reuse the draws of a loop over the same
  children" disappears (iterating in templating only places, wraps or passes on).

## Errors

- A blueprint type where an instance is passed: "`lamp` here is markup to place; for an existing element
  write `ref lamp`". The reverse: "`x` is an element in the world (`ref lamp`); only markup can be
  placed".
- Members on a blueprint: "`post` is markup to place, so it has no `lit` yet; give the placed element a
  `ref` and read that".

## Migration

std quests and helpers taking instances write `ref T`; probes and examples likewise; LANGUAGE.md §4,
CHECKER.md, SCRIPT.md (`for` over children), EXPANSION.md (compile-time reads). `T.all` and `take(T)` give
refs (accepted, user).

## Settled details

- ~~A list or record field holds one kind: blueprints or refs, not both.~~ Dropped (user,
  2026-12-03): a param, a list or a record field may hold both (`Item | ref Item`); a slip is caught
  where the value is used (CHECKER.md, "Blueprints and refs").
- `ref` on a component's root (`<record ref="steps">`) is the spelling for "my own placed children"
  (`steps.children`).
- No `x.tag`: `x is T` covers dispatch on a blueprint's type (one obvious way); revisit if a real need
  for the name as text appears.
