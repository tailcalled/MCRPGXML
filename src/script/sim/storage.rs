//! Command storage in the simulator: numbers, text, lists and compounds, with the paths and
//! commands the compiler uses (`a.b`, `list[0]`, `list[-1].x`).

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Nbt {
    Int(i32),
    Text(String),
    List(Vec<Nbt>),
    Compound(BTreeMap<String, Nbt>),
}

impl Nbt {
    /// Numbers, quoted text, lists and compounds as written in a command.
    pub fn parse(s: &str) -> Nbt {
        let mut p = Parser(s.trim());
        let v = p.value();
        assert!(p.0.trim().is_empty(), "nbt: {s}");
        v
    }

    /// What `data get` gives: a number, or how long it is.
    pub fn number(&self) -> i32 {
        match self {
            Nbt::Int(n) => *n,
            Nbt::Text(t) => t.chars().count() as i32,
            Nbt::List(l) => l.len() as i32,
            Nbt::Compound(c) => c.len() as i32,
        }
    }

    /// As a macro argument.
    pub fn macro_text(&self) -> String {
        match self {
            Nbt::Int(n) => n.to_string(),
            Nbt::Text(t) => t.clone(),
            v => panic!("a macro argument that is {v:?}"),
        }
    }
}

struct Parser<'s>(&'s str);

impl Parser<'_> {
    fn eat(&mut self, c: char) -> bool {
        let t = self.0.trim_start();
        match t.strip_prefix(c) {
            Some(r) => {
                self.0 = r;
                true
            }
            None => false,
        }
    }

    fn value(&mut self) -> Nbt {
        if self.eat('{') {
            let mut c = BTreeMap::new();
            while !self.eat('}') {
                let (k, rest) = self.0.split_once(':').expect("nbt: a key");
                self.0 = rest;
                c.insert(k.trim().trim_matches('"').to_string(), self.value());
                self.eat(',');
            }
            return Nbt::Compound(c);
        }
        if self.eat('[') {
            let mut l = Vec::new();
            while !self.eat(']') {
                l.push(self.value());
                self.eat(',');
            }
            return Nbt::List(l);
        }
        if self.eat('"') {
            let end = self.0.find('"').expect("nbt: the end of a text");
            let t = self.0[..end].to_string();
            self.0 = &self.0[end + 1..];
            return Nbt::Text(t);
        }
        let end = self.0.find([',', '}', ']']).unwrap_or(self.0.len());
        let n = self.0[..end].trim();
        self.0 = &self.0[end..];
        Nbt::Int(n.parse().unwrap_or_else(|_| panic!("nbt: {n}")))
    }
}

/// One step of a path: a field, or an element (from the end if negative).
enum Step<'p> {
    Field(&'p str),
    At(i32),
}

fn steps(path: &str) -> Vec<Step<'_>> {
    let mut out = Vec::new();
    for part in path.split('.') {
        let (name, rest) = part.split_at(part.find('[').unwrap_or(part.len()));
        out.push(Step::Field(name));
        for i in rest.split('[').skip(1) {
            out.push(Step::At(
                i.trim_end_matches(']').parse().expect("nbt: an index"),
            ));
        }
    }
    out
}

fn index(i: i32, len: usize) -> Option<usize> {
    let i = if i < 0 { i + len as i32 } else { i };
    usize::try_from(i).ok().filter(|i| *i < len)
}

/// Every storage, by id.
#[derive(Clone, Debug, Default)]
pub struct Storage(BTreeMap<String, Nbt>);

impl Storage {
    pub fn get(&self, id: &str, path: &str) -> Option<&Nbt> {
        steps(path)
            .iter()
            .try_fold(self.0.get(id)?, |v, s| match (v, s) {
                (Nbt::Compound(c), Step::Field(f)) => c.get(*f),
                (Nbt::List(l), Step::At(i)) => l.get(index(*i, l.len())?),
                _ => None,
            })
    }

    /// The place at `path`, its compounds made as needed; `None` if it can't be there.
    fn place(&mut self, id: &str, path: &str) -> Option<&mut Nbt> {
        let empty = || Nbt::Compound(BTreeMap::new());
        let root = self.0.entry(id.to_string()).or_insert_with(empty);
        steps(path).iter().try_fold(root, |v, s| match (v, s) {
            (Nbt::Compound(c), Step::Field(f)) => {
                Some(c.entry(f.to_string()).or_insert_with(empty))
            }
            (Nbt::List(l), Step::At(i)) => {
                let i = index(*i, l.len())?;
                l.get_mut(i)
            }
            _ => None,
        })
    }

    /// Whether it could be set.
    pub fn set(&mut self, id: &str, path: &str, v: Nbt) -> bool {
        let at = self.place(id, path);
        at.map(|p| *p = v).is_some()
    }

    pub fn append(&mut self, id: &str, path: &str, v: Nbt) -> bool {
        match self.place(id, path) {
            Some(Nbt::List(l)) => l.push(v),
            // A list that isn't there yet.
            Some(p) if *p == Nbt::Compound(BTreeMap::new()) => *p = Nbt::List(vec![v]),
            _ => return false,
        }
        true
    }

    pub fn remove(&mut self, id: &str, path: &str) -> bool {
        if self.get(id, path).is_none() {
            return false;
        }
        let cut = path.rfind(['.', '[']).filter(|_| path.contains(['.', '[']));
        let (head, last) = match cut {
            Some(i) => (&path[..i], &path[i..]),
            None => ("", path),
        };
        let parent = match head {
            "" => self.0.get_mut(id),
            h => self.place(id, h),
        };
        match parent {
            Some(Nbt::Compound(c)) => c.remove(last.trim_start_matches('.')).is_some(),
            Some(Nbt::List(l)) => {
                let i = last.trim_matches(['[', ']']).parse().unwrap();
                index(i, l.len()).map(|i| l.remove(i)).is_some()
            }
            _ => false,
        }
    }
}
