//! The kept programs: `tests/scripts/*.rml`, one small program per file with what has to come out
//! (docs/SCRIPT.md, "Kept programs"). Shrunk findings and hand-written ones look the same.
//!
//! A file holds a component named after it, rooted in a `<record>`, and these comment lines:
//! ```text
//! // run: 0 alex go            (before tick 1, Alex calls `go`; the others: `bo`, `server`)
//! // run: 3 bo leave           (after tick 3)
//! // run: 4 alex answer Yes    (picks an option)
//! // ticks: 10                 (how long it is watched; default 40)
//! // expect: t=12 done=1       (its states at the end, as scores)
//! // says: bo: Yes             (every chat line, in order, with who got it; `// says nothing`)
//! // todo: ...                 (what the current compiler gets wrong; see `super::REWRITTEN`)
//! ```

use std::path::PathBuf;

use super::judge::{Case, ROLLS, Verdict, compare, left_out, loaded, meant};
use super::program::{Act, PLAYERS, Run};
use crate::check::{Checked, check};
use crate::reference::Rolls;

pub struct Kept {
    pub name: String,
    pub text: String,
    runs: Vec<Run>,
    ticks: u64,
    expect: Vec<(String, i32)>,
    says: Option<Vec<(usize, String)>>,
    pub todo: Option<String>,
}

pub fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/scripts")
}

fn who(name: &str) -> Option<usize> {
    let p = PLAYERS.iter().position(|p| *p == name);
    assert!(p.is_some() || name == "server", "nobody is called {name}");
    p
}

impl Kept {
    pub fn parse(name: &str, text: &str) -> Kept {
        let mut k = Kept {
            name: name.into(),
            text: text.into(),
            runs: Vec::new(),
            ticks: 40,
            expect: Vec::new(),
            says: None,
            todo: None,
        };
        for l in text.lines() {
            let Some(l) = l.strip_prefix("// ") else {
                continue;
            };
            if l == "says nothing" {
                k.says = Some(Vec::new());
                continue;
            }
            let Some((key, v)) = l.split_once(": ") else {
                continue;
            };
            match key {
                "run" => {
                    let w: Vec<&str> = v.splitn(4, ' ').collect();
                    let what = match w[2] {
                        "leave" => Act::Leave,
                        "answer" => Act::Answer(w[3].into()),
                        f => Act::Call(f.into()),
                    };
                    k.runs.push(Run {
                        tick: w[0].parse().unwrap(),
                        who: who(w[1]),
                        what,
                    });
                }
                "ticks" => k.ticks = v.parse().unwrap(),
                "expect" => k.expect.extend(v.split(' ').map(|p| {
                    let (n, v) = p.split_once('=').unwrap();
                    (n.to_string(), v.parse().unwrap())
                })),
                "says" => {
                    let (p, t) = v.split_once(": ").unwrap();
                    let line = (who(p).unwrap(), t.to_string());
                    k.says.get_or_insert_default().push(line);
                }
                "todo" => k.todo = Some(v.into()),
                _ => {}
            }
        }
        k
    }
}

pub fn all() -> Vec<Kept> {
    let mut out: Vec<Kept> = std::fs::read_dir(folder())
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "rml"))
        .map(|p| {
            let name = p.file_stem().unwrap().to_str().unwrap().to_string();
            Kept::parse(&name, &std::fs::read_to_string(&p).unwrap())
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The map all of these are in, each under an alias (they may use the same names).
fn check_map(kept: &[&Kept]) -> Checked {
    let mut main = String::new();
    let mut uses = String::new();
    for k in kept {
        main.push_str(&format!("import \"{0}.rml\" as {0};\n", k.name));
        uses.push_str(&format!("<{0}.{0}/>", k.name));
    }
    main.push_str(&format!(
        "component m() {{ <map title=\"T\"><area length={{20}}>{uses}</area></map> }}"
    ));
    let mut read = |p: &std::path::Path| {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        match kept.iter().find(|k| k.name == stem) {
            Some(k) => Ok(k.text.clone()),
            None if stem == "main" => Ok(main.clone()),
            None => Err(std::io::ErrorKind::NotFound.into()),
        }
    };
    check(crate::syntax::load_with(
        std::path::Path::new("main.rml"),
        &mut read,
    ))
}

/// Judges them in one map: the reference against what the file says, then the compiled code
/// against the reference. `Err` if the map can't be built.
fn judge_together(kept: &[&Kept]) -> Result<Vec<Verdict>, String> {
    let ck = check_map(kept);
    if ck.errors() > 0 {
        return Err(ck.program.render_diagnostics());
    }
    let ex = crate::expand::expand_map(&ck, 0);
    let mut out = Vec::new();
    let mut cases = Vec::new();
    for k in kept {
        let case = Case::new(&ex, &k.name, &k.runs, k.ticks);
        let m = meant(&ck, &ex, &case, Rolls::Low, false);
        let m = m.unwrap_or_else(|h| panic!("{}: the reference stops: {h:?}", k.name));
        let last = m.states.last().unwrap();
        for (n, want) in &k.expect {
            let of = |(i, s): &(String, String)| *i == case.inst && s == n;
            let i = case.states.iter().position(of);
            let i = i.unwrap_or_else(|| panic!("{}: no state `{n}`", k.name));
            assert_eq!(last[i], *want, "{}: `{n}`, says the reference", k.name);
        }
        if let Some(says) = &k.says {
            assert_eq!(m.chat, *says, "{}: the chat, says the reference", k.name);
        }
        cases.push(case);
    }
    let c = crate::compile::compile_flat(&ck, 0).map_err(|ds| {
        let d: Vec<String> = ds.iter().map(|d| d.render(&ck.program.sources)).collect();
        d.join("")
    })?;
    let bases = ROLLS.map(|r| loaded(&ck, &ex, &c, r));
    for (k, case) in kept.iter().zip(&cases) {
        let missing = c.diagnostics.iter().filter(|d| left_out(d)).find(|d| {
            let file = d.span.map(|s| ck.program.sources.get(s.file).path.clone());
            file.is_some_and(|p| p.file_stem().is_some_and(|s| *s == *k.name))
        });
        out.push(match missing {
            Some(d) => Verdict::Unsupported(d.message.clone()),
            None => compare(&ck, &ex, &bases, case),
        });
    }
    Ok(out)
}

/// The verdict on each; one that keeps the others from being compiled fails alone.
pub fn judge_all(kept: &[Kept]) -> Vec<Verdict> {
    let all: Vec<&Kept> = kept.iter().collect();
    if let Ok(v) = judge_together(&all) {
        return v;
    }
    let alone = |k: &Kept| match judge_together(&[k]) {
        Ok(mut v) => v.remove(0),
        Err(e) => Verdict::Invalid(e),
    };
    kept.iter().map(alone).collect()
}
