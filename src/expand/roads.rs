//! Road styles, the part that needs the expander (docs/LAYOUT.md, "Road styles"; [`crate::roads`]
//! makes the networks, [`crate::late`] runs the builds).
//!
//! - **The instance.** An area (and a landform and a `<group layout="route">`) has a road: the inherited `road`,
//!   an element value, is expanded once there, at `<area>/road=/...` ([`Instance::road`]). It sees
//!   the area's properties, so `road.width` on the area is what its `<simple_road>` reads.
//! - **The build** (`fn build(box: Box, roads: Roads)`) reads the area's network: `roads.cells`
//!   and `roads.stretches`, each a [`Value::Native`] carrying its index, and draws at
//!   `box.at(spot)`.

use super::eval::Val;
use super::interp::{Place, mark_index};
use super::markup::{Expander, Siblings};
use super::value::Value;
use super::{Instance, Kind, Path, Props, ROAD_SEG, Role};
use crate::roads::{Cell, Line};
use crate::syntax::ast::Expr;
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;

/// The inherited property holding a road's design.
const PROPERTY: &str = "road";

/// Whether an element has a road: an area, a group laid out along one, and a landform (its access road;
/// and one written directly in the map has the road past it).
pub(super) fn has_road(inst: &Instance) -> bool {
    match &inst.kind {
        Kind::Native(n) if n == "area" || crate::terrain::features::form(n).is_some() => true,
        Kind::Native(n) if n == "group" => inst
            .attrs
            .iter()
            .any(|a| a.role == Role::Layout && a.value.to_text() == "route"),
        _ => false,
    }
}

/// The index a `Spot` or a `Stretch` value carries.
pub(super) fn index(v: &Value, func: &str) -> Option<i32> {
    mark_index(v, func)
}

fn indexed(func: &str, i: usize) -> Value {
    Value::Native {
        func: func.into(),
        args: vec![("i".into(), Value::Int(i as i32))],
    }
}

fn kind_value(k: crate::roads::RoadKind) -> Value {
    Value::Enum {
        ty: "RoadKind".into(),
        variant: k.name().into(),
    }
}

impl<'a> Expander<'a> {
    /// The road's design of the element at `path`, where `props` are in effect.
    pub(super) fn road_of(
        &mut self,
        path: &Path,
        props: &Props,
        span: Span,
    ) -> Option<Box<Instance>> {
        let road = props.values().find(|p| p.name == PROPERTY)?;
        if let Value::Runtime(_) = &road.value {
            self.road_error(
                Diagnostic::error(span, "the `road` here depends on the state, but a road is drawn once")
                    .note("a road's design is decided when the map is compiled; things along it can follow the state (`<along every={12}><lamp lit={lit}/></along>`)"),
            );
            return None;
        }
        let ts = self.markup_of(&Val::V(road.value.clone()))?;
        let els = self.elements(&ts);
        let before = self.diags.len();
        let mut out = Vec::new();
        let (mut sibs, parent) = (Siblings::default(), path.child(ROAD_SEG));
        self.thunks(&els, &parent, props, &mut sibs, &mut out);
        self.take_picks();
        // (The same design is expanded for every area: an error in it is one error.)
        for d in self.diags.split_off(before) {
            self.road_error(d);
        }
        let mut out = out.into_iter();
        let road = out.next()?;
        if !road
            .walk()
            .iter()
            .any(|n| n.kind == Kind::Native("road_bed".into()))
        {
            self.road_error(
                Diagnostic::error(road.span, format!("`<{}>` is no road: it has no `<road_bed>`", road.tag))
                    .note("a road's design is rooted in `<road_bed width={...}>`, which says what the terrain levels for it"),
            );
            return None;
        }
        Some(Box::new(road))
    }

    /// Reports `d` unless it was reported already.
    fn road_error(&mut self, d: Diagnostic) {
        let dup = |x: &Diagnostic| x.message == d.message && x.span == d.span;
        if !self.diags.iter().any(dup) {
            self.diags.push(d);
        }
    }

    /// The column a `Spot`'s index names.
    pub(super) fn road_spot(&self, i: i32) -> Option<&Cell> {
        self.roads.as_ref()?.cells.get(usize::try_from(i).ok()?)
    }

    fn road_line(&self, v: &Value) -> Option<&Line> {
        let i = index(v, "Stretch")?;
        self.roads.as_ref()?.lines.get(usize::try_from(i).ok()?)
    }

    /// `roads.cells`, `stretch.end`, `spot.out`...
    pub(super) fn road_member(&self, name: &str, of: &Value) -> Option<Value> {
        let list = |func: &str, n: usize| Value::List((0..n).map(|i| indexed(func, i)).collect());
        let net = self.roads.as_ref()?;
        match name {
            "Roads.cells" => return Some(list("Spot", net.cells.len())),
            "Roads.stretches" => return Some(list("Stretch", net.lines.len())),
            _ => {}
        }
        if let Some(l) = self.road_line(of) {
            return Some(match name {
                "Stretch.kind" => kind_value(l.kind),
                "Stretch.start" => Value::Int(l.start()),
                "Stretch.end" => Value::Int(l.end()),
                _ => return None,
            });
        }
        let c = self.road_spot(index(of, "Spot")?)?;
        Some(match name {
            "Spot.kind" => kind_value(c.kind),
            "Spot.out" => Value::Int(c.out),
            "Spot.side" => Value::Enum {
                ty: "Side".into(),
                variant: ["left", "center", "right"][(c.side + 1) as usize].into(),
            },
            "Spot.edge" => Value::Bool(c.edge),
            "Spot.half" => Value::Bool(c.half),
            "Spot.bridge" => Value::Bool(c.bridge),
            "Spot.deck" => Value::Bool(c.deck),
            "Spot.water" => Value::Bool(c.water),
            "Spot.under" => Value::Bool(c.under),
            "Spot.clear" => Value::Int(c.clear),
            "Spot.distance" => Value::Int(c.distance),
            _ => return None,
        })
    }

    /// `stretch.at(distance, side, out)`, `box.at(spot)`.
    pub(super) fn road_call(
        &self,
        func: &str,
        recv: Option<&Value>,
        vals: &[(String, Value)],
    ) -> Option<Value> {
        let arg = |name: &str| vals.iter().find(|(n, _)| n == name).map(|(_, v)| v);
        let int = |name: &str, or: i32| match arg(name) {
            Some(Value::Int(n)) => *n,
            _ => or,
        };
        match func {
            "Stretch.at" => {
                let i = usize::try_from(index(recv?, "Stretch")?).ok()?;
                let side = match arg("side").map(Value::to_text).as_deref() {
                    Some("left") => -1,
                    Some("right") => 1,
                    _ => 0,
                };
                let at = self
                    .roads
                    .as_ref()?
                    .at(i, int("distance", 0), side, int("out", 1));
                Some(at.map_or(Value::None, |i| indexed("Spot", i)))
            }
            "Box.at" => {
                let i = index(arg("mark")?, "Spot")?;
                Some(indexed("Box", usize::try_from(i).ok()?))
            }
            _ => None,
        }
    }

    /// Whether a `Box` call in a road's build is one it can make: blocks set at a spot.
    pub(super) fn draws_a_road(&mut self, e: &Expr, func: &str, place: &Place) -> bool {
        let name = func.trim_start_matches("Box.");
        if !matches!(name, "set" | "clear" | "footing") {
            self.diags.push(
                Diagnostic::error(e.span, format!("a road's build can't use `box.{name}`"))
                    .note("it sets blocks at the road's spots (`box.at(c).set(0, -1, 0, \"gravel\")`), posts down to the ground or the bed (`box.at(c).footing(0, -2, 0, \"oak_log\")`), and places things at them (`place(<lamppost/>, at: spot)`)"),
            );
            return false;
        }
        if matches!(place, Place::Own) {
            self.diags.push(
                Diagnostic::error(e.span, "a road has no box of its own to draw in")
                    .note("draw at its spots: `for c in roads.cells { box.at(c).set(0, -1, 0, \"gravel\"); }`"),
            );
            return false;
        }
        true
    }
}
