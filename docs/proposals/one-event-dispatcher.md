# Proposal: one dispatcher for built-in and custom events (2026-12-08)

Status: **accepted** (user, 2026-12-08); **applied** 2026-12-10 (LANGUAGE.md decision log, "one dispatcher", with what was decided while applying it).

## Why

Each event has two halves in the compiler:
1. **Detection**, how it starts: `use`/`talk` through a click box and a hidden advancement, `hurt`/`death`/`enter`/
   `leave`/`tick` by polling, custom events at an `emit`. These must differ.
2. **Dispatch**, who hears it. Custom events walk out of the tree at compile time from the emitter (bindings on the
   way, the component's members, further with `bubble`); built-in events only start the handlers bound on the element
   itself. This difference has no reason: when a built-in is detected, the firing element is known exactly (each
   click box has its own function), which is all the custom walk needs.

## Decided

- **One dispatcher.** "Event X fired at element P": find the receivers by the custom events' walk, for both kinds. The
  built-ins' own dispatch is deleted. Detection stays as it is.
- **Built-in events bubble** like custom ones: through the markup of the component the element is in, to that
  component's `on` members, and out of the component only with `bubble X;`.
- **A member `on X { }` is a handler on the component's root**: it hears the root's own events (`on talk` in an NPC
  component whose root is the villager), events bubbling up from inside the component, and the broadcasts (`start`,
  `join`), which reach every component as today.
- **The source is passed as a parameter**, as bindings already do: a handler may take the firing element first,
  `on use(x: ref Prop) { if x == valve { ... } }`, then a prefix of the event's values.
- **Nothing catches an event.** Neither bindings nor members stop it; the component boundary does, unless `bubble`.
  (The reference's "that component's `on` members catch it" is reworded to say so.)
- **Custom events may use a built-in's name** (user, 2026-12-08). There are no declarations, and one component may already emit
  one name with different values; a built-in `talk` is just one more sender of `talk`. A handler must fit every sender
  that reaches it, by the prefix rule, as today for custom events.
- Bindings take a function, not a call (`on:use={pull}`, not `{pull(l)}`), unchanged.

## Consequences

- Batch A's interim errors "`on use` as a member never runs" and "`bubble use` does nothing" go: both become meaningful.
- The checker's event inference (batch A, `Checked::sends`) covers built-ins that bubble out with `bubble`.
- The gallery gets an exhibit: a component with a few levers and one `on use(x)` member reacting to whichever was
  pulled.
