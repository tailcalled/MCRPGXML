//! A tiny mcfunction interpreter for tests: runs the commands the script compiler emits, with
//! the scoreboard semantics of the 26.3 server (docs/research/minecraft-tech.md §16: 32-bit
//! wrapping, floor division and modulo, a failed `/=`/`%=` by zero leaving the score), so
//! tests can check what compiled code *does* without a server.
//!
//! It is strict about our own conventions: a function run through `return run function` must
//! end in an explicit `return` (the compiler's invariant), and anything it doesn't understand
//! panics. Effects (`tellraw`, `title`, `playsound`...) go to [`Sim::log`]. Players are names
//! with tags; selectors with positions match every player.

use std::collections::{BTreeMap, BTreeSet};

use crate::datapack::Datapack;

#[derive(Default)]
pub struct Sim {
    pub functions: BTreeMap<String, Vec<String>>,
    pub scores: BTreeMap<(String, String), i32>,
    pub players: Vec<(String, BTreeSet<String>)>,
    /// Each player's inventory: stacks of (item key, count); the first stack is in the main
    /// hand. A key is an item component's name or a vanilla id (see [`item_key`]).
    pub inventories: Vec<Vec<(String, i32)>>,
    pub log: Vec<String>,
    /// (due tick, function).
    pub scheduled: Vec<(u64, String)>,
    pub tick: u64,
    steps: usize,
}

/// What a command did to the function running it.
enum Flow {
    /// Went on; the command's result (`None`: it failed).
    Next(Option<i32>),
    /// `return`: the function ends with this value.
    Return(i32),
}

/// Most commands one top-level call may run (a hang guard for tests).
const MAX_STEPS: usize = 200_000;

impl Sim {
    pub fn new(pack: &Datapack) -> Sim {
        let mut s = Sim::default();
        for (id, f) in pack.functions() {
            s.functions.insert(id.to_string(), f.lines().to_vec());
        }
        s
    }

    pub fn join(&mut self, name: &str) -> usize {
        self.players.push((name.to_string(), BTreeSet::new()));
        self.inventories.push(Vec::new());
        self.players.len() - 1
    }

    /// Puts `n` of an item into a player's inventory (the first stack given is held).
    pub fn give(&mut self, player: usize, key: &str, n: i32) {
        self.inventories[player].push((key.to_string(), n));
    }

    /// How many of an item a player carries.
    pub fn count(&self, player: usize, key: &str) -> i32 {
        self.inventories[player]
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, n)| n)
            .sum()
    }

    /// `clear` on one player: removes up to `max` matching items (`0`: only counts).
    fn clear(&mut self, player: usize, key: &str, max: i32) -> i32 {
        if max == 0 {
            return self.count(player, key);
        }
        let mut taken = 0;
        for (k, n) in self.inventories[player].iter_mut() {
            if k == key && taken < max {
                let t = (*n).min(max - taken);
                *n -= t;
                taken += t;
            }
        }
        self.inventories[player].retain(|(_, n)| *n > 0);
        taken
    }

    pub fn score(&self, holder: &str, obj: &str) -> Option<i32> {
        self.scores
            .get(&(holder.to_string(), obj.to_string()))
            .copied()
    }

    pub fn set(&mut self, holder: &str, obj: &str, v: i32) {
        self.scores.insert((holder.to_string(), obj.to_string()), v);
    }

    /// Runs a function as `who` (a player index) or the server; its result.
    pub fn call(&mut self, id: &str, who: Option<usize>) -> Option<i32> {
        self.steps = 0;
        self.run_fn(id, who, false)
    }

    /// Advances `n` ticks, running scheduled functions as they come due.
    pub fn run_ticks(&mut self, n: u64) {
        for _ in 0..n {
            self.tick += 1;
            let due: Vec<String> = self
                .scheduled
                .iter()
                .filter(|(t, _)| *t <= self.tick)
                .map(|(_, f)| f.clone())
                .collect();
            self.scheduled.retain(|(t, _)| *t > self.tick);
            for f in due {
                self.call(&f, None);
            }
        }
    }

    fn run_fn(&mut self, id: &str, who: Option<usize>, must_return: bool) -> Option<i32> {
        let lines = self
            .functions
            .get(id)
            .unwrap_or_else(|| panic!("no function {id}"))
            .clone();
        for l in &lines {
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            if let Flow::Return(v) = self.run(l, who) {
                return Some(v);
            }
        }
        assert!(
            !must_return,
            "{id} ends without a `return` but is run by `return run function`"
        );
        None
    }

    fn selector(&self, sel: &str, who: Option<usize>) -> Vec<usize> {
        if let Some(rest) = sel.strip_prefix("@s") {
            return who
                .into_iter()
                .filter(|&w| self.matches_args(w, rest))
                .collect();
        }
        if sel == "@r" {
            // "One random player": the first, so tests are repeatable.
            return (0..self.players.len()).take(1).collect();
        }
        if let Some(rest) = sel.strip_prefix("@a") {
            let mut v: Vec<usize> = (0..self.players.len())
                .filter(|&p| self.matches_args(p, rest))
                .collect();
            if rest.contains("limit=1") {
                v.truncate(1);
            }
            return v;
        }
        panic!("selector {sel}");
    }

    fn matches_args(&self, p: usize, args: &str) -> bool {
        let args = args.trim_start_matches('[').trim_end_matches(']');
        args.split(',').filter(|a| !a.is_empty()).all(|a| {
            if let Some(t) = a.strip_prefix("tag=!") {
                !self.players[p].1.contains(t)
            } else if let Some(t) = a.strip_prefix("tag=") {
                self.players[p].1.contains(t)
            } else {
                true // positions, distance, type, limit
            }
        })
    }

    fn get(&self, h: &str, o: &str) -> Option<i32> {
        self.score(h, o)
    }

    fn run(&mut self, line: &str, who: Option<usize>) -> Flow {
        self.steps += 1;
        assert!(self.steps < MAX_STEPS, "too many commands (a loop?)");
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            ["scoreboard", "objectives", "add", ..] => Flow::Next(Some(1)),
            ["scoreboard", "players", "set", h, o, v] => {
                self.set(h, o, v.parse().unwrap());
                Flow::Next(Some(1))
            }
            ["scoreboard", "players", op @ ("add" | "remove"), h, o, v] => {
                let v: i64 = v.parse().unwrap();
                let cur = i64::from(self.get(h, o).unwrap_or(0));
                let n = if *op == "add" { cur + v } else { cur - v };
                self.set(h, o, n as i32);
                Flow::Next(Some(1))
            }
            ["scoreboard", "players", "reset", h, o] => {
                self.scores.remove(&(h.to_string(), o.to_string()));
                Flow::Next(Some(1))
            }
            ["scoreboard", "players", "operation", a, ao, op, b, bo] => {
                let x = self.get(a, ao).unwrap_or(0);
                let y = self.get(b, bo).unwrap_or(0);
                let r = match *op {
                    "=" => y,
                    "+=" => x.wrapping_add(y),
                    "-=" => x.wrapping_sub(y),
                    "*=" => x.wrapping_mul(y),
                    "/=" | "%=" if y == 0 => return Flow::Next(None),
                    "/=" => floor_div(x, y),
                    "%=" => floor_mod(x, y),
                    "<" => x.min(y),
                    ">" => x.max(y),
                    other => panic!("operation {other}"),
                };
                self.set(a, ao, r);
                Flow::Next(Some(r))
            }
            ["function", id] => match self.run_fn(id, who, false) {
                Some(v) => Flow::Next(Some(v)),
                None => Flow::Next(Some(0)),
            },
            ["return", v] => Flow::Return(v.parse().unwrap()),
            ["return", "run", ..] => {
                let rest = line.splitn(3, ' ').nth(2).unwrap();
                let must = rest.starts_with("function ");
                let r = if must {
                    let id = rest.trim_start_matches("function ");
                    self.run_fn(id, who, true)
                } else {
                    match self.run(rest, who) {
                        Flow::Next(r) => r,
                        Flow::Return(v) => Some(v),
                    }
                };
                Flow::Return(r.unwrap_or(0))
            }
            ["schedule", "function", id, t, mode @ ("append" | "replace")] => {
                let t: u64 = t.trim_end_matches('t').parse().unwrap();
                if *mode == "replace" {
                    self.scheduled.retain(|(_, f)| f != id);
                }
                self.scheduled.push((self.tick + t, id.to_string()));
                Flow::Next(Some(1))
            }
            ["clear", sel, pred, max] => {
                let key = item_key(pred);
                let max: i32 = max.parse().unwrap();
                let ps = self.selector(sel, who);
                let total: i32 = ps.into_iter().map(|p| self.clear(p, &key, max)).sum();
                // No player, or nothing matched: the command fails.
                Flow::Next((total > 0).then_some(total))
            }
            ["give", sel, .., count] => {
                let item = w[2..w.len() - 1].join(" ");
                let key = item_key(&item);
                let n: i32 = count.parse().unwrap();
                let ps = self.selector(sel, who);
                let any = !ps.is_empty();
                for p in ps {
                    self.give(p, &key, n);
                }
                Flow::Next(any.then_some(1))
            }
            ["random", "value", r] => {
                let (lo, _) = r.split_once("..").unwrap();
                Flow::Next(Some(lo.parse().unwrap()))
            }
            ["tag", sel, op, t] => {
                let ps = self.selector(sel, who);
                for p in ps {
                    if *op == "add" {
                        self.players[p].1.insert(t.to_string());
                    } else {
                        self.players[p].1.remove(*t);
                    }
                }
                Flow::Next(Some(1))
            }
            ["execute", ..] => self.execute(&line["execute ".len()..], who),
            [
                "tellraw" | "title" | "playsound" | "particle" | "spawnpoint" | "tp"
                | "advancement",
                ..,
            ] => {
                let who_name = who
                    .map(|w| self.players[w].0.clone())
                    .unwrap_or("server".into());
                self.log.push(format!("{who_name}: {line}"));
                Flow::Next(Some(1))
            }
            _ => panic!("sim doesn't know: {line}"),
        }
    }

    fn execute(&mut self, rest: &str, who: Option<usize>) -> Flow {
        let mut toks = rest.split(' ');
        let mut store: Option<(bool, String, String)> = None;
        let mut whos: Vec<Option<usize>> = vec![who];
        loop {
            let Some(t) = toks.next() else {
                // No `run`: the conditions are the result.
                let ok = !whos.is_empty();
                if let Some((_, h, o)) = &store {
                    self.set(h, o, i32::from(ok));
                }
                return Flow::Next(ok.then_some(1));
            };
            match t {
                "if" | "unless" => {
                    let neg = t == "unless";
                    let kind = toks.next().unwrap();
                    let ok = match kind {
                        "score" => {
                            let (h, o, op) = (
                                toks.next().unwrap(),
                                toks.next().unwrap(),
                                toks.next().unwrap(),
                            );
                            let x = self.get(h, o);
                            if op == "matches" {
                                let r = toks.next().unwrap();
                                x.is_some_and(|x| in_range(x, r))
                            } else {
                                let (b, bo) = (toks.next().unwrap(), toks.next().unwrap());
                                match (x, self.get(b, bo)) {
                                    (Some(x), Some(y)) => match op {
                                        "<" => x < y,
                                        "<=" => x <= y,
                                        "=" => x == y,
                                        ">" => x > y,
                                        ">=" => x >= y,
                                        o => panic!("compare {o}"),
                                    },
                                    _ => false,
                                }
                            }
                        }
                        "entity" => {
                            let sel = toks.next().unwrap();
                            !self.selector(sel, who).is_empty()
                        }
                        "items" => {
                            assert_eq!(toks.next(), Some("entity"));
                            let sel = toks.next().unwrap();
                            assert_eq!(toks.next(), Some("weapon.*"), "only hands are modelled");
                            let key = item_key(toks.next().unwrap());
                            self.selector(sel, who).into_iter().any(|p| {
                                self.inventories[p].first().is_some_and(|(k, _)| *k == key)
                            })
                        }
                        k => panic!("execute if {k}"),
                    };
                    if ok == neg {
                        whos.clear();
                    }
                }
                "store" => {
                    let what = toks.next().unwrap();
                    assert_eq!(toks.next(), Some("score"));
                    let (h, o) = (toks.next().unwrap(), toks.next().unwrap());
                    store = Some((what == "success", h.to_string(), o.to_string()));
                }
                "as" => {
                    let sel = toks.next().unwrap();
                    whos = whos
                        .iter()
                        .flat_map(|w| self.selector(sel, *w).into_iter().map(Some))
                        .collect();
                }
                "at" => {
                    toks.next();
                }
                "run" => {
                    let cmd: Vec<&str> = toks.collect();
                    let cmd = cmd.join(" ");
                    let mut last = None;
                    for w in whos.clone() {
                        match self.run(&cmd, w) {
                            Flow::Return(v) => return Flow::Return(v),
                            Flow::Next(r) => last = r,
                        }
                    }
                    if let Some((success, h, o)) = &store {
                        let v = if *success {
                            i32::from(last.is_some())
                        } else {
                            last.unwrap_or(0)
                        };
                        self.set(h, o, v);
                    }
                    return Flow::Next(last);
                }
                other => panic!("execute {other}"),
            }
        }
    }
}

/// The item an item predicate or item argument means: the component name in its
/// `custom_data` (`*[minecraft:custom_data~{rml:{item:"x"}}]`, `id[...custom_data={rml:{item:
/// "x"}}]`), else the id before `[` (a vanilla item).
pub fn item_key(s: &str) -> String {
    if let Some(i) = s.find("item:\"") {
        let rest = &s[i + 6..];
        return rest[..rest.find('"').unwrap()].to_string();
    }
    s.split('[').next().unwrap().to_string()
}

fn in_range(x: i32, r: &str) -> bool {
    match r.split_once("..") {
        None => x == r.parse::<i32>().unwrap(),
        Some((lo, hi)) => {
            (lo.is_empty() || x >= lo.parse::<i32>().unwrap())
                && (hi.is_empty() || x <= hi.parse::<i32>().unwrap())
        }
    }
}

/// Java's `Math.floorDiv` / `Math.floorMod` on ints (what scoreboard `/=` and `%=` do;
/// `MIN / -1` wraps to `MIN`).
fn floor_div(x: i32, y: i32) -> i32 {
    i64::from(x).div_euclid(i64::from(y)) as i32
        - i32::from(y < 0 && i64::from(x).rem_euclid(i64::from(y)) != 0)
}

fn floor_mod(x: i32, y: i32) -> i32 {
    (i64::from(x) - i64::from(y) * i64::from(floor_div(x, y))) as i32
}

impl Sim {
    /// The chat lines (`tellraw`) and titles logged so far, as plain text with the scores
    /// they show *now* (check right after the command ran): `who: text`.
    pub fn said(&self) -> Vec<String> {
        self.log
            .iter()
            .filter_map(|l| {
                let (who, cmd) = l.split_once(": ")?;
                let w: Vec<&str> = cmd.splitn(3, ' ').collect();
                let comp = match w.as_slice() {
                    ["tellraw", _, c] => *c,
                    ["title", _, rest] => rest.split_once(' ')?.1,
                    _ => return None,
                };
                Some(format!("{who}: {}", self.render(comp)))
            })
            .collect()
    }

    /// A text component (the subset the compiler writes) as plain text.
    pub fn render(&self, comp: &str) -> String {
        let mut p = Json {
            s: comp.as_bytes(),
            i: 0,
        };
        let v = p.value();
        let mut out = String::new();
        self.render_value(&v, &mut out);
        out
    }

    fn render_value(&self, v: &JsonV, out: &mut String) {
        match v {
            JsonV::Str(s) => out.push_str(s),
            JsonV::List(xs) => xs.iter().for_each(|x| self.render_value(x, out)),
            JsonV::Obj(kv) => {
                let get = |k: &str| kv.iter().find(|(a, _)| a == k).map(|(_, v)| v);
                if let Some(JsonV::Str(t)) = get("text") {
                    out.push_str(t);
                } else if let Some(JsonV::Obj(s)) = get("score") {
                    let f = |k: &str| match s.iter().find(|(a, _)| a == k) {
                        Some((_, JsonV::Str(x))) => x.clone(),
                        _ => String::new(),
                    };
                    let v = self.score(&f("name"), &f("objective")).unwrap_or(0);
                    out.push_str(&v.to_string());
                }
            }
        }
    }
}

enum JsonV {
    Str(String),
    List(Vec<JsonV>),
    Obj(Vec<(String, JsonV)>),
}

struct Json<'s> {
    s: &'s [u8],
    i: usize,
}

impl Json<'_> {
    fn peek(&self) -> u8 {
        self.s[self.i]
    }

    fn value(&mut self) -> JsonV {
        match self.peek() {
            b'"' => JsonV::Str(self.string()),
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                while self.peek() != b']' {
                    v.push(self.value());
                    if self.peek() == b',' {
                        self.i += 1;
                    }
                }
                self.i += 1;
                JsonV::List(v)
            }
            b'{' => {
                self.i += 1;
                let mut v = Vec::new();
                while self.peek() != b'}' {
                    let k = self.string();
                    assert_eq!(self.peek(), b':');
                    self.i += 1;
                    v.push((k, self.value()));
                    if self.peek() == b',' {
                        self.i += 1;
                    }
                }
                self.i += 1;
                JsonV::Obj(v)
            }
            c => panic!("text component: unexpected {}", c as char),
        }
    }

    fn string(&mut self) -> String {
        assert_eq!(self.peek(), b'"');
        self.i += 1;
        let mut out = Vec::new();
        while self.peek() != b'"' {
            if self.peek() == b'\\' {
                self.i += 1;
                out.push(match self.peek() {
                    b'n' => b'\n',
                    c => c,
                });
            } else {
                out.push(self.peek());
            }
            self.i += 1;
        }
        self.i += 1;
        String::from_utf8(out).unwrap()
    }
}
