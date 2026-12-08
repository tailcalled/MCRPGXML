//! Declarations and scopes: the prelude's natives, every file's components, enums, styles,
//! properties and tests, and which of them each file can see.
//!
//! A file sees its own declarations first, then those of the files it imports without `as`
//! (only their *own* declarations: imports are not re-exported), then the prelude. Two imports
//! declaring the same name is fine until the name is used; then it is an error asking for an
//! `as` import. `import "x.rml" as lamp;` makes x's declarations reachable only as `lamp.name`.

use std::collections::BTreeMap;
use std::path::Path;

use super::suggest;
use super::types::*;
use super::{Checker, PRELUDE_PATH};
use crate::syntax::ast::{self, Item, Member, NativeKind, Registry, TypeKind};
use crate::syntax::diag::Diagnostic;
use crate::syntax::lexer::is_script_keyword;
use crate::syntax::source::{FileId, Span};
use crate::version::registries::RegistryKind;

/// Attribute names with a fixed meaning; no component may declare a param with these names.
pub const FIXED_ATTRS: [&str; 4] = ["ref", "id", "slot", "style"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    User,
    Native,
    Vanilla(Registry),
    Test,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ParamSig {
    pub name: String,
    pub ty: Ty,
    pub has_default: bool,
    pub span: Option<Span>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct FnSig {
    pub params: Vec<ParamSig>,
    pub ret: Ty,
}

#[derive(Clone, PartialEq, Debug)]
pub struct UserFn {
    pub public: bool,
    /// `static fn`: of the component type (LANGUAGE.md §5).
    pub is_static: bool,
    pub sig: FnSig,
    pub span: Span,
}

#[derive(Clone, PartialEq, Debug)]
pub struct StateInfo {
    pub ty: Ty,
    pub span: Span,
    /// `pub state`: readable from outside (never assignable there).
    pub public: bool,
    /// `static state`: one copy per map.
    pub is_static: bool,
}

/// A `[pub] let name: T = value;` member: a read-only value computed when read.
#[derive(Clone, PartialEq, Debug)]
pub struct LetInfo {
    pub ty: Ty,
    pub span: Span,
    pub public: bool,
    pub is_static: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct RefInfo {
    pub el: ElementRef,
    pub span: Span,
}

/// An `emit` statement: the event and its argument types.
#[derive(Clone, PartialEq, Debug)]
pub struct EmitInfo {
    pub event: String,
    pub args: Vec<Ty>,
    pub span: Span,
}

/// An `on event(params) { }` member.
#[derive(Clone, PartialEq, Debug)]
pub struct OnInfo {
    pub event: String,
    pub params: Vec<ParamSig>,
    pub span: Span,
    /// `static on`: once per event for the component type.
    pub is_static: bool,
}

/// A component, native element, vanilla signature or test.
#[derive(Clone, PartialEq, Debug)]
pub struct Comp {
    pub name: String,
    pub file: FileId,
    /// The name's span (the test name for tests).
    pub span: Span,
    pub origin: Origin,
    /// Index into the file's items (user components and tests).
    pub item: Option<usize>,
    pub params: Vec<ParamSig>,
    /// The element kind (`Ty::Elem`), or `Unknown` when the root is a placeholder.
    pub kind: Ty,
    pub declared_kind: Option<Ty>,
    pub states: BTreeMap<String, StateInfo>,
    pub lets: BTreeMap<String, LetInfo>,
    pub fns: BTreeMap<String, UserFn>,
    pub refs: BTreeMap<String, RefInfo>,
    pub emits: Vec<EmitInfo>,
    pub ons: Vec<OnInfo>,
    pub bubbles: Vec<(String, Span)>,
    /// `id="..."` set directly in this component's markup.
    pub ids: Vec<(String, Span)>,
    /// `#id`s used in this component's markup and script (or a test's), in source order.
    pub id_uses: Vec<(String, Span)>,
    /// `..rest`: the attributes it forwards (user components only).
    pub rest: Option<RestInfo>,
}

/// A component's `..rest` param and where it is spread (filled after tags are resolved).
#[derive(Clone, PartialEq, Debug)]
pub struct RestInfo {
    pub name: String,
    pub span: Span,
    /// Every element with a valid `{..rest}`, in source order (inside a `{% for %}` too).
    pub spreads: Vec<RestSpread>,
}

/// One element a `..rest` is spread onto.
#[derive(Clone, PartialEq, Debug)]
pub struct RestSpread {
    pub el: ElementRef,
    /// What the element's tag resolved to.
    pub target: TagTargetRef,
    /// The tag as written (`room`), for messages.
    pub tag: String,
    /// Params the component writes on this target itself (attributes and slot children):
    /// they can't be forwarded too.
    pub written: Vec<String>,
}

/// The part of a `TagTarget` forwarding needs: the signature behind it, or "anything"
/// (a placeholder, or an error already reported).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TagTargetRef {
    Sig(CompId),
    Any,
}

impl Comp {
    pub fn param(&self, name: &str) -> Option<&ParamSig> {
        self.params.iter().find(|p| p.name == name)
    }

    /// Whether this is a native or vanilla element whose param `name` holds an element (an
    /// entity's `head`, a trade's `cost`): given as an attribute or as a `slot=` child alike
    /// (user, 2026-12-01: syntax sugar for each other; expansion places the attribute as the
    /// child, so the checker judges it as one).
    pub fn holds_element(&self, name: &str) -> bool {
        self.origin != Origin::User
            && name != "children"
            && self.param(name).is_some_and(|p| {
                let t = p.ty.slot_elem();
                let alts = t.alternatives();
                !alts.is_empty() && alts.iter().all(|a| matches!(a, Ty::Elem(_)))
            })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct EnumInfo {
    pub name: String,
    pub file: FileId,
    pub variants: Vec<String>,
    pub span: Span,
}

#[derive(Clone, PartialEq, Debug)]
pub struct StyleInfo {
    pub name: String,
    pub file: FileId,
    pub item: usize,
    pub span: Span,
}

#[derive(Clone, PartialEq, Debug)]
pub struct PropInfo {
    /// Dotted: `palette.lamp`.
    pub name: String,
    pub file: FileId,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Clone, PartialEq, Debug)]
pub struct NativeFn {
    /// `sound`, or `Party.say`.
    pub name: String,
    pub sig: FnSig,
}

#[derive(Clone, PartialEq, Debug)]
pub struct NativeLet {
    pub name: String,
    pub ty: Ty,
}

/// Something a name can be declared as at the top level of a file.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum DeclRef {
    Comp(CompId),
    Style(StyleId),
    Enum(EnumId),
    Prop(PropId),
}

/// What one file can see.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct FileScope {
    /// Declared in this file (user components, styles, enums, properties).
    pub own: BTreeMap<String, Vec<DeclRef>>,
    /// Files imported without `as`, in import order.
    pub imports: Vec<FileId>,
    /// `as` imports.
    pub aliases: BTreeMap<String, (FileId, Span)>,
}

/// All declarations of the program.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub kinds: Vec<String>,
    /// Each kind's parent and ancestors (`native kind Area: Region;`).
    pub kind_tree: KindTree,
    pub opaque: Vec<String>,
    pub comps: Vec<Comp>,
    pub enums: Vec<EnumInfo>,
    pub styles: Vec<StyleInfo>,
    pub props: Vec<PropInfo>,
    pub native_fns: Vec<NativeFn>,
    pub native_lets: Vec<NativeLet>,
    pub placements: BTreeMap<String, Ty>,
    /// The vanilla signatures, in `Registry::ALL` order.
    pub vanilla: Vec<CompId>,
    pub scopes: Vec<FileScope>,
    pub tests: Vec<CompId>,
    /// Record types (user components rooted in `<record>`), by file and name, known before
    /// the components are collected so a param can be typed `[step]` before `step` is.
    pub record_types: BTreeMap<(FileId, String), CompId>,
}

impl Env {
    pub fn comp(&self, c: CompId) -> &Comp {
        &self.comps[c.0 as usize]
    }

    pub fn kind_id(&self, name: &str) -> Option<KindId> {
        self.kinds
            .iter()
            .position(|k| k == name)
            .map(|i| KindId(i as u16))
    }

    pub fn kind_named(&self, name: &str) -> Ty {
        self.kind_id(name).map(Ty::kind).unwrap_or(Ty::Error)
    }

    /// Whether a value of type `actual` may go where `expected` is wanted ([`KindTree::fits`]).
    pub fn fits(&self, actual: &Ty, expected: &Ty) -> bool {
        self.kind_tree.fits(actual, expected)
    }

    /// The common type of two branches ([`KindTree::join`]).
    pub fn join(&self, a: &Ty, b: &Ty) -> Option<Ty> {
        self.kind_tree.join(a, b)
    }

    /// Whether `t` is an element of kind `name` or one of its subkinds (every alternative of
    /// a union is). Not for placeholders: they are no kind in particular.
    pub fn is_kind(&self, t: &Ty, name: &str) -> bool {
        let Some(k) = self.kind_id(name) else {
            return false;
        };
        let alts = t.alternatives();
        !alts.is_empty()
            && alts
                .iter()
                .all(|a| matches!(a, Ty::Elem(e) if self.kind_tree.is_sub(e.kind, k)))
    }

    /// A kind's name with its subkinds, for messages: "`Region` (`Area`, `Landform`)".
    pub fn show_kind_family(&self, k: KindId) -> String {
        let subs = self.kind_tree.subkinds(k);
        let name = format!("`{}`", self.kinds[k.0 as usize]);
        if subs.is_empty() {
            name
        } else {
            let v: Vec<String> = subs
                .iter()
                .map(|s| format!("`{}`", self.kinds[s.0 as usize]))
                .collect();
            format!("{name} ({})", v.join(", "))
        }
    }

    pub fn native_fn(&self, name: &str) -> Option<NativeFnId> {
        self.native_fns
            .iter()
            .position(|f| f.name == name)
            .map(|i| NativeFnId(i as u32))
    }

    pub fn native_let(&self, name: &str) -> Option<&NativeLet> {
        self.native_lets.iter().find(|l| l.name == name)
    }

    /// The prelude's native element with this name (`room`, `record`...).
    pub fn native_comp(&self, name: &str) -> Option<CompId> {
        self.comps
            .iter()
            .position(|c| c.origin == Origin::Native && c.name == name)
            .map(|i| CompId(i as u32))
    }

    pub fn vanilla_sig(&self, r: Registry) -> CompId {
        let i = Registry::ALL.iter().position(|x| *x == r).unwrap_or(0);
        self.vanilla[i]
    }

    /// A type as the language writes it: `Room`, `[Prop | Entity]`, `Ending?`.
    pub fn show(&self, t: &Ty) -> String {
        match t {
            Ty::Int => "int".into(),
            Ty::Real => "real".into(),
            Ty::Bool => "bool".into(),
            Ty::Text => "text".into(),
            Ty::Duration => "duration".into(),
            Ty::Size => "Size".into(),
            Ty::Unit => "nothing".into(),
            Ty::Id(r) => id_type_name(*r).into(),
            Ty::Event => "Event".into(),
            Ty::Enum(e) => self.enums[e.0 as usize].name.clone(),
            Ty::Style => "Style".into(),
            Ty::List(t) => format!("[{}]", self.show(t)),
            Ty::Opt(t) => match &**t {
                Ty::Union(_) => format!("({})?", self.show(t)),
                t => format!("{}?", self.show(t)),
            },
            Ty::Union(ts) if ts.is_empty() => "nothing (an empty group)".into(),
            Ty::Union(ts) => {
                // One user component's element (a group-rooted `<hall>`): its kinds, then it.
                if let Some(Ty::Elem(first)) = ts.first()
                    && let Some(c) = first.comp
                    && self.comp(c).origin == Origin::User
                    && ts
                        .iter()
                        .all(|t| matches!(t, Ty::Elem(e) if e.comp == first.comp))
                {
                    let v: Vec<String> = ts
                        .iter()
                        .filter_map(|t| match t {
                            Ty::Elem(e) => Some(self.kinds[e.kind.0 as usize].clone()),
                            _ => None,
                        })
                        .collect();
                    let r = if first.is_ref { "ref " } else { "" };
                    return format!("{r}({}) (<{}>)", v.join(" | "), self.comp(c).name);
                }
                let v: Vec<String> = ts.iter().map(|t| self.show(t)).collect();
                v.join(" | ")
            }
            Ty::Elem(e) if e.is_ref => format!(
                "ref {}",
                self.show(&Ty::Elem(ElemTy {
                    is_ref: false,
                    ..e.clone()
                }))
            ),
            Ty::Elem(e) => match e.comp {
                // A record type is a type of its own: `step`.
                Some(c)
                    if self.comp(c).origin == Origin::User
                        && self.kinds[e.kind.0 as usize] == "Record" =>
                {
                    self.comp(c).name.clone()
                }
                Some(c) if self.comp(c).origin == Origin::User => {
                    format!(
                        "{} (<{}>)",
                        self.kinds[e.kind.0 as usize],
                        self.comp(c).name
                    )
                }
                _ => self.kinds[e.kind.0 as usize].clone(),
            },
            Ty::Opaque(i) => self.opaque[*i as usize].clone(),
            Ty::Range => "a range".into(),
            Ty::Records(c) => format!("the record type `{}`", self.comp(*c).name),
            Ty::Fn(_) => "a function".into(),
            Ty::NoneLit => "none".into(),
            Ty::Unknown => "a placeholder".into(),
            Ty::Error => "an invalid value".into(),
        }
    }

    /// The type names a member lookup on `t` searches, most specific first.
    pub fn receivers(&self, t: &Ty) -> Vec<String> {
        match t {
            Ty::Elem(e) => {
                let mut v: Vec<String> = self
                    .kind_tree
                    .chain(e.kind)
                    .iter()
                    .map(|k| self.kinds[k.0 as usize].clone())
                    .collect();
                if e.kind != KindId::ELEMENT {
                    v.push(self.kinds[0].clone());
                }
                v
            }
            // A union of element types (`Area | Landform`): what all of them have, from their
            // common ancestors (`Region`) up to `Element`.
            Ty::Union(ts) if ts.iter().all(|t| matches!(t, Ty::Elem(_))) => {
                let chains: Vec<Vec<KindId>> = ts
                    .iter()
                    .filter_map(|t| match t {
                        Ty::Elem(e) => Some(self.kind_tree.chain(e.kind)),
                        _ => None,
                    })
                    .collect();
                let mut v: Vec<String> = chains
                    .first()
                    .map(|first| {
                        first
                            .iter()
                            .filter(|k| chains.iter().all(|c| c.contains(k)))
                            .filter(|k| **k != KindId::ELEMENT)
                            .map(|k| self.kinds[k.0 as usize].clone())
                            .collect()
                    })
                    .unwrap_or_default();
                v.push(self.kinds[0].clone());
                v
            }
            Ty::Opaque(i) => vec![self.opaque[*i as usize].clone()],
            Ty::Size => vec!["Size".into()],
            Ty::Id(RegistryKind::Item) => vec!["ItemType".into()],
            _ => Vec::new(),
        }
    }
}

/// The source name of a registry id type.
pub fn id_type_name(r: RegistryKind) -> &'static str {
    match r {
        RegistryKind::Block => "Block",
        RegistryKind::Item => "ItemType",
        RegistryKind::Entity => "EntityType",
        RegistryKind::Sound => "Sound",
        RegistryKind::Particle => "Particle",
        RegistryKind::Effect => "EffectType",
        RegistryKind::Biome => "Biome",
    }
}

/// The element kinds a prelude declares, `Element` first, each under the parent it declares
/// (`native kind Area: Region;`), and the problems: a parent must be a kind declared earlier,
/// which also rules out cycles.
pub(super) fn collect_kinds(file: &ast::File) -> (Vec<String>, KindTree, Vec<Diagnostic>) {
    let mut diags = Vec::new();
    let mut kinds: Vec<String> = vec!["Element".into()];
    let mut tree = KindTree::default();
    tree.push(None);
    let decls = file.items.iter().filter_map(|i| match i {
        Item::Native(n) if n.what == NativeKind::ElementKind => Some(n),
        _ => None,
    });
    for n in decls {
        let name = n.name.text();
        if name == "Element" {
            continue;
        }
        if kinds.contains(&name) {
            diags.push(Diagnostic::error(
                n.name.span,
                format!("kind `{name}` is declared twice"),
            ));
            continue;
        }
        if kinds.len() >= KindTree::MAX {
            diags.push(Diagnostic::error(
                n.name.span,
                format!("at most {} element kinds", KindTree::MAX),
            ));
            continue;
        }
        let parent = n.ty.as_ref().and_then(|t| {
            let pname = match &t.kind {
                ast::TypeKind::Named(d) if d.parts.len() == 1 => d.text(),
                _ => {
                    diags.push(
                        Diagnostic::error(t.span, "a kind's parent is one kind name")
                            .note("e.g. `native kind Area: Region;`"),
                    );
                    return None;
                }
            };
            if let Some(i) = kinds.iter().position(|k| *k == pname) {
                return Some(KindId(i as u16));
            }
            let d = if pname == name {
                Diagnostic::error(t.span, format!("kind `{name}` can't be its own parent"))
                    .note("kind parents form a tree: each kind names one kind declared before it")
            } else if decls_named(file, &pname) {
                Diagnostic::error(
                    t.span,
                    format!("parent kind `{pname}` is declared after `{name}`"),
                )
                .note("declare a parent kind before its subkinds (this also rules out cycles)")
            } else {
                let mut d = Diagnostic::error(t.span, format!("unknown parent kind `{pname}`"));
                if let Some(s) = suggest::did_you_mean(&pname, kinds.iter().map(String::as_str)) {
                    d = d.note(s);
                }
                d.note(format!("kinds so far: {}", suggest::list(&kinds, 20)))
            };
            diags.push(d);
            None
        });
        kinds.push(name);
        tree.push(parent);
    }
    (kinds, tree, diags)
}

/// Whether `file` declares a kind `name` (anywhere in it).
fn decls_named(file: &ast::File, name: &str) -> bool {
    file.items.iter().any(|i| {
        matches!(i, Item::Native(n) if n.what == NativeKind::ElementKind && n.name.text() == name)
    })
}

/// The built-in type names (besides kinds and opaque types from the prelude).
fn builtin_type(name: &str) -> Option<Ty> {
    Some(match name {
        "int" => Ty::Int,
        "real" => Ty::Real,
        "bool" => Ty::Bool,
        "text" => Ty::Text,
        "duration" => Ty::Duration,
        "Size" => Ty::Size,
        "Event" => Ty::Event,
        "Style" => Ty::Style,
        _ => {
            return RegistryKind::ALL
                .into_iter()
                .find(|r| id_type_name(*r) == name)
                .map(Ty::Id);
        }
    })
}

pub const BUILTIN_TYPE_NAMES: [&str; 15] = [
    "int",
    "real",
    "bool",
    "text",
    "duration",
    "Size",
    "Event",
    "Style",
    "Block",
    "ItemType",
    "EntityType",
    "Sound",
    "Particle",
    "EffectType",
    "Biome",
];

impl<'a> Checker<'a> {
    /// Pass 1: every declaration, every scope.
    pub(super) fn collect(&mut self) {
        let nfiles = self.prog.files.len();
        self.env.scopes = vec![FileScope::default(); nfiles];
        // Kinds and opaque types first: every other signature mentions them.
        let (kinds, tree, diags) = collect_kinds(self.file(self.prelude));
        self.env.kinds = kinds;
        self.env.kind_tree = tree;
        for d in diags {
            self.error(d);
        }
        for item in &self.file(self.prelude).items {
            if let Item::Native(n) = item
                && n.what == NativeKind::Type
            {
                self.env.opaque.push(n.name.text());
            }
        }
        // Enums next (types refer to them), then scopes, then everything else.
        for f in 0..nfiles {
            let file = FileId(f as u32);
            for item in &self.file(file).items {
                if let Item::Enum(e) = item {
                    let id = EnumId(self.env.enums.len() as u32);
                    let mut variants: Vec<String> = Vec::new();
                    for v in &e.variants {
                        if variants.contains(&v.name) {
                            self.error(Diagnostic::error(
                                v.span,
                                format!(
                                    "variant `{}` appears twice in enum `{}`",
                                    v.name, e.name.name
                                ),
                            ));
                        } else {
                            variants.push(v.name.clone());
                        }
                    }
                    self.env.enums.push(EnumInfo {
                        name: e.name.name.clone(),
                        file,
                        variants,
                        span: e.name.span,
                    });
                    self.declare(file, &e.name.name, e.name.span, DeclRef::Enum(id));
                }
            }
        }
        for f in 0..nfiles {
            self.collect_imports(FileId(f as u32));
        }
        // Properties and styles (names only), then components and tests.
        for f in 0..nfiles {
            let file = FileId(f as u32);
            for (i, item) in self.file(file).items.iter().enumerate() {
                match item {
                    Item::Property(p) => {
                        let ty = self.resolve_type(&p.ty, file);
                        let id = PropId(self.env.props.len() as u32);
                        self.env.props.push(PropInfo {
                            name: p.name.text(),
                            file,
                            ty,
                            span: p.name.span,
                        });
                        self.declare(file, &p.name.text(), p.name.span, DeclRef::Prop(id));
                    }
                    Item::Style(s) => {
                        let id = StyleId(self.env.styles.len() as u32);
                        self.env.styles.push(StyleInfo {
                            name: s.name.name.clone(),
                            file,
                            item: i,
                            span: s.name.span,
                        });
                        self.declare(file, &s.name.name, s.name.span, DeclRef::Style(id));
                    }
                    _ => {}
                }
            }
        }
        for f in 0..nfiles {
            self.check_aliases(FileId(f as u32));
        }
        // Record types are types (`children: [step]`): their ids, before any is collected
        // (each component, test and native element below adds one entry, in this order).
        let mut next = self.env.comps.len() as u32;
        for f in 0..nfiles {
            let file = FileId(f as u32);
            for item in &self.file(file).items {
                match item {
                    Item::Component(c) => {
                        let record = matches!(&c.markup, Some(ast::Node::Element(e)) if e.name.text() == "record");
                        if record {
                            self.env
                                .record_types
                                .entry((file, c.name.name.clone()))
                                .or_insert(CompId(next));
                        }
                        next += 1;
                    }
                    Item::Test(_) => next += 1,
                    Item::Native(n)
                        if matches!(n.what, NativeKind::Component | NativeKind::Vanilla) =>
                    {
                        next += 1
                    }
                    _ => {}
                }
            }
        }
        for f in 0..nfiles {
            let file = FileId(f as u32);
            for (i, item) in self.file(file).items.iter().enumerate() {
                match item {
                    Item::Component(c) => {
                        let id = self.collect_component(file, i, c);
                        debug_assert!(
                            self.env
                                .record_types
                                .get(&(file, c.name.name.clone()))
                                .is_none_or(|r| *r == id),
                            "record type ids are predicted"
                        );
                        self.declare(file, &c.name.name, c.name.span, DeclRef::Comp(id));
                    }
                    Item::Test(t) => {
                        let id = CompId(self.env.comps.len() as u32);
                        self.env.comps.push(Comp {
                            name: t.name.as_plain().unwrap_or_default(),
                            file,
                            span: t.name.span,
                            origin: Origin::Test,
                            item: Some(i),
                            params: Vec::new(),
                            kind: Ty::Unknown,
                            declared_kind: None,
                            states: BTreeMap::new(),
                            lets: BTreeMap::new(),
                            fns: BTreeMap::new(),
                            refs: BTreeMap::new(),
                            emits: Vec::new(),
                            ons: Vec::new(),
                            bubbles: Vec::new(),
                            ids: Vec::new(),
                            id_uses: Vec::new(),
                            rest: None,
                        });
                        self.env.tests.push(id);
                    }
                    Item::Native(n) => self.collect_native(file, n),
                    _ => {}
                }
            }
        }
        // Vanilla signatures, in Registry::ALL order.
        for r in Registry::ALL {
            let found = self
                .env
                .comps
                .iter()
                .position(|c| c.origin == Origin::Vanilla(r))
                .map(|i| CompId(i as u32));
            match found {
                Some(c) => self.env.vanilla.push(c),
                None => {
                    // The prelude is ours; this would be a compiler bug. Keep going with a
                    // stand-in so lookups never index out of bounds.
                    let span = Span::new(self.prelude, 0, 0);
                    self.error(Diagnostic::error(
                        span,
                        format!(
                            "internal: the prelude has no `native vanilla {}`",
                            r.prefix()
                        ),
                    ));
                    self.env.vanilla.push(CompId(0));
                }
            }
        }
    }

    fn declare(&mut self, file: FileId, name: &str, span: Span, d: DeclRef) {
        let scope = &mut self.env.scopes[file.0 as usize];
        let entry = scope.own.entry(name.to_string()).or_default();
        if let Some(prev) = entry.first().copied() {
            let prev_span = self.decl_span(prev);
            self.error(
                Diagnostic::error(span, format!("`{name}` is declared twice in this file"))
                    .label(prev_span, "first declared here"),
            );
            return;
        }
        entry.push(d);
    }

    pub(super) fn decl_span(&self, d: DeclRef) -> Span {
        match d {
            DeclRef::Comp(c) => self.env.comp(c).span,
            DeclRef::Style(s) => self.env.styles[s.0 as usize].span,
            DeclRef::Enum(e) => self.env.enums[e.0 as usize].span,
            DeclRef::Prop(p) => self.env.props[p.0 as usize].span,
        }
    }

    pub(super) fn decl_file(&self, d: DeclRef) -> FileId {
        match d {
            DeclRef::Comp(c) => self.env.comp(c).file,
            DeclRef::Style(s) => self.env.styles[s.0 as usize].file,
            DeclRef::Enum(e) => self.env.enums[e.0 as usize].file,
            DeclRef::Prop(p) => self.env.props[p.0 as usize].file,
        }
    }

    fn collect_imports(&mut self, file: FileId) {
        let path = self.prog.sources.get(file).path.clone();
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        for item in &self.file(file).items {
            let Item::Import(imp) = item else { continue };
            if imp.path.is_empty() {
                continue;
            }
            let target = crate::syntax::loader::resolve_import(&dir, &imp.path);
            let Some(target) = self.prog.sources.find(&target) else {
                continue; // the loader reported it
            };
            let scope = &mut self.env.scopes[file.0 as usize];
            match &imp.alias {
                Some(a) => {
                    if let Some((_, prev)) = scope.aliases.get(&a.name) {
                        let prev = *prev;
                        self.error(
                            Diagnostic::error(
                                a.span,
                                format!("import alias `{}` is used twice", a.name),
                            )
                            .label(prev, "first used here"),
                        );
                    } else {
                        scope.aliases.insert(a.name.clone(), (target, a.span));
                    }
                }
                None => {
                    if !scope.imports.contains(&target) && target != file {
                        scope.imports.push(target);
                    }
                }
            }
        }
    }

    /// An import alias named like a property namespace (`import "lib.rml" as palette;`) would
    /// make `palette.wall` mean two things, in markup (`<x palette.wall="stone">`,
    /// `<palette.thing/>`) as in expressions: an error at the import, and the alias is dropped so
    /// the namespace keeps its meaning.
    fn check_aliases(&mut self, file: FileId) {
        let aliases: Vec<(String, Span)> = self.env.scopes[file.0 as usize]
            .aliases
            .iter()
            .map(|(name, (_, span))| (name.clone(), *span))
            .collect();
        for (name, span) in aliases {
            if !self.is_property_namespace(file, &name) {
                continue;
            }
            let prefix = format!("{name}.");
            let mut props: Vec<String> = self
                .env
                .props
                .iter()
                .filter(|p| p.name.starts_with(&prefix))
                .map(|p| p.name.clone())
                .collect();
            props.sort_unstable();
            props.dedup();
            self.error(
                Diagnostic::error(
                    span,
                    format!(
                        "import alias `{name}` clashes with the property namespace `{name}` ({})",
                        suggest::list(&props, 4)
                    ),
                )
                .note(format!(
                    "`{name}.x` would mean two things, in markup and in expressions: give the import another name (`as {name}_lib`), or import it without `as` and use its names directly"
                )),
            );
            self.env.scopes[file.0 as usize].aliases.remove(&name);
        }
    }

    /// Looks a top-level name up from `file`: own declarations, then plain imports, then the
    /// prelude. `Err` lists the candidates when two imports declare it.
    pub(super) fn lookup_decl(
        &self,
        file: FileId,
        name: &str,
        want: impl Fn(&DeclRef) -> bool,
    ) -> Result<Option<DeclRef>, Vec<DeclRef>> {
        let scope = &self.env.scopes[file.0 as usize];
        if let Some(d) = scope.own.get(name).and_then(|v| v.iter().find(|d| want(d))) {
            return Ok(Some(*d));
        }
        let mut found: Vec<DeclRef> = Vec::new();
        for imp in &scope.imports {
            let s = &self.env.scopes[imp.0 as usize];
            if let Some(d) = s.own.get(name).and_then(|v| v.iter().find(|d| want(d)))
                && !found.contains(d)
            {
                found.push(*d);
            }
        }
        match found.len() {
            0 => {}
            1 => return Ok(Some(found[0])),
            _ => return Err(found),
        }
        let p = &self.env.scopes[self.prelude.0 as usize];
        Ok(p.own
            .get(name)
            .and_then(|v| v.iter().find(|d| want(d)))
            .copied())
    }

    /// Looks a name up in one file's own declarations (for `alias.name`).
    pub(super) fn lookup_own(
        &self,
        file: FileId,
        name: &str,
        want: impl Fn(&DeclRef) -> bool,
    ) -> Option<DeclRef> {
        self.env.scopes[file.0 as usize]
            .own
            .get(name)
            .and_then(|v| v.iter().find(|d| want(d)))
            .copied()
    }

    /// Every top-level name `file` can see (for suggestions), sorted.
    pub(super) fn visible_names(
        &self,
        file: FileId,
        want: impl Fn(&DeclRef) -> bool,
    ) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut files = vec![file];
        files.extend(self.env.scopes[file.0 as usize].imports.iter().copied());
        files.push(self.prelude);
        for f in files {
            for (name, ds) in &self.env.scopes[f.0 as usize].own {
                if ds.iter().any(&want) && !out.contains(name) {
                    out.push(name.clone());
                }
            }
        }
        out.sort();
        out
    }

    /// Reports a name two imports declare.
    pub(super) fn report_ambiguous(&mut self, span: Span, name: &str, cands: &[DeclRef]) {
        let mut d = Diagnostic::error(
            span,
            format!("`{name}` is ambiguous: more than one imported file declares it"),
        );
        for c in cands {
            let s = self.decl_span(*c);
            let path = self
                .prog
                .sources
                .get(self.decl_file(*c))
                .path
                .display()
                .to_string();
            d = d.label(s, format!("declared in {path}"));
        }
        d = d.note(
            "import one of the files with `as` (`import \"x.rml\" as x;`) and write `x.name`",
        );
        self.error(d);
    }

    /// Whether some property `ns.*` is visible from `file` (`palette`).
    pub(super) fn is_property_namespace(&self, file: FileId, ns: &str) -> bool {
        let prefix = format!("{ns}.");
        let mut files = vec![file, self.prelude];
        files.extend(self.env.scopes[file.0 as usize].imports.iter().copied());
        files.iter().any(|f| {
            self.env.scopes[f.0 as usize].own.iter().any(|(n, ds)| {
                n.starts_with(&prefix) && ds.iter().any(|d| matches!(d, DeclRef::Prop(_)))
            })
        })
    }

    /// Resolves a written type. Records it in the file's `types` table.
    pub(super) fn resolve_type(&mut self, t: &ast::Type, file: FileId) -> Ty {
        let ty = match &t.kind {
            TypeKind::List(inner) => {
                let t = self.resolve_type(inner, file);
                Ty::List(Box::new(t))
            }
            TypeKind::Optional(inner) => Ty::opt(self.resolve_type(inner, file)),
            TypeKind::Union(alts) => {
                let mut v: Vec<Ty> = Vec::new();
                for a in alts {
                    let t = self.resolve_type(a, file);
                    match t {
                        Ty::Union(ts) => v.extend(ts),
                        t => v.push(t),
                    }
                }
                Ty::Union(v)
            }
            TypeKind::Named(name) => self.resolve_type_name(name, file),
            TypeKind::Ref(inner) => {
                let it = self.resolve_type(inner, file);
                match &it {
                    Ty::Elem(e) if e.is_ref => {
                        self.error(
                            Diagnostic::error(t.span, "`ref ref` is one `ref`")
                                .note("`ref T` is an element in the world; write `ref` once"),
                        );
                        it.clone()
                    }
                    Ty::Elem(_) => with_refs(&it, true),
                    x if x.is_lenient() => x.clone(),
                    other => {
                        let shown = self.env.show(other);
                        self.error(
                            Diagnostic::error(inner.span, format!("`ref` goes before an element type, found `{shown}`"))
                                .note("`ref T` is an element in the world (`ref Prop`, `ref step`); other values aren't elements"),
                        );
                        Ty::Error
                    }
                }
            }
        };
        self.tab(file).types.insert(t.id, ty.clone());
        ty
    }

    fn resolve_type_name(&mut self, name: &ast::DottedName, file: FileId) -> Ty {
        let parts = &name.parts;
        if parts.len() == 1 {
            let n = parts[0].name.as_str();
            if let Some(t) = builtin_type(n) {
                return t;
            }
            // The prelude's `Any`: a param of a built-in that takes every value
            // (`error(msg, at: x)`).
            if n == "Any" && file == self.prelude {
                return Ty::Unknown;
            }
            if let Some(k) = self.env.kind_id(n) {
                return Ty::kind(k);
            }
            if let Some(i) = self.env.opaque.iter().position(|o| o == n) {
                return Ty::Opaque(i as u16);
            }
            if let Some(c) = self.record_type(file, n) {
                return Ty::Elem(ElemTy {
                    kind: self.env.kind_id("Record").unwrap_or(KindId::ELEMENT),
                    comp: Some(c),
                    el: None,
                    is_ref: false,
                });
            }
            match self.lookup_decl(file, n, |d| matches!(d, DeclRef::Enum(_))) {
                Ok(Some(DeclRef::Enum(e))) => return Ty::Enum(e),
                Err(c) => {
                    self.report_ambiguous(name.span, n, &c);
                    return Ty::Error;
                }
                _ => {}
            }
        } else if parts.len() == 2 {
            let alias = self.env.scopes[file.0 as usize]
                .aliases
                .get(&parts[0].name)
                .copied();
            if let Some((target, _)) = alias {
                if let Some(DeclRef::Enum(e)) =
                    self.lookup_own(target, &parts[1].name, |d| matches!(d, DeclRef::Enum(_)))
                {
                    return Ty::Enum(e);
                }
                self.error(Diagnostic::error(
                    name.span,
                    format!("`{}` declares no enum `{}`", parts[0].name, parts[1].name),
                ));
                return Ty::Error;
            }
        }
        let text = name.text();
        let mut cands: Vec<String> = BUILTIN_TYPE_NAMES.iter().map(|s| s.to_string()).collect();
        cands.extend(self.env.kinds.iter().cloned());
        cands.extend(self.env.opaque.iter().cloned());
        cands.extend(self.visible_names(file, |d| matches!(d, DeclRef::Enum(_))));
        let mut d = Diagnostic::error(name.span, format!("unknown type `{text}`"));
        if let Some(s) = suggest::did_you_mean(&text, cands.iter().map(String::as_str)) {
            d = d.note(s);
        }
        d = d.note(format!(
            "types are `int`, `real`, `bool`, `text`, `duration`, `Size`, the id types (`Block`, `ItemType`, `EntityType`, `Sound`, `Particle`, `EffectType`, `Biome`), element kinds ({}), enums, `[T]`, `T?` and `A | B`",
            suggest::list(&self.env.kinds, 20)
        ));
        self.error(d);
        Ty::Error
    }

    /// The record type `name` as `file` sees it: declared there, or in a file it imports
    /// (without `as`).
    pub(super) fn record_type(&self, file: FileId, name: &str) -> Option<CompId> {
        let key = |f: FileId| (f, name.to_string());
        if let Some(c) = self.env.record_types.get(&key(file)) {
            return Some(*c);
        }
        self.env.scopes[file.0 as usize]
            .imports
            .iter()
            .find_map(|f| self.env.record_types.get(&key(*f)).copied())
    }

    fn params(&mut self, params: &[ast::Param], file: FileId, component: bool) -> Vec<ParamSig> {
        let mut out: Vec<ParamSig> = Vec::new();
        for p in params {
            let ty = self.resolve_type(&p.ty, file);
            if out.iter().any(|q| q.name == p.name.name) {
                self.error(Diagnostic::error(
                    p.name.span,
                    format!("param `{}` is declared twice", p.name.name),
                ));
                continue;
            }
            if component && FIXED_ATTRS.contains(&p.name.name.as_str()) {
                self.error(
                    Diagnostic::error(
                        p.name.span,
                        format!("a component can't declare a param named `{}`", p.name.name),
                    )
                    .note(format!(
                        "`{}` is a fixed attribute: {} and `on:` have the same meaning on every element; rename the param",
                        p.name.name,
                        FIXED_ATTRS.map(|a| format!("`{a}`")).join(", ")
                    )),
                );
            }
            out.push(ParamSig {
                name: p.name.name.clone(),
                ty,
                has_default: p.default.is_some(),
                span: Some(p.name.span),
            });
        }
        out
    }

    fn collect_component(&mut self, file: FileId, item: usize, c: &ast::Component) -> CompId {
        let params = self.params(&c.params, file, true);
        if let Some(ch) = params.iter().find(|p| p.name == "children") {
            let ok = matches!(ch.ty, Ty::Text | Ty::List(_) | Ty::Error)
                || matches!(&ch.ty, Ty::Opt(t) if matches!(**t, Ty::Text));
            if !ok && let Some(span) = ch.span {
                let shown = self.env.show(&ch.ty);
                self.error(
                    Diagnostic::error(span, format!("`children` must be a list or `text`, found `{shown}`"))
                        .note("write `children: [Room]` for elements, `children: text` for quoted text; use a named param with `slot=` for a single element"),
                );
            }
        }
        let declared_kind = c.kind.as_ref().map(|k| self.resolve_type(k, file));
        if let Some(k) = &declared_kind
            && (!matches!(k, Ty::Elem(_) | Ty::Error) || refs_of(k) == Some(true))
        {
            let shown = self.env.show(k);
            let span = c.kind.as_ref().map(|k| k.span).unwrap_or(c.name.span);
            self.error(
                Diagnostic::error(span, format!("`-> {shown}` is not an element kind")).note(
                    format!(
                        "a component's kind is one of {}",
                        suggest::list(&self.env.kinds, 20)
                    ),
                ),
            );
        }
        let mut states = BTreeMap::new();
        let mut lets = BTreeMap::new();
        let mut fns = BTreeMap::new();
        let mut ons = Vec::new();
        let mut bubbles = Vec::new();
        let mut member_names: BTreeMap<String, Span> = BTreeMap::new();
        for p in &c.params {
            member_names.insert(p.name.name.clone(), p.name.span);
        }
        let rest = c.rest.as_ref().map(|r| {
            self.dup_member(&mut member_names, &r.name);
            RestInfo {
                name: r.name.name.clone(),
                span: r.span,
                spreads: Vec::new(),
            }
        });
        for m in &c.members {
            match m {
                Member::State(s) => {
                    if self.dup_member(&mut member_names, &s.name) {
                        continue;
                    }
                    let ty = self.resolve_type(&s.ty, file);
                    states.insert(
                        s.name.name.clone(),
                        StateInfo {
                            ty,
                            span: s.name.span,
                            public: s.public,
                            is_static: s.static_kw.is_some(),
                        },
                    );
                }
                Member::Let(l) => {
                    if self.dup_member(&mut member_names, &l.name) {
                        continue;
                    }
                    let ty = self.resolve_type(&l.ty, file);
                    lets.insert(
                        l.name.name.clone(),
                        LetInfo {
                            ty,
                            span: l.name.span,
                            public: l.public,
                            is_static: l.static_kw.is_some(),
                        },
                    );
                }
                Member::Fn(f) => {
                    if self.dup_member(&mut member_names, &f.name) {
                        continue;
                    }
                    let params = self.params(&f.params, file, false);
                    let ret = match &f.ret {
                        Some(t) => self.resolve_type(t, file),
                        None => Ty::Unit,
                    };
                    fns.insert(
                        f.name.name.clone(),
                        UserFn {
                            public: f.public,
                            is_static: f.static_kw.is_some(),
                            sig: FnSig { params, ret },
                            span: f.name.span,
                        },
                    );
                }
                Member::On(o) => {
                    let params = self.params(&o.params, file, false);
                    ons.push(OnInfo {
                        event: o.event.name.clone(),
                        params,
                        span: o.event.span,
                        is_static: o.static_kw.is_some(),
                    });
                }
                Member::Bubble(b) => bubbles.push((b.event.name.clone(), b.event.span)),
                Member::When(_) | Member::For(_) => {}
            }
        }
        if c.markup.is_none() && declared_kind.is_none() {
            self.error(
                Diagnostic::error(c.name.span, format!("component `{}` has no markup and no kind", c.name.name))
                    .note("a component made only by `fn build` states its kind: `component name() -> Prop { ... }`"),
            );
        }
        // A build runs once, at one point: against its building's shell, or on the ground.
        if let Some(b) = fns.get("build") {
            let takes = |t: &str| b.sig.params.iter().any(|p| self.env.show(&p.ty) == t);
            let (shell, ground, roads) = (takes("Shell"), takes("Ground"), takes("Roads"));
            if roads && (shell || ground) {
                self.error(
                    Diagnostic::error(b.span, "a `build` that takes the `Roads` takes nothing else but the `Box`")
                        .note("it draws an area's roads on the finished ground, column by column (`roads.cells`, `box.at(cell)`)"),
                );
            }
            if shell && ground {
                self.error(
                    Diagnostic::error(b.span, "a `build` takes the `Shell` or the `Ground`, not both")
                        .note("with a `Shell` it is an attachment, built while its building is laid out, before there is ground; with the `Ground` it runs after everything stands"),
                );
            }
        }
        let id = CompId(self.env.comps.len() as u32);
        self.env.comps.push(Comp {
            name: c.name.name.clone(),
            file,
            span: c.name.span,
            origin: Origin::User,
            item: Some(item),
            params,
            kind: Ty::Unknown,
            declared_kind,
            states,
            lets,
            fns,
            refs: BTreeMap::new(),
            emits: Vec::new(),
            ons,
            bubbles,
            ids: Vec::new(),
            id_uses: Vec::new(),
            rest,
        });
        id
    }

    /// Reports a member name used twice in one component (params, state and functions share
    /// one namespace). Returns whether it was a duplicate.
    fn dup_member(&mut self, seen: &mut BTreeMap<String, Span>, name: &ast::Ident) -> bool {
        if let Some(prev) = seen.get(&name.name) {
            let prev = *prev;
            self.error(
                Diagnostic::error(
                    name.span,
                    format!("`{}` is already declared in this component", name.name),
                )
                .label(prev, "first declared here")
                .note("params, state, `let`s and functions of a component share one namespace"),
            );
            return true;
        }
        seen.insert(name.name.clone(), name.span);
        false
    }

    fn collect_native(&mut self, file: FileId, n: &ast::NativeDecl) {
        if file != self.prelude {
            let path = self.prog.sources.get(file).path.display().to_string();
            self.error(
                Diagnostic::error(n.span, "`native` declarations are only for the built-in prelude")
                    .note(format!("{path} is a user file; declare a `component` instead ({PRELUDE_PATH} declares the built-ins)")),
            );
            return;
        }
        let name = n.name.text();
        match n.what {
            NativeKind::Component | NativeKind::Vanilla => {
                let params = self.params(&n.params, file, false);
                let kind =
                    n.ty.as_ref()
                        .map(|t| self.resolve_type(t, file))
                        .unwrap_or(Ty::Unknown);
                let origin = if n.what == NativeKind::Vanilla {
                    match Registry::from_prefix(&name) {
                        Some(r) => Origin::Vanilla(r),
                        None => {
                            self.error(Diagnostic::error(
                                n.name.span,
                                "`native vanilla` names a registry: `block`, `item` or `entity`",
                            ));
                            return;
                        }
                    }
                } else {
                    Origin::Native
                };
                self.env.comps.push(Comp {
                    name,
                    file,
                    span: n.name.span,
                    origin,
                    item: None,
                    params,
                    kind: kind.clone(),
                    declared_kind: Some(kind),
                    states: BTreeMap::new(),
                    lets: BTreeMap::new(),
                    fns: BTreeMap::new(),
                    refs: BTreeMap::new(),
                    emits: Vec::new(),
                    ons: Vec::new(),
                    bubbles: Vec::new(),
                    ids: Vec::new(),
                    id_uses: Vec::new(),
                    rest: None,
                });
            }
            NativeKind::Fn => {
                let params = self.params(&n.params, file, false);
                let ret =
                    n.ty.as_ref()
                        .map(|t| self.resolve_type(t, file))
                        .unwrap_or(Ty::Unit);
                self.env.native_fns.push(NativeFn {
                    name,
                    sig: FnSig { params, ret },
                });
            }
            NativeKind::Let | NativeKind::Placement => {
                let ty =
                    n.ty.as_ref()
                        .map(|t| self.resolve_type(t, file))
                        .unwrap_or(Ty::Error);
                if n.what == NativeKind::Let {
                    self.env.native_lets.push(NativeLet { name, ty });
                } else {
                    self.env.placements.insert(name, ty);
                }
            }
            NativeKind::ElementKind | NativeKind::Type => {}
        }
    }

    /// Reports a ref or name that script must use but that is a script keyword.
    pub(super) fn check_script_name(&mut self, name: &str, span: Span, what: &str) {
        if is_script_keyword(name) {
            self.error(
                Diagnostic::error(
                    span,
                    format!("{what} `{name}` is a script keyword, so script can't name it"),
                )
                .note(format!("rename it, e.g. `{name}_`")),
            );
        }
    }
}
