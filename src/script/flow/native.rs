//! Built-in calls as statements (`party.say`, `sound`, `particles`, entity methods...): their
//! commands, as [`Op::Run`] lines and [`Op::Text`] for text with runtime values in it.

use super::expr::{V, is_item_fn};
use super::text::Piece;
use super::{Arg, Fb, Num, Op, Part, Picked};
use crate::check::CallInfo;
use crate::expand::Value;
use crate::script::entities::{EntRef, Place};
use crate::script::particles::{self, Shape};
use crate::script::{Compiler, Unsup};
use crate::syntax::ast::{self, Expr, ExprKind};
use crate::syntax::diag::Diagnostic;
use crate::syntax::source::Span;
use crate::version::commands::{self as cmd, TextPart, TitleKind};
use crate::version::registries::RegistryKind;

type R = Result<(), Unsup>;

fn line(s: String) -> Vec<Part> {
    vec![Part::Lit(s)]
}

/// Plain command lines.
pub fn run(b: &mut Fb, lines: Vec<String>) {
    if !lines.is_empty() {
        b.op(Op::Run(lines.into_iter().map(line).collect(), false));
    }
}

impl<'a> Compiler<'a> {
    /// A call statement of a built-in.
    pub fn native_stmt(
        &mut self,
        b: &mut Fb,
        name: &str,
        call: &Expr,
        callee: &Expr,
        args: &[ast::Arg],
        info: &CallInfo,
    ) -> R {
        let mut by_param: Vec<Option<&Expr>> = vec![None; 8];
        for (a, &i) in args.iter().zip(&info.args) {
            if i < by_param.len() {
                by_param[i] = Some(&a.value);
            }
        }
        let recv = match &callee.kind {
            // A box (`box`, `box.at(mark)`): read from the source by [`super::boxes`].
            ExprKind::Member(..) if name.starts_with("Box.") => None,
            ExprKind::Member(base, _) => Some(self.lower(b, base)?),
            _ => None,
        };
        // A player chosen at runtime (`party.random()`): the call runs as them.
        if let Some(V::Picked(pk)) = &recv {
            let pk = pk.clone();
            if !name.starts_with("Player.") {
                return Err(Unsup::new(
                    call.span,
                    format!("`{name}` on a chosen player"),
                ));
            }
            let from = b.f.blocks[b.cur].ops.len();
            let at = b.cur;
            self.native(b, name, Some(V::Player), &by_param, call)?;
            if b.cur != at {
                return Err(Unsup::new(
                    call.span,
                    format!("`{name}` on a chosen player"),
                ));
            }
            self.as_picked(b, from, &pk);
            return Ok(());
        }
        self.native(b, name, recv, &by_param, call)
    }

    /// The commands added since op `from` (for the player the call runs as), run as the chosen
    /// player `pk`: one command as `@r` directly; more under a tag, so they all reach the same
    /// player.
    fn as_picked(&mut self, b: &mut Fb, from: usize, pk: &Picked) {
        let ops = b.f.blocks[b.cur].ops.split_off(from);
        let count: usize = ops
            .iter()
            .map(|(op, _)| match op {
                Op::Run(lines, _) => lines.len(),
                Op::Text { pieces, .. } if Piece::rich(pieces).is_some() => 1,
                Op::Text { .. } => 2,
                _ => 0,
            })
            .sum();
        let (sel, tag) = match pk {
            Picked::Random if count <= 1 => (cmd::RANDOM_PLAYER.to_string(), None),
            Picked::Random => {
                let tag = format!("{}.r.{}", self.names.ns, b.f.path.replace('/', "."));
                run(
                    b,
                    vec![
                        cmd::tag_remove(cmd::ALL_PLAYERS, &tag),
                        cmd::tag_add(cmd::RANDOM_PLAYER, &tag),
                    ],
                );
                (format!("@a[tag={tag},limit=1]"), Some(tag))
            }
            Picked::Tag(t) => (format!("@a[tag={t},limit=1]"), None),
        };
        let wrap = format!("execute as {sel} run ");
        for (op, at) in ops {
            let op = match op {
                Op::Run(lines, out) => Op::Run(
                    lines
                        .into_iter()
                        .map(|mut l| {
                            l.insert(0, Part::Lit(wrap.clone()));
                            l
                        })
                        .collect(),
                    out,
                ),
                Op::Text {
                    template,
                    prefix,
                    pieces,
                } => Op::Text {
                    template: format!("{wrap}{template}"),
                    prefix,
                    pieces,
                },
                op => op,
            };
            b.f.blocks[b.cur].ops.push((op, at));
        }
        if let Some(t) = tag {
            run(b, vec![cmd::tag_remove(cmd::ALL_PLAYERS, &t)]);
        }
    }

    fn native(
        &mut self,
        b: &mut Fb,
        name: &str,
        recv: Option<V>,
        args: &[Option<&Expr>],
        call: &Expr,
    ) -> R {
        let span = call.span;
        let arg = |i: usize| args.get(i).copied().flatten();
        let need = |i: usize, what: &str| {
            arg(i).ok_or_else(|| Unsup::new(span, format!("`{name}` without its {what}")))
        };
        // `party.near(x, r)` as the receiver: players near a place. `party.inside(x)`: the
        // players in its box.
        let (wrap, party) = match &recv {
            Some(V::Near(place, r)) => self.near_targets(place, *r),
            Some(V::Inside(p)) => (String::new(), self.inside_selector(p)),
            _ => (String::new(), cmd::ALL_PLAYERS.to_string()),
        };
        if matches!(recv, Some(V::Near(..) | V::Inside(..)))
            && !matches!(
                name,
                "Party.say" | "Party.title" | "Party.effect" | "Party.clear_effect"
            )
        {
            return Err(Unsup::new(span, format!("`{name}` on a group of players")));
        }
        if let Some(r) = self.entity_method(b, name, call)? {
            return self.entity_call(b, name, &r, args, call);
        }
        if name.starts_with("Box.") {
            return self.box_call(b, name, args, call);
        }
        match name {
            "Room.lock_doors"
            | "Room.unlock_doors"
            | "Floor.lock_doors"
            | "Floor.unlock_doors"
            | "Building.lock_doors"
            | "Building.unlock_doors" => {
                let base = base_of(call)
                    .ok_or_else(|| Unsup::new(span, format!("`{name}` without its place")))?;
                let p = self.elem_of(&b.lx(), base)?;
                let lines = self.lock_doors_cmds(&p, name.ends_with(".lock_doors"), span)?;
                run(b, lines);
                Ok(())
            }
            "Party.effect" => {
                let (id, ticks, amp) = self.effect_args(b, args, span)?;
                run(
                    b,
                    vec![format!(
                        "{wrap}{}",
                        cmd::effect_give(&party, &id, ticks, amp, false)
                    )],
                );
                Ok(())
            }
            "Party.clear_effect" => {
                let id_e = need(0, "effect")?;
                let id = self.registry_id(b, id_e, RegistryKind::Effect)?;
                run(b, vec![format!("{wrap}{}", cmd::effect_clear(&party, &id))]);
                Ok(())
            }
            "spawn_near" => {
                let at = self.place_of(&b.lx(), need(0, "place")?)?;
                let what = need(1, "element")?;
                let built = self
                    .tree
                    .node(&b.inst)
                    .and_then(|n| n.script_items.iter().find(|(id, _)| *id == what.id))
                    .map(|(_, i)| i)
                    .ok_or_else(|| {
                        Unsup::new(
                            what.span,
                            "spawning this (write an element: `<murk_shade/>`)",
                        )
                    })?;
                let n = b.counters.entry("spawn").or_insert(0);
                *n += 1;
                let base = format!("{}.spawn{n}", b.f.path);
                let mut f = crate::datapack::Function::new();
                self.spawn_near(&base, &mut f, &at, built, span)?;
                // Spawning runs the mobs' `spawn` handlers there and then: anything may run.
                let lines: Vec<Vec<Part>> = f
                    .lines()
                    .iter()
                    .filter(|l| !l.is_empty() && !l.starts_with('#'))
                    .map(|l| line(l.clone()))
                    .collect();
                b.op(Op::Run(lines, true));
                Ok(())
            }
            "Party.say" | "Player.actionbar" | "Player.tell" => {
                let pieces = self.text(b, need(0, "text")?)?;
                let template = if name == "Party.say" {
                    format!("{wrap}{}", cmd::tellraw(&party, "\u{0}"))
                } else if name == "Player.tell" {
                    cmd::tellraw(cmd::SELF, "\u{0}")
                } else {
                    cmd::title(cmd::SELF, TitleKind::Actionbar, "\u{0}")
                };
                self.text_op(b, template, Vec::new(), pieces, span)
            }
            "Party.title" => {
                let title = self.text(b, need(0, "title")?)?;
                let sub = match arg(1) {
                    Some(e) => self.text(b, e)?,
                    None => vec![Piece::Lit(String::new())],
                };
                let t1 = format!("{wrap}{}", cmd::title(&party, TitleKind::Subtitle, "\u{0}"));
                self.text_op(b, t1, Vec::new(), sub, span)?;
                let t2 = format!("{wrap}{}", cmd::title(&party, TitleKind::Title, "\u{0}"));
                self.text_op(b, t2, Vec::new(), title, span)
            }
            "sound" => {
                let at = self.place_of(&b.lx(), need(0, "place")?)?;
                let id = self.registry_id(b, need(1, "sound")?, RegistryKind::Sound)?;
                let volume = self.const_real(b, arg(2), 1.0)?;
                let pitch = self.const_real(b, arg(3), 1.0)?;
                let l = match &at {
                    Place::Fixed(p) => cmd::playsound(&id, cmd::ALL_PLAYERS, *p, volume, pitch),
                    Place::Ent(r) => self.ent_run(
                        r,
                        &cmd::playsound_here(&id, cmd::ALL_PLAYERS, volume, pitch),
                    ),
                };
                run(b, vec![l]);
                Ok(())
            }
            "particles" => self.particles(b, args, span),
            "command" => {
                let pieces = self.text(b, need(0, "command")?)?;
                let l = Piece::plain(&pieces)
                    .ok_or_else(|| Unsup::new(span, "`command` with `{...}` in it"))?;
                let l = l.trim().trim_start_matches('/').to_string();
                if l.is_empty() || l.contains('\n') {
                    return Err(Unsup::new(span, "an empty or multi-line `command`"));
                }
                run(b, vec![l]);
                Ok(())
            }
            "Party.checkpoint" => {
                let at = self.elem_of(&b.lx(), need(0, "place")?)?;
                let spot = self.tree.road_spot(&at);
                let p = [spot.x, spot.y, spot.z];
                let i = match self.checkpoints.iter().position(|q| *q == p) {
                    Some(i) => i,
                    None => {
                        self.checkpoints.push(p);
                        self.checkpoints.len() - 1
                    }
                };
                let cp = self.names.global("checkpoint");
                run(
                    b,
                    vec![
                        cmd::score_set(&cp.name, &cp.obj, i as i32 + 1),
                        cmd::spawnpoint(cmd::ALL_PLAYERS, p),
                    ],
                );
                Ok(())
            }
            "Party.give" | "Player.give" => {
                let item = need(0, "item")?;
                // An item element placed in a record (`for item in items.children`): its stack.
                let elem = match &item.kind {
                    ExprKind::Name(_) => {
                        let m = b.mark();
                        let v = self.lower(b, item);
                        b.rollback(m);
                        match v {
                            Ok(V::Elem(p)) => Some(p),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                let stack = match elem {
                    Some(p) => {
                        let node = self.tree.node(&p);
                        let st = node.and_then(|n| crate::items::stack(self.initial, n));
                        Some(st.ok_or_else(|| Unsup::new(item.span, "giving this element"))?)
                    }
                    None => self.give_stack(b, item)?,
                };
                let Some(stack) = stack else {
                    return Ok(());
                };
                let n = match arg(1) {
                    Some(e) => self.const_int(b, e)?,
                    None => 1,
                };
                if n <= 0 {
                    return Ok(());
                }
                let total = u32::from(stack.count).saturating_mul(n as u32);
                let who = if name == "Party.give" {
                    cmd::ALL_PLAYERS
                } else {
                    cmd::SELF_PLAYER
                };
                run(b, vec![cmd::give(who, &stack, total)]);
                Ok(())
            }
            // `party.take(glowcap, 5);`: the take, its result unused.
            n if is_item_fn(n) => {
                self.lower(b, call)?;
                Ok(())
            }
            other => {
                let shown = match &call.kind {
                    ExprKind::Call(c, _) => self.src(c.span).to_string(),
                    _ => other.to_string(),
                };
                Err(Unsup::new(span, format!("`{shown}`")))
            }
        }
    }

    /// A text op, if the text has few enough runtime cases.
    pub fn text_op(
        &mut self,
        b: &mut Fb,
        template: String,
        prefix: Vec<TextPart>,
        pieces: Vec<Piece>,
        span: Span,
    ) -> R {
        if !super::text::fits(&pieces) {
            return Err(Unsup::new(span, "text with this many runtime cases"));
        }
        b.op(Op::Text {
            template,
            prefix,
            pieces,
        });
        Ok(())
    }

    fn particles(&mut self, b: &mut Fb, args: &[Option<&Expr>], span: Span) -> R {
        let arg = |i: usize| args.get(i).copied().flatten();
        let need = |i: usize, what: &str| {
            arg(i).ok_or_else(|| Unsup::new(span, format!("`particles` without its {what}")))
        };
        let at = self.place_of(&b.lx(), need(0, "place")?)?;
        let pe = need(1, "particle")?;
        let id = self.registry_id(b, pe, RegistryKind::Particle)?;
        if crate::version::commands::particle_needs_options(&id) {
            return Err(Unsup::new(
                pe.span,
                format!("the particle `{id}` (it needs options)"),
            ));
        }
        let count = match arg(2) {
            Some(e) => self.const_int(b, e)?,
            None => 1,
        };
        let spread = self.const_real(b, arg(3), 0.0)?;
        let ring = self.opt_real(b, arg(4))?;
        let disc = self.opt_real(b, arg(5))?;
        let shape = match (ring, disc) {
            (None, None) => Shape::Burst,
            (Some((r, _)), None) => Shape::Ring(r),
            (None, Some((d, _))) => Shape::Disc(d),
            (Some(_), Some((_, e))) => {
                self.diags.push(
                    Diagnostic::error(e.span, "`particles` takes both `ring:` and `disc:`")
                        .note("one shape at a time: a ring, or a filled disc"),
                );
                return Ok(());
            }
        };
        for (r, e) in [ring, disc].into_iter().flatten() {
            if !(r > 0.0 && r <= particles::MAX_RADIUS) {
                self.diags.push(
                    Diagnostic::error(e.span, format!("a particle shape with a radius of {r}"))
                        .note(format!(
                            "a ring or disc is more than 0 and at most {} blocks across from its middle",
                            particles::MAX_RADIUS
                        )),
                );
                return Ok(());
            }
        }
        let steps = match arg(6) {
            None => vec![(0, shape, count)],
            Some(w) => {
                if shape == Shape::Burst {
                    self.diags.push(
                        Diagnostic::error(w.span, "`particles` takes `wave:` without `ring:` or `disc:`")
                            .note("a wave grows a ring or a disc: `particles(lamp, \"end_rod\", ring: 24, wave: 16t)`"),
                    );
                    return Ok(());
                }
                if let Place::Ent(r) = &at
                    && !matches!(r, EntRef::One(_))
                {
                    return Err(Unsup::new(
                        w.span,
                        "a wave round an entity known only at runtime (its steps run later, as the server)",
                    ));
                }
                let t = u32::try_from(self.ticks_of(b, w)?.max(0)).unwrap_or(0);
                particles::wave(shape, count, t)
            }
        };
        let [ox, oy, oz] = self.offset(b, arg(7))?;
        let mut now = Vec::new();
        for (t, shape, count) in steps {
            let mut lines = Vec::new();
            for p in particles::points(shape, count, spread) {
                lines.push(match &at {
                    Place::Fixed(c) => cmd::particle_at(
                        &id,
                        &cmd::pos([
                            particles::r2(c[0] + ox + p.dx),
                            particles::r2(c[1] + oy),
                            particles::r2(c[2] + oz + p.dz),
                        ]),
                        p.delta,
                        0.0,
                        p.count,
                    ),
                    // Around the middle of the entity.
                    Place::Ent(r) => self.ent_run(
                        r,
                        &cmd::particle_at(
                            &id,
                            &format!(
                                "~{} ~{} ~{}",
                                rel(particles::r2(ox + p.dx)),
                                rel(particles::r2(1.0 + oy)),
                                rel(particles::r2(oz + p.dz))
                            ),
                            p.delta,
                            0.0,
                            p.count,
                        ),
                    ),
                });
            }
            if t == 0 {
                now.extend(lines);
            } else {
                // A later step of a wave: its own function, scheduled (the call goes on).
                let n = b.counters.entry("wave").or_insert(0);
                *n += 1;
                let id = self.names.id(&format!("{}.wave{n}", b.f.path));
                let mut g = crate::datapack::Function::new();
                g.comment(&format!("A step of a particle wave, {t} ticks in."));
                for l in lines {
                    g.cmd(l);
                }
                g.cmd(cmd::return_value(1));
                self.emit_fn(id.clone(), g);
                now.push(cmd::schedule_append(&id.to_string(), t));
            }
        }
        run(b, now);
        Ok(())
    }

    /// The `execute` prefix and selector of `party.near(place, r)`.
    fn near_targets(&self, place: &Place, r: u32) -> (String, String) {
        match place {
            Place::Fixed(p) => (String::new(), cmd::players_near(*p, r)),
            Place::Ent(e) => (
                format!("execute {} at @s run ", self.ent_context(e)),
                cmd::players_within(r),
            ),
        }
    }

    /// The entity an entity method (`boss.wake()`) is called on, if `name` is one.
    fn entity_method(&self, b: &Fb, name: &str, call: &Expr) -> Result<Option<EntRef>, Unsup> {
        if !name.starts_with("Entity.") {
            return Ok(None);
        }
        let ExprKind::Call(callee, _) = &call.kind else {
            return Ok(None);
        };
        let ExprKind::Member(base, _) = &callee.kind else {
            return Ok(None);
        };
        self.ent_ref(&b.lx(), base).map(Some)
    }

    /// `effect(id, level:, duration:)`'s arguments: the effect id, ticks (`None`: for ever) and
    /// amplifier.
    fn effect_args(
        &mut self,
        b: &mut Fb,
        args: &[Option<&Expr>],
        span: Span,
    ) -> Result<(String, Option<i64>, i32), Unsup> {
        let id_e = args
            .first()
            .copied()
            .flatten()
            .ok_or_else(|| Unsup::new(span, "an effect without its id"))?;
        let id = self.registry_id(b, id_e, RegistryKind::Effect)?;
        let amp = match args.get(1).copied().flatten() {
            Some(e) => self.const_int(b, e)?,
            None => 0,
        };
        let ticks = match args.get(2).copied().flatten() {
            Some(e) => match self.lower(b, e)? {
                V::Const(Value::Duration(t)) => Some(t),
                V::Const(Value::None) => None,
                _ => return Err(Unsup::new(e.span, "a duration computed at runtime")),
            },
            None => None,
        };
        Ok((id, ticks, amp))
    }

    /// An entity method on `r`.
    fn entity_call(
        &mut self,
        b: &mut Fb,
        name: &str,
        r: &EntRef,
        args: &[Option<&Expr>],
        call: &Expr,
    ) -> R {
        let span = call.span;
        let arg = |i: usize| args.get(i).copied().flatten();
        let need = |i: usize, what: &str| {
            arg(i).ok_or_else(|| Unsup::new(span, format!("`{name}` without its {what}")))
        };
        match name {
            "Entity.wake" => {
                let lines = self.wake_cmds(r);
                run(b, lines);
                Ok(())
            }
            "Entity.remove_riders" => {
                // Its riders as written (a name over it), not the markers the runtime puts
                // there; `on passengers` reaches them while it dies, `@e` wouldn't.
                let l = format!(
                    "execute {} on passengers if entity @s[tag={}] run {}",
                    self.ent_context(r),
                    crate::realize::rider_tag(&self.names.ns),
                    cmd::kill_self()
                );
                run(b, vec![l]);
                Ok(())
            }
            "Entity.effect" => {
                let (id, ticks, amp) = self.effect_args(b, args, span)?;
                let l = self.ent_run(r, &cmd::effect_give("@s", &id, ticks, amp, false));
                run(b, vec![l]);
                Ok(())
            }
            "Entity.set_max_health" => {
                let (hp, n) = self.num(b, need(0, "health")?)?;
                let hp = b.coerce(hp, n, Num::Int);
                let h = self.names.sys("max_health");
                let (lo, hi) = cmd::MAX_HEALTH_RANGE;
                let ctx = self.ent_context(r);
                let mut lines = vec![
                    vec![
                        Part::Lit(format!(
                            "scoreboard players operation {} {} = ",
                            h.name, h.obj
                        )),
                        Part::Score(hp),
                    ],
                    // The attribute's range; 0 health would kill it.
                    line(cmd::when(
                        &cmd::matches(&h.name, &h.obj, &format!("..{}", lo - 1)),
                        &cmd::score_set(&h.name, &h.obj, lo),
                    )),
                    line(cmd::when(
                        &cmd::matches(&h.name, &h.obj, &format!("{}..", hi + 1)),
                        &cmd::score_set(&h.name, &h.obj, hi),
                    )),
                ];
                if let Arg::Const(c) = hp {
                    lines[0] = line(cmd::score_set(&h.name, &h.obj, c));
                }
                for store in [cmd::store_max_health_self(), cmd::store_health_self()] {
                    lines.push(line(format!(
                        "execute {ctx} {store} run scoreboard players get {} {}",
                        h.name, h.obj
                    )));
                }
                // Its boss bar counts hundredths of the new maximum.
                if let Some(bar) = self.bossbar_of(r) {
                    let h100 = self.names.sys("max_health100");
                    lines.push(line(cmd::score_op(
                        &h100.name, &h100.obj, "=", &h.name, &h.obj,
                    )));
                    lines.push(line(cmd::score_set("#sys.c100", &h.obj, 100)));
                    lines.push(line(cmd::score_op(
                        &h100.name,
                        &h100.obj,
                        "*=",
                        "#sys.c100",
                        &h.obj,
                    )));
                    for field in ["max", "value"] {
                        lines.push(line(format!(
                            "execute {} run scoreboard players get {} {}",
                            cmd::store_bossbar(&bar, field),
                            h100.name,
                            h100.obj
                        )));
                    }
                }
                b.op(Op::Run(lines, false));
                Ok(())
            }
            "Entity.show_name" => {
                if let EntRef::One(p) | EntRef::Many(p, _) = r
                    && self.invisible(p)
                {
                    self.warn(
                        span,
                        "this mob is invisible, so its name never shows".into(),
                        Some(
                            "the game hides the name tag of an invisible mob; drop the \
                             `invisibility` effect, or give it a name that rides it: \
                             `<text_display text=\"...\"/>` among its children"
                                .into(),
                        ),
                    );
                }
                let pieces = self.text(b, need(0, "name")?)?;
                let t = Piece::rich(&pieces)
                    .ok_or_else(|| Unsup::new(span, "a name with runtime values in it"))?;
                let l = self.ent_run(r, &cmd::show_name_self(&t));
                run(b, vec![l]);
                Ok(())
            }
            "Entity.teleport_to" | "Entity.walk_to" => {
                let to = need(0, "destination")?;
                // Something only known in the game (the attacker, one of a spawner's mobs): where
                // it is now.
                if let Some(at) = self.found_at_runtime(&b.lx(), to) {
                    if name == "Entity.walk_to" {
                        self.walks_at_once(span);
                    }
                    let lines = self.teleport_to_ent(r, &at);
                    run(b, lines);
                    return Ok(());
                }
                let spots = match self.lower(b, to)? {
                    V::Spots(s) => s,
                    V::Elem(p) => vec![self.stand_spot(&p)],
                    _ => return Err(Unsup::new(to.span, "this destination")),
                };
                if name == "Entity.walk_to" {
                    self.walks_at_once(span);
                }
                let lines = self.teleport_cmds(r, &spots);
                run(b, lines);
                Ok(())
            }
            "Entity.look_at" => {
                let to = need(0, "place")?;
                if let Some(at) = self.found_at_runtime(&b.lx(), to) {
                    let l = format!(
                        "execute {} at @s {} run {}",
                        self.ent_context(&at),
                        self.ent_context(r),
                        cmd::FACE_HERE
                    );
                    run(b, vec![l]);
                    return Ok(());
                }
                let p = self.elem_of(&b.lx(), to)?;
                let mut at = self.tree.center(&p);
                at[1] += 1.0;
                let l = self.ent_run(r, &cmd::face(at));
                run(b, vec![l]);
                Ok(())
            }
            _ => {
                let shown = match &call.kind {
                    ExprKind::Call(c, _) => self.src(c.span),
                    _ => name,
                };
                Err(Unsup::new(span, format!("`{shown}`")))
            }
        }
    }

    fn walks_at_once(&mut self, span: Span) {
        self.warn(
            span,
            "not yet: `walk_to` moves the entity there at once (like `teleport_to`)".into(),
            Some("walking along a path isn't built yet".into()),
        );
    }

    fn registry_id(&mut self, b: &mut Fb, e: &Expr, kind: RegistryKind) -> Result<String, Unsup> {
        match self.lower(b, e)? {
            V::Const(Value::Id { kind: k, id }) if k == kind => Ok(if id.contains(':') {
                id
            } else {
                format!("minecraft:{id}")
            }),
            _ => Err(Unsup::new(e.span, "an id computed at runtime")),
        }
    }

    /// A duration known when compiled, in ticks.
    pub fn ticks_of(&mut self, b: &mut Fb, d: &Expr) -> Result<i64, Unsup> {
        match self.lower(b, d)? {
            V::Const(Value::Duration(t)) => Ok(t),
            _ => Err(Unsup::new(d.span, "a duration computed at runtime")),
        }
    }

    /// An optional real known when compiled (`ring: 12`): its value and expression, or `None`
    /// when left out or `none`.
    fn opt_real<'e>(
        &mut self,
        b: &mut Fb,
        e: Option<&'e Expr>,
    ) -> Result<Option<(f64, &'e Expr)>, Unsup> {
        let Some(e) = e else {
            return Ok(None);
        };
        if matches!(self.lower(b, e)?, V::Const(Value::None)) {
            return Ok(None);
        }
        Ok(Some((self.const_real(b, Some(e), 0.0)?, e)))
    }

    /// An `offset: vec(x, y, z)` argument in blocks (none: no offset).
    fn offset(&mut self, b: &mut Fb, e: Option<&Expr>) -> Result<[f64; 3], Unsup> {
        let Some(e) = e else {
            return Ok([0.0; 3]);
        };
        match self.lower(b, e)? {
            V::Const(Value::None) => Ok([0.0; 3]),
            V::Const(Value::Native { func, args }) if func == "vec" => {
                let mut out = [0.0; 3];
                for (o, (_, v)) in out.iter_mut().zip(&args) {
                    if let Value::Real(r) = v {
                        *o = f64::from(r.0) / 100.0;
                    }
                }
                Ok(out)
            }
            _ => Err(Unsup::new(e.span, "an offset computed at runtime")),
        }
    }

    fn const_real(&mut self, b: &mut Fb, e: Option<&Expr>, default: f64) -> Result<f64, Unsup> {
        let Some(e) = e else {
            return Ok(default);
        };
        match self.num(b, e)? {
            (Arg::Const(v), n) => {
                let v = if n == Num::Int {
                    v.wrapping_mul(100)
                } else {
                    v
                };
                Ok(f64::from(v) / 100.0)
            }
            _ => Err(Unsup::new(
                e.span,
                "a volume, pitch or spread computed at runtime",
            )),
        }
    }

    pub fn const_int(&mut self, b: &mut Fb, e: &Expr) -> Result<i32, Unsup> {
        match self.num(b, e)? {
            (Arg::Const(v), Num::Int) => Ok(v),
            _ => Err(Unsup::new(e.span, "a count computed at runtime")),
        }
    }
}

/// What a method call is called on (`x` of `x.f()`).
fn base_of(call: &Expr) -> Option<&Expr> {
    match &call.kind {
        ExprKind::Call(callee, _) => match &callee.kind {
            ExprKind::Member(base, _) => Some(&**base),
            _ => None,
        },
        _ => None,
    }
}

/// A relative coordinate's offset (`~` alone for none).
fn rel(v: f64) -> String {
    if v == 0.0 { String::new() } else { cmd::num(v) }
}
