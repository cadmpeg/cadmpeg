// SPDX-License-Identifier: Apache-2.0
//! Each procedural surface of the geometry is the `construction` of exactly
//! one of its surfaces, and each procedural curve of exactly one of its
//! curves (part 10, Topology and model records).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::validate::record_finding;
use cadmpeg_ir::brep::procedural_carriers;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

pub(in crate::validate) fn check_procedural_owners(ir: &CadIr, findings: &mut Vec<Finding>) {
    let geometry = &ir.geometry;
    let surfaces = procedural_carriers(&geometry.surfaces);
    for construction in &geometry.procedural_surfaces {
        let carriers = surfaces.get(construction.id.as_str());
        check_construction(
            findings,
            "surface",
            construction.id.as_str(),
            construction.cache_fit_tolerance().is_some(),
            carriers
                .into_iter()
                .flatten()
                .map(|carrier| carrier.geometry.solved_cache().is_some()),
        );
    }
    let curves = procedural_carriers(&geometry.curves);
    for construction in &geometry.procedural_curves {
        let carriers = curves.get(construction.id.as_str());
        check_construction(
            findings,
            "curve",
            construction.id.as_str(),
            construction.cache_fit_tolerance().is_some(),
            carriers
                .into_iter()
                .flatten()
                .map(|carrier| carrier.geometry.solved_cache().is_some()),
        );
    }
}

/// `cached` states for each carrier of the construction whether it has a solved
/// cache.
fn check_construction(
    findings: &mut Vec<Finding>,
    kind: &str,
    id: &str,
    has_fit: bool,
    cached: impl Iterator<Item = bool>,
) {
    let mut count = 0_usize;
    for (position, has_cache) in (1_usize..).zip(cached) {
        count = position;
        if !has_cache && has_fit {
            record_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                Some(id),
                cadmpeg_ir::rule!(
                    "topology.procedural-cacheless-carrier-has-fit-tolerance",
                    "cacheless procedural {kind} carries a cache_fit_tolerance"
                ),
            );
        }
    }
    if count != 1 {
        record_finding(
            findings,
            Check::ReferentialIntegrity,
            Severity::Error,
            Some(id),
            cadmpeg_ir::rule!(
                "topology.procedural-construction-construction-exactly-one",
                "procedural {kind} is the construction of {count} {kind}s; it is the construction of exactly one"
            ),
        );
    }
}

#[cfg(test)]
mod tests;
