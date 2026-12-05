//! Liveness: a register is live at a point if something later may still read it. Over a wait,
//! what is live is what the frame saves; over a call, what must keep a score of its own (and go on
//! the stack when the call can come back).

use super::{End, Func, Op, Reg, Wake};

/// Which registers are live where.
pub struct Live {
    /// Live at the start of each block.
    pub live_in: Vec<Vec<bool>>,
}

/// Every register an end reads, and the blocks whose live-in it needs.
fn end_uses(e: &End, out: &mut Vec<Reg>) {
    let mut a = |x: &super::Arg| {
        if let super::Arg::Reg(r) = x {
            out.push(*r);
        }
    };
    match e {
        End::Branch(c, ..) => a(c),
        End::Return(Some(x)) => a(x),
        End::Wait(Wake::Ticks(x), _) => a(x),
        End::Wait(Wake::Call { args, .. }, _) => args.iter().for_each(|(_, x)| a(x)),
        End::Jump(_)
        | End::JumpAs(..)
        | End::Return(None)
        | End::Leave
        | End::Wait(Wake::Retry | Wake::Parallel(_), _) => {}
    }
}

impl Live {
    pub fn of(f: &Func) -> Live {
        let n = f.regs.len();
        let nb = f.blocks.len();
        let mut live_in = vec![vec![false; n]; nb];
        // Iterate to a fixpoint (blocks backwards, which is usually the fast order).
        loop {
            let mut changed = false;
            for b in (0..nb).rev() {
                let now = Live::block_in(f, b, &live_in);
                if now != live_in[b] {
                    live_in[b] = now;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        Live { live_in }
    }

    /// What is live at the end of block `b` (before its end reads anything).
    pub fn out_of(f: &Func, b: usize, live_in: &[Vec<bool>]) -> Vec<bool> {
        let mut live = vec![false; f.regs.len()];
        if let Some(e) = &f.blocks[b].end {
            for s in Func::succs(e) {
                for (r, l) in live_in[s].iter().enumerate() {
                    if *l {
                        live[r] = true;
                    }
                }
            }
            let mut u = Vec::new();
            end_uses(e, &mut u);
            for r in u {
                live[r] = true;
            }
        }
        for r in &f.pinned {
            live[*r] = true;
        }
        live
    }

    fn block_in(f: &Func, b: usize, live_in: &[Vec<bool>]) -> Vec<bool> {
        let mut live = Live::out_of(f, b, live_in);
        for (op, _) in f.blocks[b].ops.iter().rev() {
            Live::step_back(f, op, &mut live, live_in);
        }
        live
    }

    /// Live before `op`, from live after it.
    pub fn step_back(f: &Func, op: &Op, live: &mut [bool], live_in: &[Vec<bool>]) {
        if let Some(d) = Func::def(op)
            && !f.pinned.contains(&d)
        {
            live[d] = false;
        }
        let mut u = Vec::new();
        Func::uses(op, &mut u);
        if let Op::Each(_, body) = op {
            for (r, l) in live_in[*body].iter().enumerate() {
                if *l {
                    u.push(r);
                }
            }
        }
        for r in u {
            live[r] = true;
        }
    }

    /// What is live after each op of block `b` (index `i`: after op `i`).
    pub fn after_ops(&self, f: &Func, b: usize) -> Vec<Vec<bool>> {
        let ops = &f.blocks[b].ops;
        let mut out = vec![Vec::new(); ops.len()];
        let mut live = Live::out_of(f, b, &self.live_in);
        for (i, (op, _)) in ops.iter().enumerate().rev() {
            out[i] = live.clone();
            Live::step_back(f, op, &mut live, &self.live_in);
        }
        out
    }
}
