// SPDX-License-Identifier: Apache-2.0
//! Omission of the topology that rests on an opaque carrier.
//!
//! An opaque carrier holds no typed geometry, so no XT record states it. A
//! cacheless procedural carrier whose construction names an opaque carrier
//! has no record either. A face on such a surface is omitted with its loops
//! and fins, and so are the edges and vertices that only that face uses. The
//! body keeps its other faces; a solid body that loses a face is stated as a
//! sheet body, the kind that an open face set gives a reader. An edge on such
//! a curve states no curve, as an edge on a degenerate curve does, and keeps
//! its vertices and fins.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, ProceduralCurveId,
    ProceduralSurfaceId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::topology::{BodyKind, EdgeCarrier, LoopBoundary, Shell};

use super::super::describe;
use super::{CarrierFamily, OmissionReason, OmittedCarrier, ReducedProcedural};

/// One face that the writers omit because its surface rests on an opaque
/// carrier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmittedFace {
    /// The face identity.
    pub(crate) face: String,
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
/// carriers, and each cacheless procedural carrier whose construction names
/// such a carrier.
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
        loop {
            let known = (surfaces.len(), curves.len());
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
                if names_carrier(
                    definition,
                    |surface| surfaces.contains(surface),
                    |curve| curves.contains(curve),
                ) {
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
                if curve_supports(definition)
                    .into_iter()
                    .any(|surface| surfaces.contains(surface))
                {
                    curves.insert(&curve.id);
                    curve_constructions.insert(construction);
                }
            }
            if (surfaces.len(), curves.len()) == known {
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

/// Whether `definition` names a surface or a curve that `surface` or `curve`
/// selects: a blend support or spine, an offset support, or a sweep or
/// revolution directrix.
fn names_carrier(
    definition: &ProceduralSurfaceDefinition,
    surface: impl Fn(&SurfaceId) -> bool,
    curve: impl Fn(&CurveId) -> bool,
) -> bool {
    match definition {
        ProceduralSurfaceDefinition::Blend(blend) => {
            blend
                .supports()
                .iter()
                .flatten()
                .any(|side| surface(&side.surface))
                || blend.spine().as_ref().is_some_and(&curve)
        }
        ProceduralSurfaceDefinition::Offset(offset) => surface(offset.support()),
        ProceduralSurfaceDefinition::LinearSweep(sweep) => curve(sweep.directrix()),
        ProceduralSurfaceDefinition::AxisRevolution(revolution) => curve(revolution.directrix()),
        _ => false,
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
                && names_carrier(
                    procedural.definition(),
                    |surface| surfaces.contains(surface),
                    |curve| curves.contains(curve),
                )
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
fn curve_supports(definition: &ProceduralCurveDefinition) -> Vec<&SurfaceId> {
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
    /// The cacheless procedural carriers that rest on an opaque carrier.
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
    let omitted_faces: BTreeSet<FaceId> = owned
        .geometry
        .faces
        .iter()
        .filter(|face| surfaces.contains(&face.surface))
        .map(|face| face.id.clone())
        .collect();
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
    let omitted = omit_faces(&mut owned, &omitted_faces);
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

/// Split each shell of `shells` in `ir` whose faces do not connect through
/// shared edges or vertices into one shell for each connected face set. An XT
/// SHELL is a connected set of faces. The first set keeps the shell with its
/// wire edges and free vertices; each other set takes a new shell in the same
/// region.
fn split_disconnected_shells(ir: &mut CadIr, shells: &BTreeSet<ShellId>) {
    let model = &mut ir.geometry;
    let loop_faces: BTreeMap<&LoopId, &FaceId> = model
        .loops
        .iter()
        .map(|loop_| (&loop_.id, &loop_.face))
        .collect();
    let edge_ends: BTreeMap<&EdgeId, [&VertexId; 2]> = model
        .edges
        .iter()
        .filter_map(|edge| {
            Some((
                &edge.id,
                edge.ends.as_ref().map(|ends| [&ends.start, &ends.end])?,
            ))
        })
        .collect();
    let mut touches: BTreeMap<&FaceId, Vec<String>> = BTreeMap::new();
    for coedge in &model.coedges {
        let Some(face) = loop_faces.get(&coedge.owner_loop) else {
            continue;
        };
        let entry = touches.entry(face).or_default();
        entry.push(format!("e{}", coedge.edge));
        for vertex in edge_ends.get(&coedge.edge).into_iter().flatten() {
            entry.push(format!("v{vertex}"));
        }
    }
    for loop_ in &model.loops {
        let entry = touches.entry(&loop_.face).or_default();
        entry.extend(loop_.vertices().map(|vertex| format!("v{vertex}")));
    }
    let mut splits: Vec<(ShellId, RegionId, Vec<Vec<FaceId>>)> = Vec::new();
    for shell in model
        .shells
        .iter()
        .filter(|shell| shells.contains(&shell.id))
    {
        let shell_faces: Vec<FaceId> = model
            .faces
            .iter()
            .filter(|face| face.shell == shell.id)
            .map(|face| face.id.clone())
            .collect();
        let components = connected_faces(&shell_faces, &touches);
        if components.len() > 1 {
            splits.push((shell.id.clone(), shell.region.clone(), components));
        }
    }
    let mut moved: BTreeMap<FaceId, ShellId> = BTreeMap::new();
    for (shell_id, region_id, components) in splits {
        let mut added = Vec::new();
        for (ordinal, faces) in components.iter().enumerate().skip(1) {
            let Ok(id) = ShellId::mint(format!("{shell_id}@component{ordinal}")) else {
                continue;
            };
            if faces.is_empty() {
                continue;
            }
            let shell = Shell::new(id.clone(), region_id.clone());
            for face in faces {
                moved.insert(face.clone(), id.clone());
            }
            added.push(shell);
        }
        if let Some(region) = model
            .regions
            .iter_mut()
            .find(|region| region.id == region_id)
        {
            let mut after = shell_id.clone();
            for shell in &added {
                region.insert_shell_after(&after, shell.id.clone());
                after = shell.id.clone();
            }
        }
        model.shells.extend(added);
    }
    for face in &mut model.faces {
        if let Some(shell) = moved.get(&face.id) {
            face.shell = shell.clone();
        }
    }
}

/// The union-find root of `at` in `parent`, with path halving.
fn union_root(parent: &mut [usize], mut at: usize) -> usize {
    while parent[at] != at {
        parent[at] = parent[parent[at]];
        at = parent[at];
    }
    at
}

/// The sets of `faces` that connect through the shared edge and vertex keys
/// in `touches`, in the order of their first face.
fn connected_faces(faces: &[FaceId], touches: &BTreeMap<&FaceId, Vec<String>>) -> Vec<Vec<FaceId>> {
    let mut parent: Vec<usize> = (0..faces.len()).collect();
    let mut owner: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, face) in faces.iter().enumerate() {
        for key in touches.get(face).into_iter().flatten() {
            match owner.get(key.as_str()) {
                Some(&other) => {
                    let (left, right) = (
                        union_root(&mut parent, index),
                        union_root(&mut parent, other),
                    );
                    parent[left.max(right)] = left.min(right);
                }
                None => {
                    owner.insert(key.as_str(), index);
                }
            }
        }
    }
    let mut components: BTreeMap<usize, Vec<FaceId>> = BTreeMap::new();
    for (index, face) in faces.iter().enumerate() {
        let at = union_root(&mut parent, index);
        components.entry(at).or_default().push(face.clone());
    }
    components.into_values().collect()
}

/// Remove `faces` from `ir` with their loops and coedges, the edges,
/// vertices, and parameter-space curves of those that no remaining topology
/// uses, and the shells, regions, and bodies left empty. Return the solid
/// bodies stated as sheet bodies, the omitted bodies, and the counts of the
/// omitted edges, vertices, and parameter-space curve uses.
fn omit_faces(ir: &mut CadIr, faces: &BTreeSet<FaceId>) -> OpaqueOmission {
    if faces.is_empty() {
        return OpaqueOmission::default();
    }
    let model = &mut ir.geometry;
    let loops: BTreeSet<LoopId> = model
        .loops
        .iter()
        .filter(|loop_| faces.contains(&loop_.face))
        .map(|loop_| loop_.id.clone())
        .collect();
    let coedges: BTreeSet<CoedgeId> = model
        .coedges
        .iter()
        .filter(|coedge| loops.contains(&coedge.owner_loop))
        .map(|coedge| coedge.id.clone())
        .collect();
    let mut candidate_edges: BTreeSet<EdgeId> = BTreeSet::new();
    let mut candidate_vertices: BTreeSet<VertexId> = BTreeSet::new();
    let mut candidate_pcurves: BTreeSet<PcurveId> = BTreeSet::new();
    for coedge in model
        .coedges
        .iter()
        .filter(|coedge| coedges.contains(&coedge.id))
    {
        candidate_edges.insert(coedge.edge.clone());
        candidate_pcurves.extend(coedge.pcurves.iter().map(|use_| use_.pcurve.clone()));
    }
    for loop_ in model.loops.iter().filter(|loop_| loops.contains(&loop_.id)) {
        candidate_vertices.extend(loop_.vertices().cloned());
        if let LoopBoundary::Vertex { pcurves, .. } = &loop_.boundary {
            candidate_pcurves.extend(pcurves.iter().map(|use_| use_.pcurve.clone()));
        }
    }
    let omitted_pcurve_uses = model
        .coedges
        .iter()
        .filter(|coedge| coedges.contains(&coedge.id))
        .flat_map(|coedge| &coedge.pcurves)
        .count();
    let shells: BTreeSet<ShellId> = model
        .faces
        .iter()
        .filter(|face| faces.contains(&face.id))
        .map(|face| face.shell.clone())
        .collect();
    let bodies_of_shells: BTreeSet<BodyId> = model
        .regions
        .iter()
        .filter(|region| region.stated_shells().any(|shell| shells.contains(shell)))
        .map(|region| region.body.clone())
        .collect();
    model.faces.retain(|face| !faces.contains(&face.id));
    model.loops.retain(|loop_| !loops.contains(&loop_.id));
    let mut rings: BTreeMap<EdgeId, Vec<CoedgeId>> = BTreeMap::new();
    for coedge in &model.coedges {
        if !coedges.contains(&coedge.id) {
            rings
                .entry(coedge.edge.clone())
                .or_default()
                .push(coedge.id.clone());
        }
    }
    model.coedges.retain(|coedge| !coedges.contains(&coedge.id));
    for coedge in &mut model.coedges {
        if !coedges.contains(&coedge.radial_next) {
            continue;
        }
        if let Some(ring) = rings.get(&coedge.edge) {
            let at = ring.iter().position(|id| id == &coedge.id).unwrap_or(0);
            if let Some(next) = ring.get((at + 1) % ring.len()) {
                coedge.radial_next = next.clone();
            }
        }
    }
    let faced_shells: BTreeSet<&ShellId> = model.faces.iter().map(|face| &face.shell).collect();
    let emptied_shells: BTreeSet<ShellId> = model
        .shells
        .iter()
        .filter(|shell| {
            shells.contains(&shell.id)
                && !faced_shells.contains(&shell.id)
                && shell.members.is_empty()
        })
        .map(|shell| shell.id.clone())
        .collect();
    model
        .shells
        .retain(|shell| !emptied_shells.contains(&shell.id));
    split_disconnected_shells(ir, &shells);
    let model = &mut ir.geometry;
    let mut emptied_regions: BTreeSet<RegionId> = BTreeSet::new();
    for region in &mut model.regions {
        let before = region.stated_shells().count();
        region.retain_stated_shells(|shell| !emptied_shells.contains(shell));
        if before != 0 && region.stated_shells().next().is_none() {
            emptied_regions.insert(region.id.clone());
        }
    }
    model
        .regions
        .retain(|region| !emptied_regions.contains(&region.id));
    let mut emptied_bodies: BTreeSet<BodyId> = BTreeSet::new();
    let mut sheet_bodies = Vec::new();
    let region_bodies: BTreeSet<&BodyId> =
        model.regions.iter().map(|region| &region.body).collect();
    for body in &mut model.bodies {
        if !bodies_of_shells.contains(&body.id) {
            continue;
        }
        if !region_bodies.contains(&body.id) {
            emptied_bodies.insert(body.id.clone());
        } else if body.kind == BodyKind::Solid {
            body.kind = BodyKind::Sheet;
            sheet_bodies.push(body.id.to_string());
        }
    }
    model
        .bodies
        .retain(|body| !emptied_bodies.contains(&body.id));
    for definition in &mut ir.model.product_definitions {
        definition
            .bodies
            .retain(|body| !emptied_bodies.contains(body));
    }
    let used_edges: BTreeSet<&EdgeId> = model
        .coedges
        .iter()
        .map(|coedge| &coedge.edge)
        .chain(model.shells.iter().flat_map(Shell::wire_edges))
        .collect();
    let dropped_edges: BTreeSet<EdgeId> = candidate_edges
        .into_iter()
        .filter(|edge| !used_edges.contains(edge))
        .collect();
    for edge in model
        .edges
        .iter()
        .filter(|edge| dropped_edges.contains(&edge.id))
    {
        candidate_vertices.extend(edge.vertices().cloned());
    }
    model.edges.retain(|edge| !dropped_edges.contains(&edge.id));
    let used_vertices: BTreeSet<&VertexId> = model
        .edges
        .iter()
        .flat_map(cadmpeg_ir::topology::Edge::vertices)
        .chain(
            model
                .loops
                .iter()
                .flat_map(cadmpeg_ir::topology::Loop::vertices),
        )
        .chain(model.shells.iter().flat_map(Shell::free_vertices))
        .collect();
    let dropped_vertices: BTreeSet<VertexId> = candidate_vertices
        .into_iter()
        .filter(|vertex| !used_vertices.contains(vertex))
        .collect();
    model
        .vertices
        .retain(|vertex| !dropped_vertices.contains(&vertex.id));
    let used_pcurves: BTreeSet<&PcurveId> = model
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|use_| &use_.pcurve))
        .chain(model.loops.iter().flat_map(|loop_| match &loop_.boundary {
            LoopBoundary::Vertex { pcurves, .. } => {
                pcurves.iter().map(|use_| &use_.pcurve).collect()
            }
            LoopBoundary::Ring(_) => Vec::new(),
        }))
        .collect();
    let dropped_pcurves: BTreeSet<PcurveId> = candidate_pcurves
        .into_iter()
        .filter(|pcurve| !used_pcurves.contains(pcurve))
        .collect();
    model
        .pcurves
        .retain(|pcurve| !dropped_pcurves.contains(&pcurve.id));
    OpaqueOmission {
        sheet_bodies,
        bodies: emptied_bodies.iter().map(ToString::to_string).collect(),
        omitted_edges: dropped_edges.len(),
        omitted_vertices: dropped_vertices.len(),
        omitted_pcurve_uses,
        ..OpaqueOmission::default()
    }
}
