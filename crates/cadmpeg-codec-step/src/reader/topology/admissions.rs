// SPDX-License-Identifier: Apache-2.0
//! Document report for pcurve relations that the finite witness admits.
//!
//! The B-rep walker collects the located relations as facts. This module owns
//! the presentation policy: how many relations the one document warning names,
//! and the text of that warning.

use std::fmt;

use cadmpeg_core::text::NamedCount;
use crate::loss::StepLossCode;

/// One admitted pcurve relation, by the three source records that locate it.
pub(super) struct PcurveAdmission {
    pub(super) curve: u64,
    pub(super) surface: u64,
    pub(super) coedge_use: u64,
}

/// The one document warning, or `None` when no relation is admitted.
///
/// Every admitted relation shares one class of unproved invariant, so the
/// warning gives the count, names the first
/// relations in decode order, and gives the number it does not name.
pub(super) fn pcurve_admission_note(
    admissions: &[PcurveAdmission],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if admissions.is_empty() {
        return None;
    }
    Some(StepLossCode::PcurveGlobalFidelityUnproved.note(format!(
        "a finite endpoint and locus witness admits {} pcurve relation(s); global model-space point-set equality and direction are unproved: {}",
        admissions.len(),
        NamedCount::of(admissions)
    )))
}

impl fmt::Display for PcurveAdmission {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            output,
            "curve #{} on surface #{} at coedge use #{}",
            self.curve, self.surface, self.coedge_use
        )
    }
}

#[cfg(test)]
mod tests;
