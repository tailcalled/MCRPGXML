//! Tests only: which attributes of which built-in elements the compiler reads
//! (`crate::param_audit_tests`). [`Instance::attr`](super::Instance::attr) and
//! [`Instance::slot_in`](super::Instance::slot_in) call [`record`]; recording is off until a
//! test calls [`start`], and per thread, so other tests running alongside don't mix in.

use std::cell::RefCell;
use std::collections::BTreeSet;

use super::Kind;

thread_local! {
    static READS: RefCell<Option<BTreeSet<(String, String)>>> = const { RefCell::new(None) };
}

/// The element a read is counted against: a native element's name (`room`), a vanilla
/// registry's shared signature (`block`, `item`, `entity`), or `component` for anything
/// else (placements are read on those too).
pub fn key(kind: &Kind) -> String {
    match kind {
        Kind::Native(n) => n.clone(),
        Kind::Vanilla { registry, .. } => registry.prefix().to_string(),
        _ => "component".to_string(),
    }
}

/// Notes that the compiler read attribute `name` of an element of this kind.
pub fn record(kind: &Kind, name: &str) {
    READS.with(|r| {
        if let Some(set) = r.borrow_mut().as_mut() {
            set.insert((key(kind), name.to_string()));
        }
    });
}

/// Starts recording on this thread (dropping anything recorded before).
pub fn start() {
    READS.with(|r| *r.borrow_mut() = Some(BTreeSet::new()));
}

/// Stops recording and returns every (element, attribute) read since [`start`].
pub fn take() -> BTreeSet<(String, String)> {
    READS.with(|r| r.borrow_mut().take().unwrap_or_default())
}
