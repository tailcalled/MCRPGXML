//! Command facts: one tiny function for each thing the simulator assumes about single commands.
//! `scripts/net-server.sh` runs them on the real server and compares every score they leave with
//! what the simulator says (docs/SCRIPT.md, "The server run"). When the compiler starts to use a
//! command in a new way, add a fact here.
//!
//! In a fact's commands `&x` is a score of its own (`#<fact>.x facts`), `^x` a function of its own
//! (`facts:<fact>/x`; its first one is `facts:<fact>`), `tag=%` its own tag, `<m>` a new marker
//! with that tag and `<at>` the place they are summoned at.

use crate::datapack::{Datapack, Function, ResourceId};
use crate::version::commands as cmd;

/// The objective of the facts' scores.
pub const OBJECTIVE: &str = "facts";

pub struct Fact {
    pub name: &'static str,
    /// The functions: the first is the fact, the others it calls (`""` for the first).
    pub functions: &'static [(&'static str, &'static [&'static str])],
}

const fn fact(
    name: &'static str,
    functions: &'static [(&'static str, &'static [&'static str])],
) -> Fact {
    Fact { name, functions }
}

pub const FACTS: &[Fact] = &[
    // --- scores ---------------------------------------------------------------------------------
    fact(
        "compare_unset",
        &[(
            "",
            &[
                "scoreboard players set &zero 0",
                "execute store success score &lt run execute if score &never < &zero",
                "execute store success score &eq if score &never = &zero",
                "execute store success score &ge if score &zero >= &never",
                "execute store success score &both if score &never = &never2",
                "execute store success score &in if score &never matches ..0",
                "execute store success score &not_in unless score &never matches 0",
                "execute store success score &not_lt unless score &never < &zero",
            ],
        )],
    ),
    fact(
        "operation_on_unset",
        &[(
            "",
            &[
                "scoreboard players operation &a = &never",
                "execute store success score &source_made if score &never matches ..2147483647",
                "scoreboard players set &five 5",
                "scoreboard players operation &b += &five",
                "scoreboard players operation &c -= &five",
                "scoreboard players operation &d *= &five",
                "scoreboard players operation &e < &five",
                "scoreboard players operation &f > &five",
                "scoreboard players add &g 3",
                "scoreboard players remove &h 3",
                "scoreboard players operation &i /= &never3",
            ],
        )],
    ),
    fact(
        "no_such_objective",
        &[(
            "",
            &[
                "scoreboard players set &a 1",
                "execute store success score &set run scoreboard players set #n nowhere 3",
                "execute store success score &if_it if score #n nowhere matches 3",
                "execute store success score &unless_it unless score #n nowhere matches 3",
                "scoreboard players operation &a = #n nowhere",
                "execute store result score #n nowhere run scoreboard players add &a 1",
            ],
        )],
    ),
    fact(
        "arithmetic",
        &[(
            "",
            &[
                "scoreboard players set &a -7",
                "scoreboard players set &two 2",
                "scoreboard players set &zero 0",
                "scoreboard players operation &q = &a",
                "scoreboard players operation &q /= &two",
                "scoreboard players operation &m = &a",
                "scoreboard players operation &m %= &two",
                "scoreboard players set &z 9",
                "execute store success score &z_ok store result score &z_res run scoreboard players operation &z /= &zero",
                "execute store success score &y_ok run scoreboard players operation &z %= &zero",
                "scoreboard players set &min -2147483648",
                "scoreboard players set &minus -1",
                "scoreboard players operation &d = &min",
                "scoreboard players operation &d /= &minus",
                "scoreboard players operation &r = &min",
                "scoreboard players operation &r %= &minus",
                "scoreboard players set &max 2147483647",
                "scoreboard players add &max 1",
                "scoreboard players set &big 100000",
                "execute store result score &big_res run scoreboard players operation &big *= &big",
                "scoreboard players remove &min 1",
            ],
        )],
    ),
    fact(
        "result_of_a_score_command",
        &[(
            "",
            &[
                "execute store result score &set run scoreboard players set &a 12",
                "execute store result score &add run scoreboard players add &a 3",
                "execute store result score &op run scoreboard players operation &a += &a",
                "execute store result score &get run scoreboard players get &a",
                "execute store result score &reset run scoreboard players reset &a",
                "execute store success score &reset_again run scoreboard players reset &a",
                "scoreboard players set &none 5",
                "execute store result score &none run scoreboard players get &never",
                "scoreboard players set &none_ok 5",
                "execute store success score &none_ok run scoreboard players get &never",
            ],
        )],
    ),
    fact(
        "reset_then_read",
        &[(
            "",
            &[
                "scoreboard players set &a 4",
                "scoreboard players reset &a",
                "execute store success score &there if score &a matches ..2147483647",
                "scoreboard players add &a 1",
            ],
        )],
    ),
    // --- execute store --------------------------------------------------------------------------
    fact(
        "store_without_run",
        &[(
            "",
            &[
                "scoreboard players set &a 1",
                "execute store result score &yes if score &a matches 1",
                "execute store result score &no if score &a matches 2",
                "execute store success score &yes_ok if score &a matches 1",
                "execute store success score &no_ok if score &a matches 2",
                "execute store success score &last_fails if score &a matches 1 if score &a matches 2",
                "scoreboard players set &first_fails 5",
                "execute store success score &first_fails if score &a matches 2 if score &a matches 1",
                "scoreboard players set &count 5",
                "execute store result score &count if score &a matches 2 if entity @e[type=minecraft:marker,tag=%]",
            ],
        )],
    ),
    fact(
        "store_with_nobody_to_run",
        &[(
            "",
            &[
                "scoreboard players set &res 5",
                "scoreboard players set &ok 5",
                "execute store result score &res as @e[type=minecraft:marker,tag=%] run scoreboard players set &a 1",
                "execute store success score &ok as @e[type=minecraft:marker,tag=%] run scoreboard players set &a 1",
                "scoreboard players set &after 5",
                "execute as @e[type=minecraft:marker,tag=%] store result score &after run scoreboard players set &a 1",
                "scoreboard players set &cond 5",
                "execute store result score &cond if score &a matches 1 run scoreboard players set &a 1",
            ],
        )],
    ),
    fact(
        "store_for_several",
        &[(
            "",
            &[
                "<m>",
                "<m>",
                "<m>",
                "scoreboard players set &n 0",
                "execute store result score &res as @e[type=minecraft:marker,tag=%] run scoreboard players add &n 1",
                "execute store result score &count if entity @e[type=minecraft:marker,tag=%]",
                "execute store success score &ok if entity @e[type=minecraft:marker,tag=%]",
                "execute store result score &none if entity @e[type=minecraft:marker,tag=%,tag=other]",
            ],
        )],
    ),
    // --- functions and return -------------------------------------------------------------------
    fact(
        "function_without_return",
        &[
            (
                "",
                &[
                    "scoreboard players set &res 5",
                    "scoreboard players set &ok 5",
                    "execute store result score &res store success score &ok run function ^f",
                    "scoreboard players set &eres 5",
                    "execute store result score &eres run function ^empty",
                ],
            ),
            ("f", &["scoreboard players set &a 7"]),
            ("empty", &["execute if score &never matches 1 run return 3"]),
        ],
    ),
    fact(
        "return_values",
        &[
            (
                "",
                &[
                    "execute store result score &three store success score &three_ok run function ^three",
                    "execute store result score &zero store success score &zero_ok run function ^zero",
                    "execute store result score &fail store success score &fail_ok run function ^fail",
                    "execute store result score &chain run function ^chain",
                    "execute store result score &cmd run function ^command",
                    "scoreboard players set &bad 5",
                    "execute store result score &bad store success score &bad_ok run function ^bad",
                    "execute store result score &void store success score &void_ok run function ^void",
                ],
            ),
            (
                "three",
                &["return 3", "scoreboard players set &not_reached 1"],
            ),
            ("zero", &["return 0"]),
            ("fail", &["return fail"]),
            ("chain", &["return run function ^three"]),
            ("command", &["return run scoreboard players set &a 8"]),
            (
                "bad",
                &[
                    "return run scoreboard players operation &never /= &never2",
                    "scoreboard players set &after_bad 1",
                ],
            ),
            (
                "void",
                &[
                    "return run function ^nothing",
                    "scoreboard players set &after_void 1",
                ],
            ),
            ("nothing", &["scoreboard players set &a 9"]),
        ],
    ),
    fact(
        "return_from_a_condition",
        &[
            (
                "",
                &[
                    "execute store result score &r run function ^f",
                    "scoreboard players add &a 100",
                ],
            ),
            (
                "f",
                &[
                    "scoreboard players set &a 1",
                    "execute if score &a matches 2 run return 1",
                    "execute if score &a matches 1 run return run function ^g",
                    "scoreboard players set &not_reached 1",
                ],
            ),
            ("g", &["scoreboard players add &a 10", "return 4"]),
        ],
    ),
    fact(
        "return_for_several",
        &[
            (
                "",
                &[
                    "<m>",
                    "<m>",
                    "<m>",
                    "scoreboard players set &n 0",
                    "execute store result score &r run function ^f",
                    "execute store result score &g run function ^g",
                ],
            ),
            (
                "f",
                &[
                    "execute as @e[type=minecraft:marker,tag=%] run return run scoreboard players add &n 1",
                    "scoreboard players set &not_reached 1",
                ],
            ),
            (
                "g",
                &[
                    "execute as @e[type=minecraft:marker,tag=%] run return run function ^h",
                    "scoreboard players set &not_reached_g 1",
                ],
            ),
            (
                "h",
                &[
                    "scoreboard players add &n 10",
                    "return run scoreboard players get &n",
                ],
            ),
        ],
    ),
    // --- several entities -----------------------------------------------------------------------
    fact(
        "order_of_entities",
        &[
            (
                "",
                &[
                    "function ^make",
                    "function ^make",
                    "function ^make",
                    "scoreboard players set &seen 0",
                    "execute as @e[type=minecraft:marker,tag=%] run function ^see",
                    // The first goes, one more comes: still in the order they were made.
                    "execute as @e[type=minecraft:marker,tag=%,scores={facts=1}] run kill @s",
                    "function ^make",
                    "scoreboard players set &later 0",
                    "execute as @e[type=minecraft:marker,tag=%] run function ^see_later",
                ],
            ),
            (
                "make",
                &[
                    "scoreboard players add &made 1",
                    "execute in minecraft:overworld positioned <at> summon minecraft:marker run function ^made",
                ],
            ),
            (
                "made",
                &[
                    "tag @s add %",
                    "scoreboard players operation @s facts = &made",
                ],
            ),
            (
                "see",
                &[
                    "scoreboard players set &ten 10",
                    "scoreboard players operation &seen *= &ten",
                    "scoreboard players operation &seen += @s facts",
                ],
            ),
            (
                "see_later",
                &[
                    "scoreboard players set &ten 10",
                    "scoreboard players operation &later *= &ten",
                    "scoreboard players operation &later += @s facts",
                ],
            ),
        ],
    ),
    fact(
        "conditions_before_any_run",
        &[(
            "",
            &[
                "<m>",
                "<m>",
                "<m>",
                "scoreboard players set &n 0",
                "execute as @e[type=minecraft:marker,tag=%] if score &n matches 0 run scoreboard players add &n 1",
            ],
        )],
    ),
    fact(
        "one_after_the_other",
        &[
            (
                "",
                &[
                    "<m>",
                    "<m>",
                    "scoreboard players set &a 0",
                    "scoreboard players set &ten 10",
                    "execute as @e[type=minecraft:marker,tag=%] run function ^f",
                ],
            ),
            (
                "f",
                &[
                    "scoreboard players operation &a *= &ten",
                    "scoreboard players add &a 1",
                    "function ^g",
                    "scoreboard players operation &a *= &ten",
                    "scoreboard players add &a 3",
                ],
            ),
            (
                "g",
                &[
                    "scoreboard players operation &a *= &ten",
                    "scoreboard players add &a 2",
                ],
            ),
        ],
    ),
    fact(
        "gone_at_once",
        &[
            (
                "",
                &[
                    "<m>",
                    "<m>",
                    "execute as @e[type=minecraft:marker,tag=%] run function ^f",
                    "execute store result score &left if entity @e[type=minecraft:marker,tag=%]",
                ],
            ),
            // The first kills every one: the second was picked already and still runs.
            (
                "f",
                &[
                    "scoreboard players add &ran 1",
                    "execute store result score &seen if entity @e[type=minecraft:marker,tag=%]",
                    "kill @e[type=minecraft:marker,tag=%]",
                    "execute store success score &self if entity @s",
                    "scoreboard players set @s facts 3",
                    "execute store result score &own run scoreboard players get @s facts",
                ],
            ),
        ],
    ),
    fact(
        "tags",
        &[(
            "",
            &[
                "<m>",
                "<m>",
                "execute store result score &add run tag @e[type=minecraft:marker,tag=%] add facts_extra",
                "execute store success score &again run tag @e[type=minecraft:marker,tag=%] add facts_extra",
                "execute store result score &gone run tag @e[type=minecraft:marker,tag=%,limit=1] remove facts_extra",
                "execute store result score &left if entity @e[type=minecraft:marker,tag=%,tag=facts_extra]",
                "execute store result score &not if entity @e[type=minecraft:marker,tag=%,tag=!facts_extra]",
                "execute store success score &nobody run tag @e[type=minecraft:marker,tag=%,tag=other] add x",
            ],
        )],
    ),
    fact(
        "places",
        &[(
            "",
            &[
                "<m>",
                "execute store success score &near in minecraft:overworld positioned <at> if entity @e[type=minecraft:marker,tag=%,distance=..0.5]",
                "execute store success score &far in minecraft:overworld positioned <at> positioned ~2 ~ ~ if entity @e[type=minecraft:marker,tag=%,distance=..0.5]",
                "execute store success score &nether in minecraft:the_nether positioned <at> if entity @e[type=minecraft:marker,tag=%,distance=..0.5]",
                "execute store success score &nether_any in minecraft:the_nether if entity @e[type=minecraft:marker,tag=%]",
                "execute store success score &at_self as @e[type=minecraft:marker,tag=%] at @s if entity @e[type=minecraft:marker,tag=%,distance=..0.1]",
                "execute store success score &at_nobody at @e[type=minecraft:marker,tag=other] run scoreboard players set &ran 1",
                "kill @e[type=minecraft:marker,tag=%]",
            ],
        )],
    ),
    fact(
        "server_is_nobody",
        &[(
            "",
            &[
                "execute store success score &player if entity @s[type=minecraft:player]",
                "execute store success score &not unless entity @s[type=minecraft:player]",
                "execute store success score &self if entity @s",
                "scoreboard players set &score 5",
                "execute store success score &score run scoreboard players set @s facts 1",
            ],
        )],
    ),
    fact(
        "shown_to_nobody",
        &[(
            "",
            &[
                "execute store success score &tellraw run tellraw @a \"x\"",
                "execute store success score &title run title @a title \"x\"",
                "execute store success score &effect run effect give @a minecraft:speed 1",
                "execute store success score &sound run playsound minecraft:block.bell.use block @a",
                "execute store success score &clear run clear @a minecraft:stone 0",
                "execute store success score &give run give @a minecraft:stone 1",
                "execute store result score &players if entity @a",
            ],
        )],
    ),
    fact(
        "at_load",
        &[
            (
                "",
                &[
                    "schedule function ^later 3t append",
                    // (Set by the load function: `install`.)
                    "execute store result score &loaded run scoreboard players get &loaded",
                    "execute store result score &summon run scoreboard players get &summon",
                    "execute store result score &seen run scoreboard players get &seen",
                    "execute store result score &seen_new run scoreboard players get &seen_new",
                    "execute store result score &ran run scoreboard players get &ran",
                ],
            ),
            (
                "new",
                &["scoreboard players set &ran 1", "tag @s add at_load_new"],
            ),
            (
                "later",
                &[
                    "execute store result score &later if entity @e[type=minecraft:marker,tag=at_load]",
                    "execute store result score &later_new if entity @e[type=minecraft:marker,tag=at_load_new]",
                ],
            ),
        ],
    ),
    // --- time -----------------------------------------------------------------------------------
    fact(
        "scheduled",
        &[
            (
                "",
                &[
                    "scoreboard players set &a 0",
                    "scoreboard players set &ten 10",
                    "execute store result score &start run time query gametime",
                    "schedule function ^two 2t append",
                    "schedule function ^one 1t append",
                    "schedule function ^three 2t append",
                    "schedule function ^two 2t append",
                    "schedule function ^four 3t replace",
                    "schedule function ^four 4t replace",
                ],
            ),
            (
                "one",
                &[
                    "scoreboard players operation &a *= &ten",
                    "scoreboard players add &a 1",
                ],
            ),
            (
                "two",
                &[
                    "scoreboard players operation &a *= &ten",
                    "scoreboard players add &a 2",
                ],
            ),
            (
                "three",
                &[
                    "scoreboard players operation &a *= &ten",
                    "scoreboard players add &a 3",
                ],
            ),
            (
                "four",
                &[
                    "scoreboard players operation &a *= &ten",
                    "scoreboard players add &a 4",
                    "execute store result score &took run time query gametime",
                    "scoreboard players operation &took -= &start",
                    "scoreboard players reset &start",
                ],
            ),
        ],
    ),
    fact(
        "scheduled_before_the_tick_function",
        &[
            (
                "",
                &[
                    "scoreboard players operation &start = #ticks facts",
                    "schedule function ^later 3t append",
                ],
            ),
            (
                "later",
                &[
                    "scoreboard players operation &took = #ticks facts",
                    "scoreboard players operation &took -= &start",
                    "scoreboard players reset &start",
                ],
            ),
        ],
    ),
    // --- storage, macros ------------------------------------------------------------------------
    fact(
        "a_stack_in_storage",
        &[(
            "",
            &[
                "data modify storage facts:stack list set value []",
                "scoreboard players set &a 11",
                "data modify storage facts:stack list append value {}",
                "execute store result storage facts:stack list[-1].a int 1 run scoreboard players get &a",
                "data modify storage facts:stack list append value {a:22}",
                "execute store result score &top run data get storage facts:stack list[-1].a",
                "data remove storage facts:stack list[-1]",
                "execute store result score &under run data get storage facts:stack list[-1].a",
                "data remove storage facts:stack list[-1]",
                "scoreboard players set &empty 5",
                "execute store result score &empty run data get storage facts:stack list[-1].a",
                "execute store success score &gone run data remove storage facts:stack list[-1]",
                "execute store result score &length run data get storage facts:stack list",
            ],
        )],
    ),
    fact(
        "a_list_of_numbers",
        &[(
            "",
            &[
                "data modify storage facts:numbers list set value []",
                "data modify storage facts:numbers list append value 0",
                "scoreboard players set &a -5",
                "execute store result storage facts:numbers list[-1] int 1 run scoreboard players get &a",
                "data modify storage facts:numbers list append value 7",
                "execute store result score &last run data get storage facts:numbers list[-1]",
                "execute store result score &first run data get storage facts:numbers list[0]",
                "data remove storage facts:numbers list[-1]",
                "execute store result score &length run data get storage facts:numbers list",
            ],
        )],
    ),
    fact(
        "a_macro",
        &[
            (
                "",
                &[
                    "data modify storage facts:macro args set value {n:4,w:\"b\"}",
                    "execute store result score &r run function ^m with storage facts:macro args",
                    "scoreboard players set &bad 5",
                    "execute store success score &bad run function ^m with storage facts:macro other",
                ],
            ),
            ("m", &["$scoreboard players set &$(w) $(n)", "return 6"]),
        ],
    ),
    fact(
        "a_fixed_roll",
        &[("", &["execute store result score &r run random value 3..3"])],
    ),
    // --- the command limit ----------------------------------------------------------------------
    fact(
        "the_command_limit",
        &[
            (
                "",
                &[
                    "scoreboard players set &n 0",
                    "function ^loop",
                    "scoreboard players set &after 1",
                ],
            ),
            (
                "loop",
                &[
                    "# A comment is no command.",
                    "scoreboard players add &n 1",
                    "execute if score &n matches ..999999 run return run function ^loop",
                    "return 1",
                ],
            ),
        ],
    ),
];

impl Fact {
    /// Its functions, for markers at `at`.
    pub fn compile(&self, at: [f64; 3]) -> Vec<(ResourceId, Function)> {
        let at = cmd::pos(at);
        let marker = format!(
            "execute in minecraft:overworld run summon minecraft:marker {at} {{Tags:[\"{}\"]}}",
            self.name
        );
        let id = |part: &str| {
            let p = match part {
                "" => self.name.to_string(),
                p => format!("{}/{p}", self.name),
            };
            ResourceId::new("facts", &p).unwrap()
        };
        let mut out = Vec::new();
        for (part, lines) in self.functions {
            let mut f = Function::new();
            for l in *lines {
                let mut l = l.replace("<m>", &marker).replace("<at>", &at);
                l = l.replace("tag=%", &format!("tag={}", self.name));
                l = l.replace("add %", &format!("add {}", self.name));
                for (p, _) in self.functions.iter().filter(|(p, _)| !p.is_empty()) {
                    let word = |w: &str| match w.strip_prefix('^') {
                        Some(x) if x == *p => id(p).to_string(),
                        _ => w.to_string(),
                    };
                    l = l.split(' ').map(word).collect::<Vec<_>>().join(" ");
                }
                let score = |w: &str| match w.strip_prefix('&') {
                    Some(x) => format!("#{}.{x} {OBJECTIVE}", self.name),
                    None => w.to_string(),
                };
                f.cmd(l.split(' ').map(score).collect::<Vec<_>>().join(" "));
            }
            out.push((id(part), f));
        }
        out
    }

    /// Every score it may leave.
    pub fn scores(&self) -> Vec<String> {
        let mut out = std::collections::BTreeSet::new();
        for (_, lines) in self.functions {
            for w in lines.iter().flat_map(|l| l.split(' ')) {
                if let Some(x) = w.strip_prefix('&').filter(|x| !x.contains('$')) {
                    out.insert(format!("#{}.{x}", self.name));
                }
            }
        }
        out.into_iter().collect()
    }
}

/// Adds them all to the pack of the map `ns`, and what they need to its load and tick functions.
pub fn install(pack: &mut Datapack, ns: &str, at: [f64; 3]) {
    pack.function_mut(ResourceId::new(ns, "tick").unwrap())
        .cmd(format!("scoreboard players add #ticks {OBJECTIVE} 1"));
    let f = pack.function_mut(ResourceId::new(ns, "load").unwrap());
    f.cmd(cmd::objective_add(OBJECTIVE));
    // On the world's very first load, in the same chain that force-loads the chunk.
    let p = cmd::pos(at);
    f.cmd(format!(
        "execute store success score #at_load.loaded facts if loaded {} {} {}",
        at[0].floor(),
        at[1],
        at[2].floor()
    ));
    f.cmd(format!(
        "execute store success score #at_load.summon facts in minecraft:overworld run summon minecraft:marker {p} {{Tags:[\"at_load\"]}}"
    ));
    f.cmd(format!(
        "execute in minecraft:overworld positioned {p} summon minecraft:marker run function facts:at_load/new"
    ));
    f.cmd("execute store result score #at_load.seen facts if entity @e[type=minecraft:marker,tag=at_load]");
    f.cmd("execute store result score #at_load.seen_new facts if entity @e[type=minecraft:marker,tag=at_load_new]");
    for f in FACTS {
        for (id, fun) in f.compile(at) {
            pack.add_function(id, fun);
        }
    }
}
