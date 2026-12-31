// SPDX-License-Identifier: Apache-2.0
//! Neutral transfer of the transmit-stream material beyond the face graph.
//!
//! [`assembly`] states the ASSEMBLY, INSTANCE, and TRANSFORM records as
//! product definitions and placed occurrences.
//! [`extras`] reads the wire bodies, shell edge and vertex chains, FIN curve
//! references, null-carrier surface curves, and GROUP records of one framed
//! stream. `wire`, `coedge_curve`, and [`group`] resolve that material
//! against the parsed graph and state it in the neutral model. [`attribute`]
//! resolves attribute owners to neutral targets and applies the system colour
//! and name rows. `compound` splits a
//! multi-region body into one body per region. `index_space` states the
//! reference body, face, and edge order that positional arrays index. Each pass returns its drop counts or issues; the host maps
//! them to its loss vocabulary.

pub mod assembly;
pub mod attribute;
pub(crate) mod coedge_curve;
pub mod extras;
pub mod group;
pub(crate) mod wire;

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::ids::{CurveId, Identity};

use crate::xt::carrier::nurbs;
use crate::xt::identity::{XtIdScope, XtIdentityKind, XtIdentityProfile};
use crate::xt::project::ordered_curve_candidates;
use crate::xt::topology::{Graph, Node};

pub(crate) fn mint_carrier_id<T: From<Identity>>(
    scope: &XtIdScope,
    identity: &dyn XtIdentityProfile,
    kind: XtIdentityKind,
    ordinal: usize,
    xmt: Option<u32>,
) -> Result<T, CodecError> {
    scope.id_from_display_kind(identity.kind(kind), identity.carrier_key(ordinal, xmt))
}

pub(crate) fn insert_analytic_curve_carriers(
    graph: &Graph,
    scope: &XtIdScope,
    identity: &dyn XtIdentityProfile,
    curves: &mut BTreeMap<u32, (CurveId, CurveGeometry)>,
) -> Result<(), CodecError> {
    for (ci, (geometry, node)) in ordered_curve_candidates(graph).into_iter().enumerate() {
        let id = mint_carrier_id(scope, identity, XtIdentityKind::Curve, ci, Some(node.xmt()))?;
        curves.insert(node.xmt(), (id, geometry));
    }
    Ok(())
}

pub(crate) fn insert_nurbs_curve_carriers(
    graph: &Graph,
    scope: &XtIdScope,
    identity: &dyn XtIdentityProfile,
    nurbs_curves: &[nurbs::Curve],
    curves: &mut BTreeMap<u32, (CurveId, CurveGeometry)>,
) -> Result<(), CodecError> {
    for (ci, curve) in nurbs_curves.iter().enumerate() {
        let Some(node) = graph.at_pos(curve.pos) else {
            continue;
        };
        let id = mint_carrier_id(
            scope,
            identity,
            XtIdentityKind::NurbsCurve,
            ci,
            Some(node.xmt()),
        )?;
        curves.insert(node.xmt(), (id, curve.geometry.clone()));
    }
    Ok(())
}

pub(crate) fn insert_point_carriers<V>(
    graph: &Graph,
    scope: &XtIdScope,
    identity: &dyn XtIdentityProfile,
    mut on_point: impl FnMut(
        cadmpeg_ir::ids::PointId,
        crate::xt::identity::CarrierKey,
        cadmpeg_ir::scalar::FinitePoint3,
        &Node,
    ) -> Result<V, CodecError>,
) -> Result<BTreeMap<u32, V>, CodecError> {
    let mut points = BTreeMap::new();
    for (pi, (position, node)) in crate::xt::project::ordered_point_candidates(graph)
        .into_iter()
        .enumerate()
    {
        let key = identity.carrier_key(pi, Some(node.xmt()));
        let id = scope.id_from_display_kind(identity.kind(XtIdentityKind::PointCarrier), key)?;
        points.insert(node.xmt(), on_point(id, key, position, node)?);
    }
    Ok(points)
}
