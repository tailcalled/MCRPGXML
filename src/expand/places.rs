//! After expansion: reactive `{% if %}`s and runtime text choices in places written once
//! (docs/SCRIPT.md, "Where reactive `{% if %}` works"). The checker reports the ones whose
//! condition reads state directly; this pass finds the rest, whose runtime value came in
//! through a param (`<named label={<text>{% if lit %}...</text>}/>` reaching an entity's
//! `name`), with the same words ([`crate::check::places`]).

use super::value::{Residual, Value};
use super::{Instance, Kind};
use crate::check::places::{Place, TextPlace, if_inside, text_choice};
use crate::syntax::ast::Registry;
use crate::syntax::diag::Diagnostic;

/// Errors for every reactive `{% if %}` (a [`Kind::Switch`]) inside something written once,
/// and every runtime text choice written into the world once, under `root`.
pub fn check(root: &Instance) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    walk(root, None, &mut out);
    out
}

fn walk(n: &Instance, place: Option<Place>, out: &mut Vec<Diagnostic>) {
    if n.kind == Kind::Switch
        && let Some(p) = place
    {
        let reads = n
            .children
            .iter()
            .find_map(|c| match &c.kind {
                Kind::Case {
                    cond: Some(Value::Runtime(r)),
                } => Some(super::markup::reads_text(r)),
                _ => None,
            })
            .unwrap_or_else(|| "runtime values".into());
        out.push(if_inside(p, n.span, &reads));
        // One error per `{% if %}`: what is inside it is the same mistake.
        return;
    }
    let text_attr = |name: &str, tp: TextPlace, out: &mut Vec<Diagnostic>| {
        if let Some(a) = n.attr(name)
            && let Some(r) = choice(&a.value)
        {
            out.push(text_choice(
                tp,
                a.span.unwrap_or(n.span),
                &super::markup::reads_text(r),
            ));
        }
    };
    let text_children = |tp: TextPlace, out: &mut Vec<Diagnostic>| {
        text_attr("children", tp, out);
        for c in &n.children {
            if let Kind::Text(v) = &c.kind
                && let Some(r) = choice(v)
            {
                out.push(text_choice(tp, c.span, &super::markup::reads_text(r)));
            }
        }
    };
    let inner = match &n.kind {
        Kind::Vanilla { registry, .. } => match registry {
            Registry::Item => {
                text_attr("name", TextPlace::ItemName, out);
                Some(Place::Item)
            }
            Registry::Entity => {
                text_attr("name", TextPlace::EntityName, out);
                Some(Place::Entity)
            }
            Registry::Block => Some(Place::Container),
        },
        Kind::Native(name) => {
            match name.as_str() {
                "lore" => text_children(TextPlace::Lore, out),
                "page" => text_children(TextPlace::Page, out),
                "building" => text_attr("sign", TextPlace::Sign, out),
                _ => {}
            }
            Place::of_native(name).or(place)
        }
        _ => place,
    };
    for c in &n.children {
        walk(c, inner, out);
    }
    for (_, s) in &n.script_items {
        // An item a script gives is an item from its root (`<gem/>` whose markup is an
        // `{% if %}`); an element it spawns is decided when it is spawned.
        let given = s.path.0.iter().rev().nth(1).is_some_and(|p| p == "give");
        walk(s, given.then_some(Place::Item), out);
    }
}

/// The first runtime choice (an `{% if %}` in `<text>`, or an `if`) in a value, if any.
fn choice(v: &Value) -> Option<&Residual> {
    match v {
        Value::Runtime(r) => first_if(r),
        _ => None,
    }
}

fn first_if(r: &Residual) -> Option<&Residual> {
    match r {
        Residual::If(..) => Some(r),
        Residual::Const(Value::Runtime(x)) => first_if(x),
        Residual::Const(_) | Residual::State { .. } | Residual::Builtin(_) => None,
        Residual::Via { value, .. } => first_if(value),
        Residual::Member(a, _) | Residual::Unary(_, a) | Residual::Styled(_, a) => first_if(a),
        Residual::Binary(_, a, b)
        | Residual::Range(a, b, _)
        | Residual::Hovered(a, b)
        | Residual::Clicked(_, a, b) => first_if(a).or_else(|| first_if(b)),
        Residual::Call { recv, args, .. } => recv
            .as_deref()
            .and_then(first_if)
            .or_else(|| args.iter().find_map(first_if)),
    }
}
