//! The syntax tree: a faithful record of what was written, with no names resolved and no types
//! checked. Later passes (resolve, type check) work on this tree.
//!
//! Design for the checker:
//! - Every node has a [`Span`].
//! - Nodes a checker will annotate (expressions, types, elements, attributes, statements,
//!   declarations, params, markup nodes) carry a [`NodeId`], dense per file (`0..File::node_count`),
//!   so a pass can keep its results in a `Vec` indexed by id instead of mutating the tree.
//! - Types are structured ([`Type`]), not strings.
//! - Markup attributes ([`Attr`]) are distinct from expressions: an attribute value is a string,
//!   an `{expression}`, or a bare flag, and which param or property it sets is for the checker.
//! - Words that may name a vanilla thing (`<chest/>`), a component or a param are kept as
//!   plain names ([`TagName`], [`DottedName`], [`ExprKind::Name`]); what they mean depends on
//!   the expected type and on what the first segment of a dotted name is, so the parser doesn't
//!   guess.

use super::lexer::DurationLit;
use super::source::{FileId, Span};

/// Identifies a node within one file: `(FileId, NodeId)` is unique in a program.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

// Compact, so `--dump` output stays readable.
impl std::fmt::Debug for NodeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct File {
    pub file: FileId,
    pub items: Vec<Item>,
    /// Number of `NodeId`s handed out in this file.
    pub node_count: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

/// A tag name: `chest`, `lamp.wayshrine` (dotted), or `item:armor_stand` (registry-prefixed).
///
/// A dotted path is not resolved here: its first segment may be an import alias, a component,
/// or something the checker rejects (LANGUAGE.md §7, "Dots are resolved by the checker").
/// With a registry prefix, `path` has exactly one segment (the vanilla id).
#[derive(Clone, PartialEq, Debug)]
pub struct TagName {
    pub registry: Option<RegistryPrefix>,
    pub path: DottedName,
    pub span: Span,
}

impl TagName {
    /// The name as written: `lamp.wayshrine`, `item:armor_stand`.
    pub fn text(&self) -> String {
        match &self.registry {
            Some(r) => format!("{}:{}", r.registry.prefix(), self.path.text()),
            None => self.path.text(),
        }
    }
}

/// `item:`, `block:` or `entity:` before a tag name.
#[derive(Clone, PartialEq, Debug)]
pub struct RegistryPrefix {
    pub registry: Registry,
    pub span: Span,
}

/// The Minecraft registries a tag name can be prefixed with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Registry {
    Item,
    Block,
    Entity,
}

impl Registry {
    pub const ALL: [Registry; 3] = [Registry::Item, Registry::Block, Registry::Entity];

    pub fn prefix(self) -> &'static str {
        match self {
            Registry::Item => "item",
            Registry::Block => "block",
            Registry::Entity => "entity",
        }
    }

    pub fn from_prefix(s: &str) -> Option<Registry> {
        Registry::ALL.into_iter().find(|r| r.prefix() == s)
    }
}

/// `palette.roof`: a property name with namespace segments.
#[derive(Clone, PartialEq, Debug)]
pub struct DottedName {
    pub parts: Vec<Ident>,
    pub span: Span,
}

impl DottedName {
    pub fn text(&self) -> String {
        let names: Vec<&str> = self.parts.iter().map(|p| p.name.as_str()).collect();
        names.join(".")
    }
}

// ===================== Declarations =====================

#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    Import(Import),
    Component(Component),
    Property(PropertyDecl),
    Style(StyleDecl),
    Enum(EnumDecl),
    Test(TestDecl),
    /// `native ...;`: a built-in's signature. Only the checker's prelude may declare these.
    Native(NativeDecl),
}

/// What a `native` declaration declares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NativeKind {
    /// `native component room(params) -> Room;`: a native element.
    Component,
    /// `native vanilla block(params) -> Prop;`: the signature shared by every vanilla id of
    /// one registry (`block`, `item` or `entity`).
    Vanilla,
    /// `native fn sound(params);` or a method `native fn Party.say(line: text);`.
    Fn,
    /// `native let party: Party;` or a field `native let Entity.health: int;`.
    Let,
    /// `native placement side: Side;`: a placement property, allowed on every element.
    Placement,
    /// `native kind Room;`: an element kind.
    ElementKind,
    /// `native type Party;`: an opaque built-in type.
    Type,
}

/// `native <what> name[(params)] [-> T | : T];`
#[derive(Clone, PartialEq, Debug)]
pub struct NativeDecl {
    pub id: NodeId,
    pub what: NativeKind,
    /// `sound`, or `Party.say` for a method / field of a built-in type.
    pub name: DottedName,
    /// For components, vanilla signatures and functions.
    pub params: Vec<Param>,
    /// The kind (`-> Room`), the return type (`-> bool`), the value type (`: Party`), or a
    /// kind's parent kind (`native kind Area: Region;`).
    pub ty: Option<Type>,
    pub span: Span,
}

/// `import "path" [as ns];`
#[derive(Clone, PartialEq, Debug)]
pub struct Import {
    pub id: NodeId,
    pub path: String,
    pub path_span: Span,
    pub alias: Option<Ident>,
    pub span: Span,
}

/// `component name(params) [-> Kind] { [markup] members... }`
#[derive(Clone, PartialEq, Debug)]
pub struct Component {
    pub id: NodeId,
    pub name: Ident,
    pub params: Vec<Param>,
    /// `..rest` after the params: attributes forwarded to elements of the markup.
    pub rest: Option<RestParam>,
    /// The declared kind (`-> Prop`), for components without markup.
    pub kind: Option<Type>,
    /// The outermost element, or an `{% if %}` around one.
    pub markup: Option<Node>,
    pub members: Vec<Member>,
    pub span: Span,
}

/// `name: Type [= default]`
#[derive(Clone, PartialEq, Debug)]
pub struct Param {
    pub id: NodeId,
    pub name: Ident,
    pub ty: Type,
    pub default: Option<Expr>,
    pub span: Span,
}

/// `..name`, the last param of a component: the attributes of a use that the component
/// forwards, unopened, to each element of its markup that spreads them (`{..name}`).
#[derive(Clone, PartialEq, Debug)]
pub struct RestParam {
    pub id: NodeId,
    pub name: Ident,
    pub span: Span,
}

/// `{..name}` among an element's attributes: forwards a component's `..name` param here.
#[derive(Clone, PartialEq, Debug)]
pub struct Spread {
    pub id: NodeId,
    pub name: Ident,
    pub span: Span,
}

/// `inherit property dotted.name: Type = default;`
#[derive(Clone, PartialEq, Debug)]
pub struct PropertyDecl {
    pub id: NodeId,
    pub name: DottedName,
    pub ty: Type,
    pub default: Expr,
    pub span: Span,
}

/// `style name [extends base] { key: value, ... }`
#[derive(Clone, PartialEq, Debug)]
pub struct StyleDecl {
    pub id: NodeId,
    pub name: Ident,
    pub extends: Option<DottedName>,
    pub entries: Vec<StyleEntry>,
    pub span: Span,
}

#[derive(Clone, PartialEq, Debug)]
pub struct StyleEntry {
    pub id: NodeId,
    pub key: DottedName,
    pub value: Expr,
    pub span: Span,
}

/// `enum Name { a, b }`
#[derive(Clone, PartialEq, Debug)]
pub struct EnumDecl {
    pub id: NodeId,
    pub name: Ident,
    pub variants: Vec<Ident>,
    pub span: Span,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Member {
    // `static` members (LANGUAGE.md §5) belong to the component type: one copy per map.
    State(StateDecl),
    Fn(FnDecl),
    On(OnDecl),
    Bubble(BubbleDecl),
    When(WhenDecl),
    Let(LetDecl),
    /// `for x in list { when ... { } ... }`: `when` blocks, one set per element of a list
    /// known when the map is compiled (`children`, `T.all`).
    For(ForWhens),
}

/// `[pub] let name: Type = value;`: a read-only value computed from the component's params
/// and state each time it is read. A `pub` one is readable from outside without parens
/// (`#q.two.active`).
#[derive(Clone, PartialEq, Debug)]
pub struct LetDecl {
    pub id: NodeId,
    pub public: bool,
    /// `static let`: belongs to the component type, not an instance (the `static` keyword).
    pub static_kw: Option<Span>,
    pub name: Ident,
    pub ty: Type,
    pub value: Expr,
    pub span: Span,
}

/// `for var in iter { when ... }`.
#[derive(Clone, PartialEq, Debug)]
pub struct ForWhens {
    pub id: NodeId,
    pub var: Ident,
    pub iter: Expr,
    pub whens: Vec<WhenDecl>,
    pub span: Span,
}

impl Member {
    /// The `static` keyword, if this is a static member.
    pub fn static_kw(&self) -> Option<Span> {
        match self {
            Member::State(s) => s.static_kw,
            Member::Fn(f) => f.static_kw,
            Member::On(o) => o.static_kw,
            Member::Let(l) => l.static_kw,
            Member::When(w) => w.static_kw,
            Member::Bubble(_) | Member::For(_) => None,
        }
    }
}

/// Every `when` block of a component, in member order, with the `for` around it if any:
/// the n-th is `when` number n (`MemberRef::When(n)` in the script compiler).
pub fn whens(members: &[Member]) -> Vec<(&WhenDecl, Option<&ForWhens>)> {
    let mut out = Vec::new();
    for m in members {
        match m {
            Member::When(w) => out.push((w, None)),
            Member::For(f) => out.extend(f.whens.iter().map(|w| (w, Some(f)))),
            _ => {}
        }
    }
    out
}

/// `state name: Type = init;`
#[derive(Clone, PartialEq, Debug)]
pub struct StateDecl {
    pub id: NodeId,
    /// `pub state`: readable (never assignable) from outside (`#biscuit.started`).
    pub public: bool,
    /// `static state`: one copy per map, not per instance (the `static` keyword).
    pub static_kw: Option<Span>,
    pub name: Ident,
    pub ty: Type,
    pub init: Expr,
    pub span: Span,
}

/// What overlapping calls of a function, handler or `when` block that waits do (LANGUAGE.md
/// §10): a word before it, which one that can wait must have (`crate::check::policy`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Policy {
    /// `exclusive fn`: a call while one runs (on that instance) is ignored.
    Exclusive,
    /// `queued fn`: calls run one after another, in order.
    Queued,
    /// `restarting fn`: a new call cancels the running one and starts over.
    Restarting,
    /// `concurrent fn`: every call runs, side by side.
    Concurrent,
}

impl Policy {
    /// Every policy, in the order errors explain them.
    pub const ALL: [Policy; 4] = [
        Policy::Exclusive,
        Policy::Queued,
        Policy::Restarting,
        Policy::Concurrent,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Policy::Exclusive => "exclusive",
            Policy::Queued => "queued",
            Policy::Restarting => "restarting",
            Policy::Concurrent => "concurrent",
        }
    }

    /// What a call does while another one runs, in one line.
    pub fn explain(self) -> &'static str {
        match self {
            Policy::Exclusive => "a call while one runs is ignored (right for most conversations)",
            Policy::Queued => "a call waits for the running one to end, then runs (announcements)",
            Policy::Restarting => "a call cancels the running one and starts over (a timer)",
            Policy::Concurrent => {
                "every call runs at once, side by side (something per player, or a helper whose callers already decide)"
            }
        }
    }

    pub fn from_word(w: &str) -> Option<Policy> {
        Policy::ALL.into_iter().find(|p| p.word() == w)
    }
}

/// `[pub] [static] [policy] fn name(params) [-> Type] { body }`
#[derive(Clone, PartialEq, Debug)]
pub struct FnDecl {
    pub id: NodeId,
    pub public: bool,
    /// `static fn`: belongs to the component type (the `static` keyword).
    pub static_kw: Option<Span>,
    /// `exclusive`, `queued`, `restarting` or `concurrent`, and where it is written.
    pub policy: Option<(Policy, Span)>,
    pub name: Ident,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    pub body: Block,
    pub span: Span,
}

/// `[static] [policy] on event[(params)] { body }`
#[derive(Clone, PartialEq, Debug)]
pub struct OnDecl {
    pub id: NodeId,
    /// `static on`: runs once per event for the component type, not per instance.
    pub static_kw: Option<Span>,
    pub policy: Option<(Policy, Span)>,
    pub event: Ident,
    pub params: Vec<Param>,
    pub body: Block,
    pub span: Span,
}

/// `when value { body }`: runs `body` each time `value` (usually reading runtime state, like
/// a reactive param) turns true (LANGUAGE.md §9). `when value changes { body }` runs it each
/// time `value` changes at all.
#[derive(Clone, PartialEq, Debug)]
pub struct WhenDecl {
    pub id: NodeId,
    /// `static when`: belongs to the component type, compiled once (the `static` keyword).
    pub static_kw: Option<Span>,
    pub policy: Option<(Policy, Span)>,
    pub cond: Expr,
    /// `changes` after the value: the block runs on every change, not on turning true.
    pub changes: Option<Span>,
    pub body: Block,
    /// The `when` keyword.
    pub kw: Span,
    pub span: Span,
}

/// `bubble event;`
#[derive(Clone, PartialEq, Debug)]
pub struct BubbleDecl {
    pub id: NodeId,
    pub event: Ident,
    pub span: Span,
}

/// `test "name" { [markup] statements }`: a top-level declaration. The markup builds a small
/// test world; the statements then play it in the simulator.
#[derive(Clone, PartialEq, Debug)]
pub struct TestDecl {
    pub id: NodeId,
    pub name: StrLit,
    /// The test world: an element, or an `{% if %}` around one.
    pub markup: Option<Node>,
    /// The statements after the markup (`span` covers the whole `{ ... }`).
    pub body: Block,
    pub span: Span,
}

// ===================== Types =====================

#[derive(Clone, PartialEq, Debug)]
pub struct Type {
    pub id: NodeId,
    pub kind: TypeKind,
    pub span: Span,
}

impl Type {
    /// The type as written (`[step | reward]`), for dumps.
    pub fn show(&self) -> String {
        match &self.kind {
            TypeKind::Named(n) => n.text(),
            TypeKind::List(t) => format!("[{}]", t.show()),
            TypeKind::Optional(t) => format!("{}?", t.show()),
            TypeKind::Ref(t) => format!("ref {}", t.show()),
            TypeKind::Union(ts) => ts.iter().map(Type::show).collect::<Vec<_>>().join(" | "),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum TypeKind {
    /// `int`, `real`, `bool`, `text`, `duration`, or a PascalCase name (`Prop`, `Ending`).
    /// Built-in and declared names are not told apart here; `lamp.Ending` may go through an
    /// import alias.
    Named(DottedName),
    /// `[T]`
    List(Box<Type>),
    /// `T?`
    Optional(Box<Type>),
    /// `A | B | C` (two or more)
    Union(Vec<Type>),
    /// `ref T`: an element in the world (an instance), where a plain element type is markup
    /// to place (a blueprint). Binds to one type name: `ref lamp?`, `[ref step | ref reward]`.
    Ref(Box<Type>),
}

// ===================== Markup =====================

/// A child in markup.
#[derive(Clone, PartialEq, Debug)]
pub enum Node {
    Element(Element),
    /// A quoted string: the only text markup has.
    Text(StrLit),
    /// `{expr}`, e.g. `{children}`.
    Expr(Expr),
    For(ForNode),
    If(IfNode),
    Pick(PickNode),
}

impl Node {
    pub fn span(&self) -> Span {
        match self {
            Node::Element(e) => e.span,
            Node::Text(s) => s.span,
            Node::Expr(e) => e.span,
            Node::For(f) => f.span,
            Node::If(i) => i.span,
            Node::Pick(p) => p.span,
        }
    }
}

/// `<name attrs...>children</name>` or `<name attrs.../>`.
#[derive(Clone, PartialEq, Debug)]
pub struct Element {
    pub id: NodeId,
    /// The tag. Whether it is a component, a vanilla id or a native primitive is decided later.
    pub name: TagName,
    pub attrs: Vec<Attr>,
    /// `{..rest}`s among the attributes (at most one is valid; the checker says so).
    pub spreads: Vec<Spread>,
    pub children: Vec<Node>,
    pub self_closing: bool,
    pub span: Span,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Attr {
    pub id: NodeId,
    pub name: AttrName,
    pub value: AttrValue,
    pub span: Span,
}

/// `side`, `palette.roof`, `on:use`. `prefix` is the part before a `:` (only `on` is meaningful
/// so far); `path` holds the dot-separated segments.
#[derive(Clone, PartialEq, Debug)]
pub struct AttrName {
    pub prefix: Option<Ident>,
    pub path: Vec<Ident>,
    pub span: Span,
}

impl AttrName {
    pub fn text(&self) -> String {
        let path: Vec<&str> = self.path.iter().map(|p| p.name.as_str()).collect();
        match &self.prefix {
            Some(p) => format!("{}:{}", p.name, path.join(".")),
            None => path.join("."),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum AttrValue {
    /// `name="text"` (may interpolate).
    Str(StrLit),
    /// `name={expr}`
    Expr(Expr),
    /// A bare `name`, meaning `{true}`.
    Flag,
}

/// `{% for var in iter %} body {% endfor %}`
#[derive(Clone, PartialEq, Debug)]
pub struct ForNode {
    pub id: NodeId,
    pub var: Ident,
    /// `for b: Block in [...]`
    pub ty: Option<Type>,
    pub iter: Expr,
    pub body: Vec<Node>,
    pub span: Span,
}

/// `{% if c %} ... {% elif d %} ... {% else %} ... {% endif %}`
#[derive(Clone, PartialEq, Debug)]
pub struct IfNode {
    pub id: NodeId,
    /// The `if` branch first, then each `elif`.
    pub branches: Vec<(Expr, Vec<Node>)>,
    pub else_body: Option<Vec<Node>>,
    pub span: Span,
}

/// `{% pick %} ... {% or weight 3 %} ... {% endpick %}`: one branch is chosen at compile time.
#[derive(Clone, PartialEq, Debug)]
pub struct PickNode {
    pub id: NodeId,
    pub branches: Vec<PickBranch>,
    pub span: Span,
}

/// One branch of a `{% pick %}`: its weight (`weight N`, default 1) and its children.
#[derive(Clone, PartialEq, Debug)]
pub struct PickBranch {
    pub weight: u32,
    pub body: Vec<Node>,
    /// The opener (`{% pick %}` or `{% or weight 3 %}`).
    pub span: Span,
}

// ===================== Statements =====================

#[derive(Clone, PartialEq, Debug)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Stmt {
    pub id: NodeId,
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AssignOp {
    Set,
    Add,
    Sub,
}

#[derive(Clone, PartialEq, Debug)]
pub enum StmtKind {
    /// `let name [: Type] = value;`
    Let {
        name: Ident,
        ty: Option<Type>,
        value: Expr,
    },
    /// `target = value;`, `+=`, `-=`. Any expression is accepted as the target here.
    Assign {
        target: Expr,
        op: AssignOp,
        value: Expr,
    },
    /// `if c { } else if d { } else { }`
    If {
        branches: Vec<(Expr, Block)>,
        else_body: Option<Block>,
    },
    /// `for var in iter { }`, `for var: Type in iter { }`
    For {
        var: Ident,
        ty: Option<Type>,
        iter: Expr,
        body: Block,
    },
    While {
        cond: Expr,
        body: Block,
    },
    Return(Option<Expr>),
    /// `wait 2s;`
    Wait(Expr),
    /// `wait until cond;`
    WaitUntil(Expr),
    /// `fork call();`
    Fork(Expr),
    Parallel(Block),
    Cutscene(Block),
    /// `emit name;` or `emit name(args);`
    Emit {
        event: Ident,
        args: Option<Vec<Arg>>,
    },
    /// `speaker: line;`
    Say {
        speaker: Speaker,
        line: Expr,
    },
    /// `choose { "text" [if cond] => body, ... }`
    Choose(Vec<ChooseOption>),
    Expr(Expr),
    /// A statement that failed to parse (already reported).
    Error,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Speaker {
    /// A ref or local name: `mira`.
    Ref(Ident),
    /// A global id: `#bram`.
    Id(Ident),
    /// A quoted name with no body: `"Oswin's Echo"`.
    Name(StrLit),
}

#[derive(Clone, PartialEq, Debug)]
pub struct ChooseOption {
    /// The label as a string; for a styled label (`styled`), its plain text is unknown here
    /// and this is empty.
    pub text: StrLit,
    /// A styled label: `<text>...</text> => ...`.
    pub styled: Option<Box<Element>>,
    pub cond: Option<Expr>,
    /// A `{ block }`, or a single statement wrapped in a block.
    pub body: Block,
    pub span: Span,
}

// ===================== Expressions =====================

#[derive(Clone, PartialEq, Debug)]
pub struct StrLit {
    pub raw: bool,
    pub parts: Vec<StrPart>,
    pub span: Span,
}

impl StrLit {
    /// The literal text if the string has no interpolation.
    pub fn as_plain(&self) -> Option<String> {
        let mut out = String::new();
        for p in &self.parts {
            match p {
                StrPart::Lit(s, _) => out.push_str(s),
                StrPart::Expr(_) => return None,
            }
        }
        Some(out)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum StrPart {
    /// Literal text with escapes already processed (whitespace is kept as written).
    Lit(String, Span),
    /// `{expr}`
    Expr(Expr),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Expr {
    pub id: NodeId,
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UnOp {
    Not,
    Neg,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    /// `a~b`: a random value in the inclusive range.
    Random,
    /// `a ?? b`: `a`, or `b` when `a` is none.
    Coalesce,
}

impl BinOp {
    pub fn text(self) -> &'static str {
        use BinOp::*;
        match self {
            Add => "+",
            Sub => "-",
            Mul => "*",
            Div => "/",
            Rem => "%",
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            And => "&&",
            Or => "||",
            Random => "~",
            Coalesce => "??",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Arg {
    /// `Some` for a named argument (`volume: 6.0`).
    pub name: Option<Ident>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ExprKind {
    Int(i64),
    /// As written, e.g. `"0.15"`.
    Real(String),
    /// `2s`, `10t`, `1m30s`: as written, and its length in ticks.
    Duration(DurationLit),
    /// `7x7`
    Size(i64, i64),
    Str(StrLit),
    Bool(bool),
    None,
    /// A name: a local, param, state, ref, property, component, enum, import alias... An
    /// alias-qualified name (`lamp.hollowmere`) is a `Member` on a `Name`; the checker decides.
    Name(Ident),
    /// `#id`
    Id(Ident),
    /// `[a, b]`
    List(Vec<Expr>),
    /// `(e)`: kept so dumps and error spans match the source.
    Paren(Box<Expr>),
    /// `target.name`
    Member(Box<Expr>, Ident),
    /// `callee(args)`
    Call(Box<Expr>, Vec<Arg>),
    /// `x?`: "if `x` is there". Only before `.` (`by?.effect(...)`) or as a call argument
    /// (`heal(by?, 4)`): the whole member chain or call then runs only when `x` is present
    /// (the checker rejects it elsewhere).
    Opt(Box<Expr>),
    /// `if c { a } else { b }`; an `else if` chain nests in `else`.
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    /// An element as a value: `<murk_shade count={2}/>`.
    Element(Box<Element>),
    /// `a..b` or `a..=b`
    Range {
        lo: Box<Expr>,
        hi: Box<Expr>,
        inclusive: bool,
    },
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// `a | b | c`: one of the alternatives, flattened.
    Choice(Vec<Expr>),
    /// `x is T`: whether the element `x` is a `T` (a record type, a component, a kind).
    Is(Box<Expr>, Type),
    /// Failed to parse (already reported).
    Error,
}

impl Expr {
    /// A compact S-expression, for tests and debugging: `(| a (~ 1 2))`.
    pub fn sexpr(&self) -> String {
        use ExprKind::*;
        match &self.kind {
            Int(n) => n.to_string(),
            Real(r) => r.clone(),
            Duration(d) => d.text.clone(),
            Size(w, d) => format!("{w}x{d}"),
            Str(s) => {
                let parts: Vec<String> = s
                    .parts
                    .iter()
                    .map(|p| match p {
                        StrPart::Lit(l, _) => format!("{l:?}"),
                        StrPart::Expr(e) => format!("{{{}}}", e.sexpr()),
                    })
                    .collect();
                format!("(str {})", parts.join(" "))
            }
            Bool(b) => b.to_string(),
            None => "none".into(),
            Name(n) => n.name.clone(),
            Id(i) => format!("#{}", i.name),
            List(xs) => {
                let xs: Vec<String> = xs.iter().map(Expr::sexpr).collect();
                format!("[{}]", xs.join(" "))
            }
            Paren(e) => e.sexpr(),
            Opt(e) => format!("(? {})", e.sexpr()),
            Member(t, m) => format!("(. {} {})", t.sexpr(), m.name),
            Call(c, args) => {
                let mut s = format!("(call {}", c.sexpr());
                for a in args {
                    s.push(' ');
                    if let Some(n) = &a.name {
                        s.push_str(&format!("{}=", n.name));
                    }
                    s.push_str(&a.value.sexpr());
                }
                s.push(')');
                s
            }
            If(c, a, b) => format!("(if {} {} {})", c.sexpr(), a.sexpr(), b.sexpr()),
            Element(e) => format!("<{}>", e.name.text()),
            Range { lo, hi, inclusive } => format!(
                "({} {} {})",
                if *inclusive { "..=" } else { ".." },
                lo.sexpr(),
                hi.sexpr()
            ),
            Unary(UnOp::Not, e) => format!("(! {})", e.sexpr()),
            Unary(UnOp::Neg, e) => format!("(neg {})", e.sexpr()),
            Binary(op, a, b) => format!("({} {} {})", op.text(), a.sexpr(), b.sexpr()),
            Choice(xs) => {
                let xs: Vec<String> = xs.iter().map(Expr::sexpr).collect();
                format!("(| {})", xs.join(" "))
            }
            Is(x, t) => format!("(is {} {})", x.sexpr(), t.show()),
            Error => "<error>".into(),
        }
    }
}
