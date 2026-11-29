//! The checker's types, and the one subtyping rule (`fits`).
//!
//! Element kinds (`Room`, `Prop`...) are declared in the prelude; every kind fits `Element`.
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
        })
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

/// Whether a value of type `actual` may go where `expected` is wanted.
pub fn fits(actual: &Ty, expected: &Ty) -> bool {
    use Ty::*;
    match (actual, expected) {
        (a, e) if a.is_lenient() || e.is_lenient() => true,
        (Int, Real) => true,
        (NoneLit, Opt(_)) => true,
        (Opt(a), Opt(e)) => fits(a, e),
        (Union(ts), e) => ts.iter().all(|t| fits(t, e)),
        (a, Opt(e)) => fits(a, e),
        (a, Union(es)) => es.iter().any(|e| fits(a, e)),
        (List(a), List(e)) => fits(a, e),
        (Elem(a), Elem(e)) => {
            (e.kind == KindId::ELEMENT || a.kind == e.kind)
                && (e.comp.is_none() || a.comp == e.comp)
        }
        (Fn(_), Fn(_)) => true,
        (a, e) => a == e,
    }
}

/// The common type of two branches (`if`, `|`, list items), if there is one.
pub fn join(a: &Ty, b: &Ty) -> Option<Ty> {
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
        (Elem(x), Elem(y)) if x.kind != y.kind => Some(Ty::kind(KindId::ELEMENT)),
        (Elem(x), Elem(y)) if x != y => Some(Ty::kind(x.kind)),
        _ if fits(a, b) => Some(b.clone()),
        _ if fits(b, a) => Some(a.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(n: u16) -> Ty {
        Ty::kind(KindId(n))
    }

    #[test]
    fn int_widens_to_real_but_not_back() {
        assert!(fits(&Ty::Int, &Ty::Real));
        assert!(!fits(&Ty::Real, &Ty::Int));
        assert_eq!(join(&Ty::Int, &Ty::Real), Some(Ty::Real));
    }

    #[test]
    fn kinds_fit_themselves_element_and_unions() {
        assert!(fits(&k(3), &k(3)));
        assert!(!fits(&k(3), &k(4)));
        assert!(fits(&k(3), &Ty::kind(KindId::ELEMENT)));
        assert!(fits(&k(3), &Ty::Union(vec![k(4), k(3)])));
        assert!(fits(
            &Ty::List(Box::new(k(3))),
            &Ty::List(Box::new(Ty::Union(vec![k(3), k(4)])))
        ));
        assert!(!fits(
            &Ty::Union(vec![k(3), k(5)]),
            &Ty::Union(vec![k(3), k(4)])
        ));
    }

    #[test]
    fn none_needs_an_optional() {
        assert!(fits(&Ty::NoneLit, &Ty::opt(Ty::Duration)));
        assert!(!fits(&Ty::NoneLit, &Ty::Duration));
        assert!(fits(&Ty::Duration, &Ty::opt(Ty::Duration)));
        assert_eq!(
            join(&Ty::NoneLit, &Ty::Int),
            Some(Ty::Opt(Box::new(Ty::Int)))
        );
    }

    #[test]
    fn placeholders_fit_everything() {
        assert!(fits(&Ty::Unknown, &Ty::Int));
        assert!(fits(&Ty::Text, &Ty::Unknown));
        assert_eq!(join(&Ty::Unknown, &Ty::Bool), Some(Ty::Bool));
    }
}
