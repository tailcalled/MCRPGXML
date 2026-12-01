# Audit 2: the whole path a late-placed element would take (2026-12-01)

Read-only audit by an agent, redoing `index-audit.md` with a wider scope: every pass an element
goes through, from the checker to the build report. Line numbers as of 2026-12-01.

## Key reframing

The question is which passes run **before** the late-placement point and which **after**. In
revision 2's order (layout → terrain → positioned builds → late placement + light settle →
realize), that point falls between `t.settle(&mut layout)` (compile.rs:574) and `Switches::new`
(compile.rs:589).

- **After it:** `Switches::new`, `script::compile` (its own `Tree` and `Initial`), realize, the
  build report. Whole-tree passes; if late instances are **physically spliced into the `Instance`
  and `Placed` trees** by then, they need no per-element entry point and no `add()`.
- **Before it:** expansion, the sink checks, `Initial`, builds, measure, place, settle: each needs a
  way to re-enter for one subtree.

## Stages

| Stage | Before/after | Runs on one late subtree? (context) | Notes |
|---|---|---|---|
| Checker: resolution, types, slots | before (once) | N/A: a blueprint is source, checked once where written | nothing to run late |
| Checker: `#id` uniqueness (check/markup.rs:684-697) | before | N/A | duplicates from placing a blueprint many times are invisible; and an element written as a *value* can't have `id`/`ref` today (markup.rs:677-681) while the slot form can: contradicts revision 2's "same thing" |
| Checker: placement graph (check/events.rs:429, 658-727; one spawn 487; world ids 600-) | before | N/A | follows `el.children` only: misses element-valued attributes and what builds place (false "names nothing", blueprint placed N times not "many", `<road post={<road/>}>` recursion not caught) |
| Checker: unread lint, sources/purity, policies, compile-time fns | before | N/A | unaffected |
| Expansion (`Expander::element`, markup.rs:631-962; `component` 1066-1323) | before | **re-entry exists**: `pieces(&thunk.pieces, &thunk.env, parent, props, sibs, out)` (markup.rs:308), used for `{children}` | (1) blueprints are *erased* to `Value::Markup(count)` (eval.rs:142ff), so a positioned build can't get one back: keep thunks per `(path, param)`; (2) the build stage makes a fresh `Expander` (interp.rs:230), losing `static_inits`: keep one late expander alive (bags, `static_inits`, count, depth, blueprints) |
| Randomness, provenance, residuals | before | yes: draws continue from a bags copy in a fixed order | attachments already fork bags (build.rs:66-75); deterministic |
| Script items (`spawn_near`/`give`, markup.rs:1366-1437) | before | **precedent**: expanded at a site, stored aside, indexed into `Tree` later (tree.rs:60-73) | shows the side-store risk: `Initial` doesn't see them |
| Sink checks (`places::check`, expand/places.rs:22-29, 75-127) | before | yes, with a "Ctx at path" helper (~30 lines) and a shared `Initial` | builds its own `Initial` today |
| `reactive::Initial` (reactive.rs:49-82) | before (+ copies) | rebuild from the spliced root (O(n)); three copies stop mattering once trees are spliced | no `add()` needed |
| Build (`build::run`, build.rs:111-139) | before | yes, per instance | genuinely needs `Builds::add` (can't rebuild: would redraw everything) |
| Positioned builds (new) | at the point | needs the `Laid`/polyline contract and a `place(blueprint, pos, facing)` built-in | out of scope here |
| Measure (`Measurer::items`, layout/mod.rs:532-) | before | **only for simple blueprints** (builds, entities, blocks, groups): `m.items(inst)` + `place(...)` | context is ad hoc mutable flags (`stilts`, `underground`, `in_area`, `route_heading`, `frame`, `turn_ok`, `keep`, defaults, the attachment closure): a late `<building>` or area would diverge → restrict |
| Sibling/parent layout, `check_overlaps` | before | no, by design | replaced by the reserved-room check + overflow policy |
| `find_spawn` (layout/mod.rs:1544-1574) | before | re-run after the splice | a late `<spawn/>` moves the spawn and `frame_at` |
| Terrain units, sites, dig, profile | before | **no** (pieces matched by position) | late elements can't shape the ground (revision 2) |
| Light settle (`settle_free`, terrain/mod.rs:378-388) | at the point | **yes**, then `fit_containers` (whole-tree, cheap, idempotent) again | a dressing spilling outside its placer grows ancestors' boxes (feeds `inside` regions) |
| `Switches::new` | after | whole-tree over the spliced tree, unchanged | |
| Script `Tree`, statics, its `Initial`, every emit pass | after | whole-tree over the spliced tree, unchanged (emit passes are global and order-sensitive: they can't run "per element" anyway) | |
| Realize | after | unchanged over the spliced tree; a side list drawn last would break unit grouping and build-then-contents order | |
| Build report, `rmlc explain` | after / expansion only | report unchanged; explain never shows late elements (note) | |

*Update 2026-12-01:* the two checker rows are fixed: element values in markup may carry an `#id`
(never a `ref`), and the placement graph follows element values and param multiplicity
(docs/CHECKER.md, "Ids on element values", "The placement graph"). What `build` scripts place is
still not followed.

## The crux: ownership, not indexes

Splicing means changing `root` while `Layout<'t>` borrows it (`Placed.inst: &'t Instance`,
layout/mod.rs:261). After layout only `layout` still borrows it. Contained fix (~150-250 lines in
one place): clone `root`, splice late subtrees under their placers (own path segment, e.g.
`<placer>/late/...`), rebind `Placed` to the new root by path, rebuild `Initial`, re-run
`find_spawn` and `fit_containers`, continue. Alternative: `Placed.inst` as `Rc<Instance>` or an index
(mechanical, ~80 sites).

## Verdict

**The conclusion changes, in a useful direction.**
1. **The `add(instance, context)` convention is mostly unnecessary.** Items 14–26 of
   `index-audit.md` are built after the late point and work unchanged over spliced trees: no first-wins
   or ordering changes, and the direct-child-walk risk disappears (nothing on the side).
2. **Building `Initial` three times is not a prerequisite:** rebuild from the spliced root. Only
   `Builds` needs to append, and the sink check needs one re-entry with "Ctx at the placer".
3. **A single shared context walker is the wrong tool:** each pass carries different context; the
   re-entry points exist (`Expander::pieces`, `places::Walk::node`, the `build::run` body,
   `Measurer::items` + `place`, `settle_free`), missing two small helpers.

**Cost of full late placement** (state, handlers, reactivity), excluding the positioned-build contract:
resumable expansion ~200-400 lines; the late step in `compile_on` ~300-500; checker (placement graph
sees element values; the id/ref-on-value rule) ~100-200; tests. Total roughly **1,000-1,500 lines**,
smaller and more local than converting ~27 indexes.

**Hard either way:** blueprints whose measure needs ancestor layout context (restrict to builds,
entities, blocks, simple groups); a *reactive* placer (different late elements per state: switch-like,
not covered); late `#id`s and `<spawn/>` need late-time errors.

**Inert-props fallback: less attractive.** It still needs resumable expansion, kept blueprints,
`Builds::add`, measure/place/settle, plus new rejection checks, and a side list breaks realize's
unit grouping. Once the ~200-line splice is paid, everything after the late point gives state,
handlers, ids and reactivity for free; full placement costs only a little more (the "Ctx at path"
sink check, late uniqueness for ids and spawn, continuity of `static_inits`).

**Recommended shape:** splice into the real trees; re-enter only the pre-late stages; keep layout
and terrain whole-tree; keep the reactive positioned build as a separate, later problem.
