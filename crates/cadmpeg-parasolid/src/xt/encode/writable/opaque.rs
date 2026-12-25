// SPDX-License-Identifier: Apache-2.0
//! Omission of the topology that rests on an opaque carrier.
//!
//! An opaque carrier holds no typed geometry, so no XT record states it. A
//! cacheless procedural carrier is opaque too, where no record states its
//! construction or a carrier that the construction names. A face on
//! such a surface is omitted with its loops and fins, and so are the edges and
//! vertices that only that face uses. The body keeps its other faces; a solid
//! body that loses a face is stated as a sheet body, the kind that an open
//! face set gives a reader. An edge on such a curve states no curve, as an
//! edge on a degenerate curve does, and keeps its vertices and fins.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::codec::write::leave_out;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    procedural_curves::ProceduralCurveDefinition, CurveGeometry, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CurveId, EdgeId, Identity, IdentityKeyTail, PcurveId, ProceduralCurveId,
    ProceduralSurfaceId, SurfaceId, VertexId,
};
use cadmpeg_ir::topology::shell_components::{Join, ShellArenas};
use cadmpeg_ir::topology::{BodyKind, Coedge, Edge, EdgeCarrier, Loop, Shell};

use super::super::construction::{
    curve_has_record, surface_has_record, CarrierId, SurfaceCurveRecord, SurfaceRecord,
};
use super::super::describe;
use super::{CarrierFamily, OmissionReason, OmittedCarrier, ReducedProcedural};

/// One face that the writers omit because its surface rests on an opaque
/// carrier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmittedFace {
    /// The face identity.
    pub face: String,
    /// The kind of the face surface.
    pub kind: String,
}

/// The topology that the writers omit or restate over opaque carriers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpaqueOmission {
    /// The faces whose surface rests on an opaque carrier.
    pub faces: Vec<OmittedFace>,
    /// The edges whose curve rests on an opaque carrier; each states no
    /// curve.
    pub edge_curves: Vec<String>,
    /// The solid bodies that lose a face and are stated as sheet bodies.
    pub sheet_bodies: Vec<String>,
    /// The bodies that lose every face and are omitted.
    pub bodies: Vec<String>,
    /// The edges that only the omitted faces use, which are omitted.
    pub omitted_edges: usize,
    /// The vertices that only the omitted faces use, which are omitted.
    pub omitted_vertices: usize,
    /// The parameter-space curve uses of the coedges of the omitted faces.
    pub omitted_pcurve_uses: usize,
}

/// The surfaces and curves that rest on an opaque carrier: the opaque
/// carriers, and each cacheless procedural carrier where no record states the
/// construction or a carrier that it names.
struct OpaqueCarriers<'a> {
    surfaces: BTreeSet<&'a SurfaceId>,
    curves: BTreeSet<&'a CurveId>,
    surface_constructions: BTreeSet<&'a ProceduralSurfaceId>,
    curve_constructions: BTreeSet<&'a ProceduralCurveId>,
}

impl<'a> OpaqueCarriers<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let model = &ir.geometry;
        let mut surfaces: BTreeSet<&SurfaceId> = model
            .surfaces
            .iter()
            .filter(|surface| {
                matches!(
                    surface.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                )
            })
            .map(|surface| &surface.id)
            .collect();
        let mut curves: BTreeSet<&CurveId> = model
            .curves
            .iter()
            .filter(|curve| {
                matches!(
                    curve.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
                )
            })
            .map(|curve| &curve.id)
            .collect();
        let surface_definitions: BTreeMap<_, _> = model
            .procedural_surfaces
            .iter()
            .map(|procedural| (&procedural.id, procedural.definition()))
            .collect();
        let curve_definitions: BTreeMap<_, _> = model
            .procedural_curves
            .iter()
            .map(|procedural| (&procedural.id, procedural.definition()))
            .collect();
        let mut surface_constructions = BTreeSet::new();
        let mut curve_constructions = BTreeSet::new();
        // Every carrier with no record, also one that is not opaque.
        let mut unstated: BTreeSet<CarrierId<'_>> = model
            .surfaces
            .iter()
            .filter(|surface| {
                matches!(&surface.geometry, SurfaceGeometry::Solved(solved)
                    if !surface_has_record(solved))
            })
            .map(|surface| CarrierId::Surface(&surface.id))
            .chain(
                model
                    .curves
                    .iter()
                    .filter(|curve| {
                        matches!(&curve.geometry, CurveGeometry::Solved(solved)
                            if !curve_has_record(solved))
                    })
                    .map(|curve| CarrierId::Curve(&curve.id)),
            )
            .collect();
        loop {
            let known = unstated.len();
            for surface in &model.surfaces {
                let SurfaceGeometry::Procedural {
                    construction,
                    cache: None,
                } = &surface.geometry
                else {
                    continue;
                };
                let Some(definition) = surface_definitions.get(construction) else {
                    continue;
                };
                if SurfaceRecord::of(definition).map_or(true, |record| {
                    record.names().any(|named| unstated.contains(&named))
                }) {
                    unstated.insert(CarrierId::Surface(&surface.id));
                    surfaces.insert(&surface.id);
                    surface_constructions.insert(construction);
                }
            }
            for curve in &model.curves {
                let CurveGeometry::Procedural {
                    construction,
                    cache: None,
                } = &curve.geometry
                else {
                    continue;
                };
                let Some(definition) = curve_definitions.get(construction) else {
                    continue;
                };
                if SurfaceCurveRecord::of(definition)
                    .is_none_or(|record| unstated.contains(&CarrierId::Surface(record.surface)))
                {
                    unstated.insert(CarrierId::Curve(&curve.id));
                    curves.insert(&curve.id);
                    curve_constructions.insert(construction);
                }
            }
            if unstated.len() == known {
                break;
            }
        }
        Self {
            surfaces,
            curves,
            surface_constructions,
            curve_constructions,
        }
    }
}

/// `ir` with each curve whose construction names a surface of `surfaces`
/// stated as its solved cache, and without the constructions that name a
/// carrier of `surfaces` or `curves` and that no carrier references. Return
/// the curves stated as their caches.
fn detached_constructions(
    ir: &mut CadIr,
    surfaces: &BTreeSet<SurfaceId>,
    curves: &BTreeSet<CurveId>,
) -> Vec<ReducedProcedural> {
    let naming: BTreeSet<ProceduralCurveId> = ir
        .geometry
        .procedural_curves
        .iter()
        .filter(|procedural| {
            curve_supports(procedural.definition())
                .into_iter()
                .any(|surface| surfaces.contains(surface))
        })
        .map(|procedural| procedural.id.clone())
        .collect();
    let kinds: BTreeMap<CurveId, String> = ir
        .geometry
        .curves
        .iter()
        .filter_map(|curve| match &curve.geometry {
            CurveGeometry::Procedural {
                construction,
                cache: Some(_),
            } if naming.contains(construction) => Some((
                curve.id.clone(),
                describe::procedural_curve_kind(ir, construction),
            )),
            _ => None,
        })
        .collect();
    let mut reduced = Vec::new();
    for curve in &mut ir.geometry.curves {
        let Some(kind) = kinds.get(&curve.id) else {
            continue;
        };
        if let CurveGeometry::Procedural {
            cache: Some(cache), ..
        } = &curve.geometry
        {
            curve.geometry = CurveGeometry::Solved(cache.clone());
            reduced.push(ReducedProcedural {
                carrier: CarrierFamily::Curve,
                id: curve.id.to_string(),
                construction: kind.clone(),
            });
        }
    }
    let used_curves: BTreeSet<&ProceduralCurveId> = ir
        .geometry
        .curves
        .iter()
        .filter_map(|curve| curve.geometry.procedural_construction())
        .collect();
    let unused_curves: BTreeSet<&ProceduralCurveId> = naming
        .iter()
        .filter(|construction| !used_curves.contains(construction))
        .collect();
    let unused_curves: BTreeSet<ProceduralCurveId> = unused_curves.into_iter().cloned().collect();
    ir.geometry
        .procedural_curves
        .retain(|procedural| !unused_curves.contains(&procedural.id));
    let used_surfaces: BTreeSet<&ProceduralSurfaceId> = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| surface.geometry.procedural_construction())
        .collect();
    let unused_surfaces: BTreeSet<ProceduralSurfaceId> = ir
        .geometry
        .procedural_surfaces
        .iter()
        .filter(|procedural| {
            !used_surfaces.contains(&procedural.id)
                && SurfaceRecord::of(procedural.definition()).is_ok_and(|record| {
                    record.names().any(|named| match named {
                        CarrierId::Surface(id) => surfaces.contains(id),
                        CarrierId::Curve(id) => curves.contains(id),
                    })
                })
        })
        .map(|procedural| procedural.id.clone())
        .collect();
    ir.geometry
        .procedural_surfaces
        .retain(|procedural| !unused_surfaces.contains(&procedural.id));
    reduced
}

/// The support surfaces that a surface-curve or intersection construction
/// names.
pub(super) fn curve_supports(definition: &ProceduralCurveDefinition) -> Vec<&SurfaceId> {
    let context = match definition {
        ProceduralCurveDefinition::SurfaceCurve { family, .. } => family.context(),
        ProceduralCurveDefinition::Intersection { context, .. } => context,
        _ => return Vec::new(),
    };
    context
        .sides()
        .iter()
        .filter_map(|side| side.surface.as_ref())
        .collect()
}

/// A model with the topology over opaque carriers omitted or restated.
pub(super) struct OpaqueRewrite<'a> {
    /// The rewritten model.
    pub(super) ir: Cow<'a, CadIr>,
    /// The omitted and restated topology.
    pub(super) omission: OpaqueOmission,
    /// The cacheless procedural carriers that no record states.
    pub(super) derived: Vec<OmittedCarrier>,
    /// The procedural curves on an opaque support stated as their caches.
    pub(super) reduced: Vec<ReducedProcedural>,
}

/// `ir` without the faces whose surface rests on an opaque carrier, with no
/// curve on the edges whose curve rests on one, and without the cacheless
/// procedural carriers that rest on one; the omitted and restated topology,
/// and those procedural carriers. The opaque carriers stay for the
/// unreferenced-carrier pass.
pub(super) fn without_opaque_carriers(ir: Cow<'_, CadIr>) -> OpaqueRewrite<'_> {
    let (faces, edges, surfaces, curves, surface_constructions, curve_constructions, derived) = {
        let opaque = OpaqueCarriers::new(&ir);
        if opaque.surfaces.is_empty() && opaque.curves.is_empty() {
            return OpaqueRewrite {
                ir,
                omission: OpaqueOmission::default(),
                derived: Vec::new(),
                reduced: Vec::new(),
            };
        }
        let derived_surfaces = ir.geometry.surfaces.iter().filter(|surface| {
            surface
                .geometry
                .procedural_construction()
                .is_some_and(|construction| opaque.surface_constructions.contains(construction))
        });
        let derived_curves = ir.geometry.curves.iter().filter(|curve| {
            curve
                .geometry
                .procedural_construction()
                .is_some_and(|construction| opaque.curve_constructions.contains(construction))
        });
        let derived: Vec<OmittedCarrier> = derived_surfaces
            .map(|surface| OmittedCarrier {
                carrier: CarrierFamily::Surface,
                id: surface.id.to_string(),
                kind: describe::surface_kind(&ir, &surface.geometry),
                reason: OmissionReason::NoRecordFamily,
            })
            .chain(derived_curves.map(|curve| OmittedCarrier {
                carrier: CarrierFamily::Curve,
                id: curve.id.to_string(),
                kind: describe::curve_kind(&ir, &curve.geometry),
                reason: OmissionReason::NoRecordFamily,
            }))
            .collect();
        let faces: Vec<OmittedFace> = ir
            .geometry
            .faces
            .iter()
            .filter(|face| opaque.surfaces.contains(&face.surface))
            .map(|face| OmittedFace {
                face: face.id.to_string(),
                kind: ir
                    .geometry
                    .surfaces
                    .iter()
                    .find(|surface| surface.id == face.surface)
                    .map_or_else(
                        || "unresolved".to_owned(),
                        |surface| describe::surface_kind(&ir, &surface.geometry),
                    ),
            })
            .collect();
        let edges: Vec<EdgeId> = ir
            .geometry
            .edges
            .iter()
            .filter(|edge| {
                edge.curve()
                    .is_some_and(|curve| opaque.curves.contains(curve))
            })
            .map(|edge| edge.id.clone())
            .collect();
        (
            faces,
            edges,
            opaque
                .surfaces
                .into_iter()
                .cloned()
                .collect::<BTreeSet<_>>(),
            opaque.curves.into_iter().cloned().collect::<BTreeSet<_>>(),
            opaque
                .surface_constructions
                .into_iter()
                .cloned()
                .collect::<BTreeSet<_>>(),
            opaque
                .curve_constructions
                .into_iter()
                .cloned()
                .collect::<BTreeSet<_>>(),
            derived,
        )
    };
    let mut owned = ir.into_owned();
    let edge_set: BTreeSet<&EdgeId> = edges.iter().collect();
    for edge in &mut owned.geometry.edges {
        if edge_set.contains(&edge.id) {
            edge.carrier = EdgeCarrier::Free;
        }
    }
    for coedge in &mut owned.geometry.coedges {
        if coedge
            .use_curve
            .as_ref()
            .is_some_and(|use_curve| curves.contains(&use_curve.curve))
        {
            coedge.use_curve = None;
        }
    }
    let omitted = omit_faces(&mut owned, &surfaces);
    let model = &mut owned.geometry;
    model.surfaces.retain(|surface| {
        !surface
            .geometry
            .procedural_construction()
            .is_some_and(|construction| surface_constructions.contains(construction))
    });
    model
        .procedural_surfaces
        .retain(|procedural| !surface_constructions.contains(&procedural.id));
    model.curves.retain(|curve| {
        !curve
            .geometry
            .procedural_construction()
            .is_some_and(|construction| curve_constructions.contains(construction))
    });
    model
        .procedural_curves
        .retain(|procedural| !curve_constructions.contains(&procedural.id));
    let reduced = detached_constructions(&mut owned, &surfaces, &curves);
    let edge_curves = owned
        .geometry
        .edges
        .iter()
        .filter(|edge| edge_set.contains(&edge.id))
        .map(|edge| edge.id.to_string())
        .collect();
    let omission = OpaqueOmission {
        faces,
        edge_curves,
        ..omitted
    };
    OpaqueRewrite {
        ir: Cow::Owned(owned),
        omission,
        derived,
        reduced,
    }
}

/// Take the faces on `surfaces` out of `ir` with their loops and coedges, the
/// edges, vertices, and parameter-space curves of those that no remaining
/// topology uses, and the shells, regions, and bodies left empty. Each opened
/// shell is split into its connected faces, since an XT SHELL is a connected
/// set of faces. Return the solid bodies stated as sheet bodies, the omitted
/// bodies, and the counts of the omitted edges, vertices, and parameter-space
/// curve uses.
fn omit_faces(ir: &mut CadIr, surfaces: &BTreeSet<SurfaceId>) -> OpaqueOmission {
    let model = &mut ir.geometry;
    let left_out = leave_out(model, |face| surfaces.contains(&face.surface), |_| false);
    if left_out.faces.is_empty() {
        return OpaqueOmission::default();
    }
    ShellArenas {
        faces: &mut model.faces,
        loops: &model.loops,
        coedges: &model.coedges,
        edges: &model.edges,
        shells: &mut model.shells,
        regions: &mut model.regions,
    }
    .split_shells(
        Join::EdgeOrVertex,
        |shell| left_out.opened_shells.contains(&shell.id),
        |shell, ordinal, _| {
            let tail = IdentityKeyTail::empty()
                .dash(cadmpeg_ir::identity_key!("component"))
                .dash(ordinal);
            Identity::from(shell).with_key_tail(&tail).into()
        },
    );
    let mut sheet_bodies = Vec::new();
    for body in &mut model.bodies {
        if body.kind == BodyKind::Solid && left_out.opened_bodies.contains(&body.id) {
            body.kind = BodyKind::Sheet;
            sheet_bodies.push(body.id.to_string());
        }
    }
    let bodies: BTreeSet<&BodyId> = left_out.bodies.iter().map(|body| &body.id).collect();
    for definition in &mut ir.model.product_definitions {
        definition.bodies.retain(|body| !bodies.contains(body));
    }

    let used_edges: BTreeSet<&EdgeId> = model
        .coedges
        .iter()
        .map(|coedge| &coedge.edge)
        .chain(model.shells.iter().flat_map(Shell::wire_edges))
        .collect();
    let omitted_edges: BTreeSet<&EdgeId> = left_out
        .coedges
        .iter()
        .map(|coedge| &coedge.edge)
        .filter(|edge| !used_edges.contains(edge))
        .collect();
    let edges: Vec<Edge> = model
        .edges
        .extract_if(.., |edge| omitted_edges.contains(&edge.id))
        .collect();
    let used_vertices: BTreeSet<&VertexId> = model
        .edges
        .iter()
        .flat_map(Edge::vertices)
        .chain(model.loops.iter().flat_map(Loop::vertices))
        .chain(model.shells.iter().flat_map(Shell::free_vertices))
        .collect();
    let omitted_vertices: BTreeSet<&VertexId> = left_out
        .loops
        .iter()
        .flat_map(Loop::vertices)
        .chain(edges.iter().flat_map(Edge::vertices))
        .filter(|vertex| !used_vertices.contains(vertex))
        .collect();
    let vertices = model.vertices.len();
    model
        .vertices
        .retain(|vertex| !omitted_vertices.contains(&vertex.id));
    let used_pcurves: BTreeSet<&PcurveId> = pcurves(&model.coedges, &model.loops).collect();
    let omitted_pcurves: BTreeSet<&PcurveId> = pcurves(&left_out.coedges, &left_out.loops)
        .filter(|pcurve| !used_pcurves.contains(pcurve))
        .collect();
    model
        .pcurves
        .retain(|pcurve| !omitted_pcurves.contains(&pcurve.id));
    OpaqueOmission {
        sheet_bodies,
        bodies: left_out
            .bodies
            .iter()
            .map(|body| body.id.to_string())
            .collect(),
        omitted_edges: edges.len(),
        omitted_vertices: vertices - model.vertices.len(),
        omitted_pcurve_uses: left_out
            .coedges
            .iter()
            .map(|coedge| coedge.pcurves.len())
            .sum(),
        ..OpaqueOmission::default()
    }
}

/// The parameter-space curves that `coedges` and the vertices of `loops` use.
fn pcurves<'a>(coedges: &'a [Coedge], loops: &'a [Loop]) -> impl Iterator<Item = &'a PcurveId> {
    coedges
        .iter()
        .flat_map(|coedge| &coedge.pcurves)
        .chain(loops.iter().flat_map(Loop::vertex_pcurves))
        .map(|use_| &use_.pcurve)
}
