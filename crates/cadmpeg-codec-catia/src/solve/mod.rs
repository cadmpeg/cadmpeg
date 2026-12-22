//! Combinatorial solvers plus the byte-table readers that feed them.
//!
//! `incidence`, `matching`, and `union_find` are pure combinatorial primitives
//! over integer node indices. `missing_edge` and `mesh_quotient` also carry
//! byte parsers for the standard-family trim-mesh and boundary tables.

#[cfg(test)]
macro_rules! catia_test_context {
    ($ctx:ident) => {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let ($ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
            .expect("build the decode context");
    };
}

use cadmpeg_core::decode::WorkBudget;

pub(crate) mod incidence;
pub(crate) mod matching;
pub(crate) mod mesh_gauge;
pub(crate) mod mesh_quotient;
pub(crate) mod missing_edge;
pub(crate) mod union_find;

/// Charge `count` steps of `work` units each. The budget and every counter it
/// draws on end as they do after one charge for each step.
fn charge_steps(budget: &WorkBudget, count: usize, work: usize) -> bool {
    let paid = budget
        .remaining()
        .checked_div(work)
        .map_or(count, |affordable| affordable.min(count));
    budget.charge_by(paid * work) && (paid == count || budget.charge_by(work))
}

#[cfg(test)]
mod tests;
