# Writing a map well

How an RML map project is laid out, and the one obvious way to do the common things. `docs/reference.md` is the
language; `rmlc api` lists the library. Code blocks marked `rml` are complete files that `rmlc check` accepts (a test
runs them); `rml error` blocks show a mistake.

## 1. Project layout

```
my_map/
  map.rml             the root: imports, then the one component whose root is <map>
  lib.rml             what several files share: properties, enums, styles, items, props
  quests.rml          what many files name by #id: the main quest, placed once by the map
  areas/
    harbour.rml       one component per area (its root an <area>, or a landform round one),
    old_mine.rml        with that area's people, buildings and local components below it
  tests/
    shrine.rml        probe maps: a small <map> placing one thing to build and look at
```

- **One file per area or region.** The area's component comes first, then the components only it uses. A component
  two areas use moves to `lib.rml` (a large map splits it: `lib/items.rml`, `lib/props.rml`).
- **The root file** is short: imports, the map component (`<map title=...>` with its areas in road order, map-wide
  properties and styles on `<map>`), and the map's own handlers of events the areas pass on.
- **Imports**: every file imports what it uses, nothing more: `std/` first, then `lib.rml`, then other files. Imports
  aren't passed on, so an area that names `#main_quest` imports `quests.rml` itself. Say why on the import line when it
  isn't obvious. Files never import upward (an area never imports the map), so there are no cycles. Don't use `as`
  aliases unless two files declare one name.
- **Tests**: `tests/` holds probe maps, each a root file with its own `<map>` that places what it tests
  (`rmlc build tests/shrine.rml --out out/shrine`, then `rmlc render` or play it). Write the in-game checks beside
  what they check as `// Smoke: run CMD` and `// Smoke: expect COND` lines; `scripts/smoke-test.sh --map
  tests/shrine.rml --steps` runs them on a server. `test "..." { }` declarations aren't run by anything: don't write
  them.

### Names
- Files: `snake_case.rml`, named after the area or what they hold.
- Components: `snake_case` nouns for what the thing is in the world (`wayshrine`, `valve_chamber`, `murk_warden`).
  Never the name of a vanilla id (`bell`, `door`): yours would hide it.
- An NPC is a component named after them, whose root entity has the same `ref`, so lines read `mira: "...";`.
- Ids: `snake_case` nouns, set only on things placed once (`#main_quest`, `#pips_house`, `#fen_shrine`).
- State: what is true of the thing (`lit`, `drained`, `met`, `lamps_lit`); enums and their types `PascalCase`, their
  values `snake_case` (`enum Ending { beacon, bell }`).
- Events: past tense of what happened (`lit`, `rung`, `fallen`, `opened`).

### Comments
- Every component starts with a comment saying what it is in the world and what a player does with it.
- A function with a policy says why that policy, in one line.
- Say what the code is for, never its history.

### Working
- `rmlc check map.rml` after every change: names, types, warnings. `rmlc build` prints the checker's diagnostics too,
  then its own (layout, runtime limits).
- `rmlc explain map.rml --out tree.txt`, then search it, to see the expanded tree and where each value came from.
- `rmlc render map.rml --out render/` draws `top.png` and `oblique.png` to look at.
- `rmlc build --debug` adds a debug book for play-testing.

## 2. Idioms

### A conversation
One `exclusive fn talk()` bound to the NPC's `talk`. Branch on state and quests; ask with `choose`; repeat a question
with a loop. The NPC stands still and can't be hurt because it says so.

```rml
// Mira the chandler. She sends the players after her father, with his lantern.
component mira() {
    <villager ref="mira" name="Mira" profession="librarian" ai={false} invulnerable on:talk={talk}/>

    state met: bool = false;
    state sent: bool = false;

    // `exclusive`: one conversation at a time; whoever talks to her while she waits for an answer
    // is asked too.
    exclusive fn talk() {
        if sent {
            mira: "Keep that flame close.";
            return;
        }
        if !met {
            met = true;
            mira: "You're the apprentices? He said you'd come.";
        }
        let asking = true;
        while asking {
            asking = false;
            choose {
                "We're going after him." => {
                    sent = true;
                    party.give(lantern);
                    mira: "Then take his lantern. Don't drop it in a bog.";
                },
                "What is the Murk?" => {
                    mira: "Fog that thinks.";
                    asking = true;
                },
                "Not yet." => {},
            }
        }
    }
}
```

### A quest
Use std's `<quest>`. A side quest sits inside the NPC who gives it; a quest many files talk about goes in `quests.rml`
with an `id`, placed once by the map, together with the state its steps watch. Steps complete themselves through
`done={...}` where a condition says it; the rest are advanced from the script that knows.

```rml
import "std/quests.rml";

// The main quest and what its steps watch; the map places it once.
component main_quest() {
    <quest id="road_dark" title="The Road Gone Dark" main active>
        <step ref="ask" done={party.has(lantern)}>"Ask Mira about Oswin."</step>
        <step ref="shrines" done={lamps_lit >= 3}>"Relight the wayshrines."</step>
        <step ref="beacon">"Climb Gull's Tooth."</step>
    </quest>

    state lamps_lit: int = 0;

    // A wayshrine on the road was relit (the map calls this when one says `lit`).
    pub fn lamp_lit() {
        lamps_lit += 1;
        party.title("The Murk recedes", subtitle: "{lamps_lit} of 3 lamps burn");
    }
}

component lighthouse_door() -> Prop {
    <lever on:use={reach}/>
    fn reach() {
        if #road_dark.beacon.active { #road_dark.advance(); }
    }
}
```

### A locked door and its key
An item component for the key; the door is an iron door whose `open` follows state, opened by whoever holds the key.

```rml
component cellar_key() -> Item {
    <tripwire_hook name="Cellar Key">
        <lore>"Stamped: CELLAR"</lore>
    </tripwire_hook>
}

// The cellar door: it opens for whoever holds the cellar key, and stays open.
component cellar_door() -> Prop {
    <iron_door open={opened} on:use={try_open}/>

    state opened: bool = false;

    fn try_open() {
        if opened { return; }
        if player.holds(cellar_key) {
            opened = true;
            player.actionbar("The key turns.");
        } else {
            player.actionbar("Locked. It needs a key.");
        }
    }
}
```

A chest stays shut the same way: `<chest id="oswins_chest" locked>` and `#oswins_chest.locked = false;` from the script
that decides. Don't lock players in with `lock_doors()`: in multiplayer it shuts out whoever is still on the way.

### A place that changes with state
Keep the state where the change starts, pass the look down as an inherited property computed from it, and let every
component inside read the property. Markup and builds reading it are built both ways and swapped in the world.

```rml
inherit property gloom: real = 0.0;   // 0 normal, 1 drowned in fog

// Reeds: cobwebs while the gloom lies on the land, flowers once it lifts.
component tangle() -> Prop {
    fn build(box: Box) {
        for x in 0..4 {
            if chance(0.5) {
                box.set(x, 0, 0, if gloom > 0.5 { "cobweb" } else { "blue_orchid" });
            }
        }
    }
}

// Shades walk only while the gloom lies here.
component shades() {
    {% if gloom > 0.5 %}
    <spawner respawn={45s} leash={16}>
        {% for i in 0..2 %}<zombie name="Murk Shade"/>{% endfor %}
    </spawner>
    {% endif %}
}

// The fen: dark until its shrine is lit.
component fen() {
    <area gloom={if cleansed { 0.0 } else { 1.0 }}>
        <tangle side="left"/>
        <shades/>
        <lever side="right" on:use={cleanse}/>
    </area>

    state cleansed: bool = false;

    fn cleanse() {
        cleansed = true;
        party.say("The fog thins.");
    }
}
```

Read only `bool` and enum values in a build that changes (an `int` there is an error); branch on them with `if`.

### Things along a road
Set the `road.*` properties on the map or an area; for more, a `<road>` with `<along>`s.

```rml
import "std/places.rml";
import "std/roads.rml";

component lantern_road() {
    <map title="Lantern Road" road.thing={<lamppost/>} road.every={20} road.side="alternate">
        <area length={60}>
            <milestone side="right">"Thornbury, 1 league"</milestone>
        </area>
        <area road={<road border="stone_bricks"><along every={12}><bench/></along></road>}>
            <well side="left"/>
        </area>
    </map>
}
```

### A village
Std's `<village>`: a `<square>` first, then the buildings (biggest are placed first, all facing the square), a gate
`at="road_exit"`. Put it on a `<hill>` for a village above the road. Look comes from a style on the village or the map.

```rml
import "std/buildings.rml";
import "std/places.rml";

style timber {
    palette.wall: "spruce_planks",
    palette.frame: "stripped_dark_oak_log",
    palette.roof: "dark_oak_stairs",
    palette.path: "dirt_path",
}

// Thornbury: a palisaded village on a hill above the road.
component thornbury() {
    <area style={timber}>
        <hill rise={8}>
            <village walls="palisade" clutter={0.5}>
                <square>
                    <well at="center"/>
                    <notice_board><notice>"Fresh bread at the inn."</notice></notice_board>
                </square>
                <tavern name="The Crooked Lantern" residents={3}/>
                <smithy/>
                {% for i in 0..3~5 %}<cottage residents={1~2}/>{% endfor %}
                <gate at="road_exit"/>
            </village>
        </hill>
    </area>
}
```

### A boss fight
A `dormant` entity with a `ref`, woken once when players enter its room (a state guards it); health scaled to the
party on waking; phases in a `concurrent` `hurt` handler; a summoning loop started with `fork`; `death` emits an event
for the area.

```rml
// The Warden: wakes when the players reach the lamp room, calls shades, falls in three phases.
component warden() {
    <skeleton ref="boss" name="The Warden" max_health={120} dormant bossbar="white"
              on:hurt={hurt} on:death={died}>
        <stone_sword slot="mainhand"/>
    </skeleton>

    state phase: int = 1;
    state max_hp: int = 120;

    pub fn wake() {
        let players = party.size();
        if players > 4 { players = 4; }
        max_hp = 50 + 70 * players;
        boss.set_max_health(max_hp);
        boss.wake();
        fork summon();
    }

    // `concurrent`: every hit counts, also while the Warden speaks.
    concurrent fn hurt() {
        if phase == 1 && boss.health < max_hp * 2 / 3 {
            phase = 2;
            boss: "Closer, little flames.";
        } else if phase == 2 && boss.health < max_hp / 3 {
            phase = 3;
            boss.teleport_to(boss.room.random_edge());
        }
    }

    // `exclusive`: one rhythm of summoning, however often it is started.
    exclusive fn summon() {
        while boss.alive {
            wait if phase == 3 { 15s } else { 25s };
            if boss.alive { spawn_near(boss, <zombie name="Shade"/>); }
        }
    }

    fn died() { emit fallen; }
}

// The lamp room at the top of the tower: the arena.
component lamp_room() {
    <room on:enter={arrive}>
        <warden ref="warden" at="center"/>
    </room>

    state woken: bool = false;

    fn arrive() {
        if woken { return; }
        woken = true;
        warden.wake();
    }
}
```

### Events from deep inside
`emit` in the small component, `bubble name;` in each component between it and the one that handles it, `on name { }`
there (usually the map). Pass a value with the event rather than calling up into the map.

## 3. Pitfalls

- **A property nothing declares does nothing**: `light="none"`, `time="dusk"`, `weather="rain"`, `trees=...` are
  placeholders (a warning). Declare your own with `inherit property` and read it in your components.
- **Text passed to a function is dropped at runtime** (a build warning): write the line where it is said, or pass an
  enum and branch. `quest.hint(...)` does nothing for this reason; use `party.say(...)`.
- **Declared but not working**: `cutscene { }`, `camera`, `party.fade_out/fade_in`, `swing()`, `loot=`; `walk_to`
  teleports. Don't build a scene on them.
- **Items are bare names in scripts**: `player.holds(cellar_key)`, not `"cellar_key"`. A ref, param, state or local
  with an item's name (`ref="lantern"`) hides that item in its component: name refs after their role (`ref="ask"`).
- **`player` after a wait** may have left: `player?.give(x)`. In `pub fn`s, `when` blocks and custom-event handlers too.
- **Code that waits needs a policy**; a line of dialogue waits. A talk handler is `exclusive`. Code that only comes back
  to itself without waiting (recursion, a one-shot `when`) needs none.
- **`wait` durations are known when compiled**: `wait if hard { 8s } else { 15s };`, not `wait n * 1s;`.
- **Runtime state is `int`, `real`, `bool` or an enum**: a `text` state is dropped; use an enum.
- **An `id` inside a component** limits it to one placement; use `ref` for things inside reusable components.
- **Events stop at a component's edge**: an area that doesn't `bubble lit;` keeps its shrine's `lit` from the map.
  Built-in events too: `on use` as a member hears every lever and door of the component's markup (take the one
  pulled: `on use(l: ref Prop)`) and each component placed there as a whole (its root), but not what is inside
  such a component unless it says `bubble use;`.
  A click on an area, a building, a floor or a room counts only where `on:use` is bound on it.
- **`side` belongs to roads**: inside a room, a square or a building, use `at` (`at="wall"`, `at="center"`). Written
  where nothing reads it, it is a build error.
- **An area's `length` must fit its contents**; when the build says how much is missing, raise it or leave it out.
- **Lists at runtime**: loop over `T.all` or `x.children` only; for what a component was given, put a `ref` on the
  element that places `{children}` and loop over its `.children`.
- **Not every value can be watched**: `player.holds(x)`, `party.near(...)`, `party.any(...)` work in handlers, not in a
  `when` or reactive markup (an error). Watch `party.has(x)` or state instead.
- **A rider outlives its mob**: call `x.remove_riders()` in the mob's `on:death`.
- **`hurt` is checked every 5 ticks**: several hits between checks are one event; compare `boss.health` against
  thresholds rather than counting hits.

```rml error
// Wrong: `bell` is a vanilla block, so this component places itself.
component bell() -> Prop {
    <bell on:use={ring}/>
    fn ring() { party.say("Dong."); }
}
component belfry() {
    <map title="Belfry"><area><bell/></area></map>
}
```

```rml error
// Wrong: talking waits, so `talk` needs a policy (`exclusive`).
component guard() {
    <villager ref="guard" name="Guard" ai={false} invulnerable on:talk={talk}/>
    fn talk() { guard: "Halt."; }
}
```
