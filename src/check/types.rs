//! The checker's types, and the one subtyping rule (`fits`).
//!
//! Element kinds (`Room`, `Prop`...) are declared in the prelude; every kind fits `Element`.
//! A kind may declare one parent kind (`native kind Area: Region;`): it fits wherever it or an
//! ancestor is expected. [`KindTree`] keeps each kind's ancestors as a bit set, so `fits` and
//! `join` stay cheap.
//! An element value may also know which component it is (`Elem { comp: Some(..) }`, so
//! `lighthouse.light_beacon()` finds the component's `pub fn`) and which element it is (`el`,
//! so `#biscuit.find` finds the quest's steps). Neither matters for fitting except `comp`
//! when a type names a specific component (not expressible in source yet).
//!
//! Numbers: `int` fits `real` (the value is widened exactly, ×100 in fixed point); never the
//! reverse. That is the only conversion besides string literals adapting to enums, registry ids
//! and event names (docs/CHECKER.md, "Numbers").

use crate::syntax::ast::NodeId;
use crate::syntax::source::FileId;
use crate::version::registries::RegistryKind;

/// A component (user, native element, vanilla signature) or a test, by index into `Env::comps`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct CompId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct EnumId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct StyleId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PropId(pub u32);

/// A native function or method, by index into `Env::native_fns`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct NativeFnId(pub u32);

/// An element kind, by index into `Env::kinds`. Index 0 is `Element`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct KindId(pub u16);

impl KindId {
    pub const ELEMENT: KindId = KindId(0);
}

/// The kinds' parents. Kinds come only from the prelude, a few dozen at most, so each kind's
/// ancestors (itself included) fit in one `u64`.
#[derive(Clone, Debug, Default)]
pub struct KindTree {
    parent: Vec<Option<KindId>>,
    up: Vec<u64>,
}

impl KindTree {
    /// The most kinds a tree holds.
    pub const MAX: usize = 64;

    /// Adds the next kind (its id is the number of kinds so far), under `parent` (an earlier
    /// kind). `Element` (id 0) is everyone's root and never needs naming as a parent.
    pub fn push(&mut self, parent: Option<KindId>) -> KindId {
        let id = self.parent.len();
        assert!(id < Self::MAX, "too many element kinds");
        let parent = parent.filter(|p| p.0 != 0 && (p.0 as usize) < id);
        let mut up = 1u64 << id;
        if let Some(p) = parent {
            up |= self.up[p.0 as usize];
        }
        self.parent.push(parent);
        self.up.push(up);
        KindId(id as u16)
    }

    /// The parent kind `k` declares (`Element` is implicit and not listed).
    pub fn parent(&self, k: KindId) -> Option<KindId> {
        self.parent.get(k.0 as usize).copied().flatten()
    }

    /// Whether `k` is `of` or one of its subkinds. Every kind is an `Element`.
    pub fn is_sub(&self, k: KindId, of: KindId) -> bool {
        k == of
            || of == KindId::ELEMENT
            || self
                .up
                .get(k.0 as usize)
                .is_some_and(|u| (of.0 as usize) < Self::MAX && u & (1u64 << of.0) != 0)
    }

    /// `k` and its ancestors, most specific first (`Element` not included unless `k` is it).
    pub fn chain(&self, k: KindId) -> Vec<KindId> {
        let mut v = vec![k];
        let mut at = k;
        while let Some(p) = self.parent(at) {
            v.push(p);
            at = p;
        }
        v
    }

    /// The kinds directly or indirectly under `k`, in declaration order.
    pub fn subkinds(&self, k: KindId) -> Vec<KindId> {
        (0..self.up.len())
            .map(|i| KindId(i as u16))
            .filter(|&s| s != k && k != KindId::ELEMENT && self.is_sub(s, k))
            .collect()
    }

    /// Whether a value of type `actual` may go where `expected` is wanted.
    pub fn fits(&self, actual: &Ty, expected: &Ty) -> bool {
        use Ty::*;
        match (actual, expected) {
            (a, e) if a.is_lenient() || e.is_lenient() => true,
            (Int, Real) => true,
            (NoneLit, Opt(_)) => true,
            (Opt(a), Opt(e)) => self.fits(a, e),
            (Union(ts), e) => ts.iter().all(|t| self.fits(t, e)),
            (a, Opt(e)) => self.fits(a, e),
            (a, Union(es)) => es.iter().any(|e| self.fits(a, e)),
            (List(a), List(e)) => self.fits(a, e),
            (Elem(a), Elem(e)) => {
                a.is_ref == e.is_ref
                    && self.is_sub(a.kind, e.kind)
                    && (e.comp.is_none() || a.comp == e.comp)
            }
            (Fn(_), Fn(_)) => true,
            (a, e) => a == e,
        }
    }

    /// The common type of two branches (`if`, `|`, list items), if there is one. Two element
    /// types of different kinds give their union (`Area | Landform`), or the wider one when one
    /// fits the other; one component's elements keep the component (its `pub fn`s).
    pub fn join(&self, a: &Ty, b: &Ty) -> Option<Ty> {
        use Ty::*;
        if a.is_lenient() {
            return Some(b.clone());
        }
        if b.is_lenient() {
            return Some(a.clone());
        }
        match (a, b) {
            (Int, Real) | (Real, Int) => Some(Real),
            (NoneLit, t) | (t, NoneLit) => Some(Ty::opt(t.clone())),
            (Elem(x), Elem(y)) if x == y => Some(a.clone()),
            (Elem(x), Elem(y)) if x.kind == y.kind && x.is_ref == y.is_ref => Some(Elem(ElemTy {
                kind: x.kind,
                comp: if x.comp == y.comp { x.comp } else { None },
                el: None,
                is_ref: x.is_ref,
            })),
            _ if self.fits(a, b) => Some(b.clone()),
            _ if self.fits(b, a) => Some(a.clone()),
            // Markup and elements in the world have no common type of their own (one that was
            // declared to hold both, `Item | ref Item`, holds each).
            _ if is_elements(a) && is_elements(b) && refs_of(a) != refs_of(b) => None,
            _ if is_elements(a) && is_elements(b) => Some(self.element_union(a, b)),
            _ => None,
        }
    }

    /// The union of two element types: every alternative of either, without the ones another
    /// alternative already covers; a union of one is that type.
    fn element_union(&self, a: &Ty, b: &Ty) -> Ty {
        let mut alts: Vec<Ty> = Vec::new();
        for t in a.alternatives().into_iter().chain(b.alternatives()) {
            let t = match t {
                Ty::Elem(e) => Ty::Elem(ElemTy {
                    el: None,
                    ..e.clone()
                }),
                t => t.clone(),
            };
            if alts.iter().any(|x| self.fits(&t, x)) {
                continue;
            }
            alts.retain(|x| !self.fits(x, &t));
            alts.push(t);
        }
        if alts.len() == 1 {
            alts.pop().expect("one")
        } else {
            Ty::Union(alts)
        }
    }

    /// The union of element types, as [`KindTree::join`] makes it: `Unknown` if any is
    /// lenient, `None` for none at all.
    pub fn union_of(&self, ts: &[Ty]) -> Option<Ty> {
        let mut acc: Option<Ty> = None;
        for t in ts {
            if t.is_lenient() {
                return Some(Ty::Unknown);
            }
            acc = Some(match acc {
                None => t.clone(),
                Some(a) => self
                    .join(&a, t)
                    .unwrap_or_else(|| self.element_union(&a, t)),
            });
        }
        acc
    }
}

/// Whether `t` is an element type or a union of them (nothing else).
pub fn is_elements(t: &Ty) -> bool {
    !t.alternatives().is_empty() && t.alternatives().iter().all(|t| matches!(t, Ty::Elem(_)))
}

/// Whether the element types in `t` are instances (`ref T`): `Some(true)` if all are,
/// `Some(false)` if none is (blueprints), `None` if `t` mixes them or holds no element type.
pub fn refs_of(t: &Ty) -> Option<bool> {
    let mut out = None;
    for a in t.alternatives() {
        if let Ty::Elem(e) = a {
            match out {
                None => out = Some(e.is_ref),
                Some(r) if r != e.is_ref => return None,
                _ => {}
            }
        }
    }
    out
}

/// Whether `t` may be an instance (`is_ref`) or a blueprint (not): some alternative is. A
/// mixed type (`Item | ref Item`) may be either.
pub fn may_be(t: &Ty, is_ref: bool) -> bool {
    t.alternatives()
        .iter()
        .any(|a| matches!(a, Ty::Elem(e) if e.is_ref == is_ref))
}

/// `t` with every element type in it an instance (`is_ref`) or a blueprint, through lists
/// and optionals.
pub fn with_refs(t: &Ty, is_ref: bool) -> Ty {
    match t {
        Ty::Elem(e) => Ty::Elem(ElemTy {
            is_ref,
            ..e.clone()
        }),
        Ty::Union(ts) => Ty::Union(ts.iter().map(|t| with_refs(t, is_ref)).collect()),
        Ty::List(t) => Ty::List(Box::new(with_refs(t, is_ref))),
        Ty::Opt(t) => Ty::Opt(Box::new(with_refs(t, is_ref))),
        t => t.clone(),
    }
}

/// One element in the source: `(file, element node)`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct ElementRef {
    pub file: FileId,
    pub node: NodeId,
}

/// A function a call or a handler binding refers to.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum FnRef {
    /// A `fn` of a component.
    User(CompId, String),
    Native(NativeFnId),
    /// A method of a placeholder (accepts anything).
    Unknown,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ElemTy {
    pub kind: KindId,
    pub comp: Option<CompId>,
    pub el: Option<ElementRef>,
    /// An instance (`ref T`: an element in the world, from a `ref`, an `#id`, `T.all`,
    /// `x.children`), where `false` is a blueprint (`T`: markup to place). The two never fit
    /// each other (docs/CHECKER.md, "Blueprints and refs").
    pub is_ref: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Ty {
    Int,
    Real,
    Bool,
    Text,
    Duration,
    Size,
    /// What a statement-like call returns.
    Unit,
    /// A Minecraft id: `Block`, `ItemType`, `EntityType`, `Sound`, `Particle`, `EffectType`, `Biome`.
    Id(RegistryKind),
    /// An event name (`sim.emitted(shrine, "lit")`).
    Event,
    Enum(EnumId),
    Style,
    List(Box<Ty>),
    Opt(Box<Ty>),
    Union(Vec<Ty>),
    Elem(ElemTy),
    /// A built-in opaque type (`Party`, `Box`...), by index into `Env::opaque`.
    Opaque(u16),
    /// `a..b`: iterable in `for`.
    Range,
    /// A record type as a value (`quest` in `quest.all`): the component rooted in `<record>`.
    Records(CompId),
    Fn(FnRef),
    /// The literal `none` before it meets an expected `T?`.
    NoneLit,
    /// A placeholder: fits everything, has every member.
    Unknown,
    /// Already reported: fits everything, so one mistake gives one error.
    Error,
}

impl Ty {
    pub fn kind(k: KindId) -> Ty {
        Ty::Elem(ElemTy {
            kind: k,
            comp: None,
            el: None,
            is_ref: false,
        })
    }

    /// What an empty `<group>` holds: no element at all, the union of no types. It fits
    /// anywhere (every one of its no alternatives does) and joins to the other side.
    pub fn nothing() -> Ty {
        Ty::Union(Vec::new())
    }

    pub fn is_lenient(&self) -> bool {
        matches!(self, Ty::Unknown | Ty::Error)
    }

    pub fn opt(t: Ty) -> Ty {
        match t {
            Ty::Opt(_) | Ty::Unknown | Ty::Error => t,
            t => Ty::Opt(Box::new(t)),
        }
    }

    /// The element type a list (or optional, or single) slot holds.
    pub fn slot_elem(&self) -> Ty {
        match self {
            Ty::List(t) | Ty::Opt(t) => t.slot_elem(),
            t => t.clone(),
        }
    }

    /// The alternatives of a union (flattening optionals), or just this type.
    pub fn alternatives(&self) -> Vec<&Ty> {
        match self {
            Ty::Union(ts) => ts.iter().flat_map(|t| t.alternatives()).collect(),
            Ty::Opt(t) => t.alternatives(),
            t => vec![t],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(n: u16) -> Ty {
        Ty::kind(KindId(n))
    }

    /// Element 0; 1..=5 flat; Region 6 with Area 7 and Landform 8 under it; Cave 9 under Area.
    fn tree() -> KindTree {
        let mut t = KindTree::default();
        for _ in 0..7 {
            t.push(None);
        }
        t.push(Some(KindId(6)));
        t.push(Some(KindId(6)));
        t.push(Some(KindId(7)));
        t
    }

    fn comp(kind: u16, c: u32) -> Ty {
        Ty::Elem(ElemTy {
            kind: KindId(kind),
            comp: Some(CompId(c)),
            el: None,
            is_ref: false,
        })
    }

    #[test]
    fn int_widens_to_real_but_not_back() {
        let t = tree();
        assert!(t.fits(&Ty::Int, &Ty::Real));
        assert!(!t.fits(&Ty::Real, &Ty::Int));
        assert_eq!(t.join(&Ty::Int, &Ty::Real), Some(Ty::Real));
    }

    #[test]
    fn kinds_fit_themselves_element_and_unions() {
        let t = tree();
        assert!(t.fits(&k(3), &k(3)));
        assert!(!t.fits(&k(3), &k(4)));
        assert!(t.fits(&k(3), &Ty::kind(KindId::ELEMENT)));
        assert!(t.fits(&k(3), &Ty::Union(vec![k(4), k(3)])));
        assert!(t.fits(
            &Ty::List(Box::new(k(3))),
            &Ty::List(Box::new(Ty::Union(vec![k(3), k(4)])))
        ));
        assert!(!t.fits(&Ty::Union(vec![k(3), k(5)]), &Ty::Union(vec![k(3), k(4)])));
    }

    #[test]
    fn a_kind_fits_where_an_ancestor_is_expected() {
        let t = tree();
        assert!(t.fits(&k(7), &k(6)), "Area is a Region");
        assert!(t.fits(&k(9), &k(6)), "grandchild");
        assert!(t.fits(&k(8), &Ty::Union(vec![k(6), k(2)])));
        assert!(!t.fits(&k(6), &k(7)), "a Region isn't an Area");
        assert!(!t.fits(&k(8), &k(7)), "siblings");
        assert!(t.fits(&comp(7, 4), &k(6)));
        assert_eq!(t.chain(KindId(9)), vec![KindId(9), KindId(7), KindId(6)]);
        assert_eq!(t.subkinds(KindId(6)), vec![KindId(7), KindId(8), KindId(9)]);
        assert_eq!(t.parent(KindId(7)), Some(KindId(6)));
        assert_eq!(t.parent(KindId(6)), None);
    }

    #[test]
    fn join_of_kinds_is_a_union_or_the_ancestor() {
        let t = tree();
        assert_eq!(t.join(&k(7), &k(8)), Some(Ty::Union(vec![k(7), k(8)])));
        assert_eq!(t.join(&k(7), &k(6)), Some(k(6)), "the wider one");
        assert_eq!(t.join(&k(9), &k(6)), Some(k(6)));
        assert_eq!(t.join(&k(2), &k(3)), Some(Ty::Union(vec![k(2), k(3)])));
        // A third alternative joins the union; one it already covers doesn't.
        let u = t.join(&k(2), &k(3)).unwrap();
        assert_eq!(t.join(&u, &k(4)), Some(Ty::Union(vec![k(2), k(3), k(4)])));
        assert_eq!(t.join(&u, &k(3)), Some(u.clone()));
        // A union that a wider kind covers collapses to it.
        assert_eq!(t.join(&Ty::Union(vec![k(7), k(8)]), &k(6)), Some(k(6)));
        assert_eq!(t.join(&k(2), &Ty::Int), None);
        assert_eq!(
            t.union_of(&[k(7), k(8), k(7)]),
            Some(Ty::Union(vec![k(7), k(8)]))
        );
        assert_eq!(t.union_of(&[k(7), Ty::Unknown]), Some(Ty::Unknown));
        assert_eq!(t.union_of(&[]), None);
    }

    #[test]
    fn join_keeps_one_component() {
        let t = tree();
        let a = Ty::Elem(ElemTy {
            kind: KindId(7),
            comp: Some(CompId(4)),
            el: Some(ElementRef {
                file: FileId(0),
                node: NodeId(1),
            }),
            is_ref: false,
        });
        let b = Ty::Elem(ElemTy {
            el: Some(ElementRef {
                file: FileId(0),
                node: NodeId(2),
            }),
            ..match &a {
                Ty::Elem(e) => e.clone(),
                _ => unreachable!(),
            }
        });
        assert_eq!(t.join(&a, &b), Some(comp(7, 4)), "two lighthouses");
        assert_eq!(t.join(&comp(7, 4), &comp(7, 5)), Some(k(7)));
        assert_eq!(
            t.join(&comp(7, 4), &comp(8, 5)),
            Some(Ty::Union(vec![comp(7, 4), comp(8, 5)]))
        );
    }

    #[test]
    fn none_needs_an_optional() {
        let t = tree();
        assert!(t.fits(&Ty::NoneLit, &Ty::opt(Ty::Duration)));
        assert!(!t.fits(&Ty::NoneLit, &Ty::Duration));
        assert!(t.fits(&Ty::Duration, &Ty::opt(Ty::Duration)));
        assert_eq!(
            t.join(&Ty::NoneLit, &Ty::Int),
            Some(Ty::Opt(Box::new(Ty::Int)))
        );
    }

    #[test]
    fn placeholders_fit_everything() {
        let t = tree();
        assert!(t.fits(&Ty::Unknown, &Ty::Int));
        assert!(t.fits(&Ty::Text, &Ty::Unknown));
        assert_eq!(t.join(&Ty::Unknown, &Ty::Bool), Some(Ty::Bool));
    }
}
