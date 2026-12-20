// SPDX-License-Identifier: Apache-2.0
//! Coedge-local 3D curves that FIN records state through trimmed curves.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{Curve, CurveGeometry};
use cadmpeg_ir::ids::{CoedgeId, CurveId};
use cadmpeg_ir::topology::{CoedgeUseCurve, ParameterInterval};

use super::extras::PrimaryExtras;
use crate::xt::graph::ParsedStreams;
use crate::xt::identity::{XtIdentityKind, XtProfiles, XtScopeRole};
use crate::xt::issue::XtLoss;
use crate::xt::node_kind::NodeKind;
use crate::xt::project::ordered_curve_candidates;
use crate::xt::record::FixedLayout;

/// One resolved coedge-local 3D curve.
pub(crate) struct CoedgeCurveFact {
    /// FIN-carried identity of the owning coedge.
    pub(crate) fin_xmt: u32,
    /// Neutral curve carrier.
    pub(crate) curve: CurveId,
    /// Solved curve geometry, used when the shared projection emitted no carrier.
    pub(crate) geometry: CurveGeometry,
    /// Ordered parameter interval on the carrier.
    pub(crate) parameters: [f64; 2],
}

/// The coedge-local 3D curves one transmit stream states.
pub(crate) struct StreamCoedgeCurves {
    /// Global ordinal of the stream.
    pub(crate) ordinal: usize,
    /// Resolved local curves.
    pub(crate) facts: Vec<CoedgeCurveFact>,
    /// Local curve references with no resolvable carrier or interval.
    pub(crate) unresolved: usize,
    /// Surface curves with no serialized parameter-space carrier.
    pub(crate) unserialized_pcurves: usize,
}

/// Resolves the FIN-carried coedge-local 3D curves of one transmit stream.
pub(crate) fn stream_coedge_curves(
    parsed: &ParsedStreams<'_>,
    index: usize,
    ordinal: usize,
    extras: &PrimaryExtras,
    profiles: XtProfiles<'_>,
    layout: &dyn FixedLayout,
) -> Result<StreamCoedgeCurves, CodecError> {
    let stream = parsed.stream(index);
    let graph = &stream.graph;
    let scope = profiles.identity.scope(XtScopeRole::Stream(ordinal))?;
    let mut curves = BTreeMap::<u32, (CurveId, CurveGeometry)>::new();
    for (ci, (geometry, node)) in ordered_curve_candidates(graph).into_iter().enumerate() {
        let id: CurveId = scope.id_from_display_kind(
            profiles.identity.kind(XtIdentityKind::Curve),
            profiles.identity.carrier_key(ci, Some(node.xmt())),
        )?;
        curves.insert(node.xmt(), (id, geometry));
    }
    let nurbs = parsed.parse_nurbs(index, layout);
    for (ci, curve) in nurbs.curves.iter().enumerate() {
        let Some(node) = graph.at_pos(curve.pos) else {
            continue;
        };
        let id: CurveId = scope.id_from_display_kind(
            profiles.identity.kind(XtIdentityKind::NurbsCurve),
            profiles.identity.carrier_key(ci, Some(node.xmt())),
        )?;
        curves.insert(node.xmt(), (id, curve.geometry.clone()));
    }
    let mut trimmed = BTreeMap::new();
    for curve in graph.trimmed_curves() {
        trimmed.insert(curve.xmt, curve.state);
    }
    let kinds: BTreeMap<u32, NodeKind> = graph
        .nodes()
        .map(|node| (node.xmt(), node.kind()))
        .collect();
    let mut facts = Vec::new();
    let mut unresolved = 0_usize;
    let mut unserialized_pcurves = 0_usize;
    for (fin_xmt, curve_xmt) in &extras.coedge_curves {
        let kind = kinds.get(curve_xmt).copied();
        if kind == Some(NodeKind::SpCurve) {
            if extras.unserialized_pcurves.contains(curve_xmt) {
                unserialized_pcurves += 1;
            }
            continue;
        }
        let (basis, parameters, trimmed_basis_is_curve) = match trimmed.get(curve_xmt) {
            Some(state) => {
                let mut parameters = state.parameters();
                if parameters[0] > parameters[1] {
                    parameters.swap(0, 1);
                }
                let basis = state.basis();
                let basis_kind = kinds.get(&basis).copied();
                let is_curve = !matches!(basis_kind, Some(NodeKind::SpCurve));
                (basis, parameters, is_curve)
            }
            None => {
                // A direct 3D curve reference keeps no local interval; the
                // shared projection already states it as the edge carrier.
                continue;
            }
        };
        if !trimmed_basis_is_curve {
            // A trimmed surface curve states a pcurve, which the shared
            // projection reads.
            continue;
        }
        let Some((id, geometry)) = curves.get(&basis) else {
            unresolved += 1;
            continue;
        };
        if parameters[0] == parameters[1] {
            unresolved += 1;
            continue;
        }
        facts.push(CoedgeCurveFact {
            fin_xmt: *fin_xmt,
            curve: id.clone(),
            geometry: geometry.clone(),
            parameters,
        });
    }
    Ok(StreamCoedgeCurves {
        ordinal,
        facts,
        unresolved,
        unserialized_pcurves,
    })
}

/// Attaches resolved coedge-local 3D curves to their neutral coedges.
///
/// The loss facts keep stream order, and within one stream the two counts
/// precede the per-FIN facts.
///
/// # Errors
///
/// Returns [`CodecError`] when a coedge identity cannot be minted.
pub(crate) fn attach_coedge_curves(
    ir: &mut CadIr,
    profiles: XtProfiles<'_>,
    streams: Vec<StreamCoedgeCurves>,
) -> Result<Vec<XtLoss>, CodecError> {
    let mut issues = Vec::new();
    let (mut curve_ids, coedge_positions) = if streams.iter().any(|stream| !stream.facts.is_empty())
    {
        let curve_ids: HashSet<String> = ir
            .geometry
            .curves
            .iter()
            .map(|curve| curve.id.as_str().to_owned())
            .collect();
        let mut coedge_positions: HashMap<String, usize> = HashMap::new();
        for (position, coedge) in ir.geometry.coedges.iter().enumerate() {
            coedge_positions
                .entry(coedge.id.as_str().to_owned())
                .or_insert(position);
        }
        (curve_ids, coedge_positions)
    } else {
        (HashSet::new(), HashMap::new())
    };
    for stream in streams {
        let scope = profiles
            .identity
            .scope(XtScopeRole::Stream(stream.ordinal))?;
        if stream.unresolved != 0 {
            issues.push(XtLoss::CoedgeCurveUnresolved {
                stream: stream.ordinal,
                count: stream.unresolved,
            });
        }
        if stream.unserialized_pcurves != 0 {
            issues.push(XtLoss::SurfaceCurveUnserialized {
                stream: stream.ordinal,
                count: stream.unserialized_pcurves,
            });
        }
        for fact in stream.facts {
            if curve_ids.insert(fact.curve.as_str().to_owned()) {
                ir.geometry.curves.push(Curve {
                    id: fact.curve.clone(),
                    geometry: fact.geometry,
                    parameter_range: None,
                    source_object: None,
                });
            }
            let coedge_id: CoedgeId = scope.id_from_display_kind(
                profiles.identity.kind(XtIdentityKind::Coedge),
                fact.fin_xmt,
            )?;
            let Some(coedge) = coedge_positions
                .get(coedge_id.as_str())
                .and_then(|&position| ir.geometry.coedges.get_mut(position))
            else {
                issues.push(XtLoss::CoedgeCurveOwnerAbsent {
                    stream: stream.ordinal,
                    fin_xmt: fact.fin_xmt,
                });
                continue;
            };
            if coedge.use_curve.is_none() {
                let Ok(parameters) = ParameterInterval::new(fact.parameters) else {
                    issues.push(XtLoss::CoedgeCurveIntervalDegenerate {
                        stream: stream.ordinal,
                        fin_xmt: fact.fin_xmt,
                    });
                    continue;
                };
                coedge.use_curve = Some(CoedgeUseCurve {
                    curve: fact.curve,
                    parameter_range: parameters,
                });
            }
        }
    }
    Ok(issues)
}

#[cfg(test)]
mod tests;
