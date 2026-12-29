// SPDX-License-Identifier: Apache-2.0
//! Each procedural surface of the geometry is the `construction` of exactly
//! one of its surfaces, and each procedural curve of exactly one of its
//! curves (part 10, Topology and model records).

use std::collections::BTreeMap;

use crate::validate::record_finding;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

pub(in crate::validate) fn check_procedural_owners(ir: &CadIr, findings: &mut Vec<Finding>) {
    let geometry = &ir.geometry;
    let check_family = |findings: &mut Vec<Finding>,
                        kind: &str,
                        constructions: Vec<(&str, bool)>,
                        users: Vec<(Option<&str>, bool)>| {
        let mut counts: BTreeMap<&str, (usize, bool)> = constructions
            .into_iter()
            .map(|(id, has_fit)| (id, (0, has_fit)))
            .collect();
        for (construction, has_cache) in users {
            if let Some(id) = construction {
                if let Some((count, has_fit)) = counts.get_mut(id) {
                    *count += 1;
                    if !has_cache && *has_fit {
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
            }
        }
        for (id, (count, _)) in counts {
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
    };
    check_family(
        findings,
        "surface",
        geometry
            .procedural_surfaces
            .iter()
            .map(|p| (p.id.as_str(), p.cache_fit_tolerance().is_some()))
            .collect(),
        geometry
            .surfaces
            .iter()
            .map(|s| {
                (
                    s.geometry
                        .procedural_construction()
                        .map(cadmpeg_ir::ids::ProceduralSurfaceId::as_str),
                    s.geometry.solved_cache().is_some(),
                )
            })
            .collect(),
    );
    check_family(
        findings,
        "curve",
        geometry
            .procedural_curves
            .iter()
            .map(|p| (p.id.as_str(), p.cache_fit_tolerance().is_some()))
            .collect(),
        geometry
            .curves
            .iter()
            .map(|c| {
                (
                    c.geometry
                        .procedural_construction()
                        .map(cadmpeg_ir::ids::ProceduralCurveId::as_str),
                    c.geometry.solved_cache().is_some(),
                )
            })
            .collect(),
    );
}

#[cfg(test)]
mod tests;
