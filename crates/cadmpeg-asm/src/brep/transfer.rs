// SPDX-License-Identifier: Apache-2.0
//! Exhaustive transfer from an ASM graph into neutral and native IR arenas.

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ScratchContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::SourceAttribute;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::{NativeNamespace, NativeToken};

use super::annotations::AnnotationRecord;
use super::records::{
    BodyNativeKey, EdgeContinuity, EdgeOwnership, FaceNativeKey, FaceSidedness,
    MeshSurfaceSentinel, TolerantCoedgeParameters, TolerantEdgeTail, TolerantVertexTail,
    TransformHints, VertexOwnership, WireTopology,
};
use super::stats::Stats;
use super::{
    ApproximatedProceduralCurveEdge, AsmBrep, UnboundedFace, UndecodedProceduralCurveEdge,
};

const ASM_NATIVE_ARENAS: [&str; 12] = [
    "edge_continuities",
    "edge_ownerships",
    "vertex_ownerships",
    "face_sidedness",
    "face_native_keys",
    "tolerant_vertex_tails",
    "tolerant_edge_tails",
    "tolerant_coedge_parameters",
    "mesh_surface_sentinels",
    "wire_topologies",
    "transform_hints",
    "body_native_keys",
];

/// ASM facts that remain owned by the embedding codec after IR transfer.
pub struct AsmTransferRemainder {
    /// Undecoded ASM records for source-fidelity retention.
    pub unknowns: Vec<UnknownRecord>,
    /// ASM loss statistics used to build the embedding format's report.
    pub stats: Stats,
    /// Source offsets used to build decode annotations.
    pub annotation_records: Vec<AnnotationRecord>,
    /// Faces stated partial because their record states no loop on an
    /// unbounded surface; the embedding codec charges one loss for each.
    pub unbounded_faces: Vec<UnboundedFace>,
    /// Records the model decode read and left out; the embedding codec
    /// gives each up as a part.
    pub withheld: Vec<super::given_up::WithheldRecord>,
    /// Procedural curve edges left without a curve carrier; the embedding
    /// codec names each affected edge in its undecoded-curve loss note.
    pub undecoded_procedural_curve_edges: Vec<UndecodedProceduralCurveEdge>,
    /// Cacheless procedural curve edges recovered by fitting an approximate
    /// cubic B-spline curve; the embedding codec emits an approximation loss.
    pub approximated_procedural_curve_edges: Vec<ApproximatedProceduralCurveEdge>,
    /// Structural retention reasons recorded alongside `unknowns`.
    pub retained_kinds:
        std::collections::BTreeMap<cadmpeg_ir::ids::UnknownId, super::loss::RetainedKind>,
}

/// Neutral geometry and source links available to an inspecting codec.
pub struct InspectionGeometry {
    /// The graph's neutral geometry.
    pub geometry: Topology,
    /// The graph's typed source attributes.
    pub attributes: Vec<SourceAttribute>,
    /// Native keys of the graph's bodies.
    pub body_keys: Vec<BodyNativeKey>,
}

/// Moves an inspection graph into neutral geometry without native arenas.
pub fn transfer_inspection(
    ctx: &ScratchContext<'_>,
    mut brep: AsmBrep,
) -> Result<InspectionGeometry, CodecError> {
    let mut geometry = Topology::default();
    let attributes = brep.attributes.len();
    transfer_geometry(ctx, &mut geometry, &mut brep, attributes)?;
    Ok(InspectionGeometry {
        geometry,
        attributes: brep.attributes,
        body_keys: brep.body_native_keys,
    })
}

/// Moves one complete ASM graph into the IR and serializes every ASM-native arena.
///
/// The exhaustive [`AsmBrep`] destructure makes a newly added decoder field a
/// compile error until this boundary assigns its disposition.
pub fn transfer_into_ir<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir mut CadIr,
    token: NativeToken,
    brep: AsmBrep,
) -> Result<(&'ir NativeNamespace, AsmTransferRemainder), CodecError> {
    if ir.native.own(token).is_some_and(|namespace| {
        ASM_NATIVE_ARENAS.iter().any(|name| {
            namespace
                .arenas()
                .get(*name)
                .is_some_and(|records| !records.is_empty())
        })
    }) {
        return Err(CodecError::malformed(format_args!(
            "native namespace {} already contains ASM records",
            token.format()
        )));
    }

    let (native, remainder) = transfer_typed(ctx, ir, brep)?;
    let namespace = ir.native.own_mut(token);
    namespace.set_arena(ctx, "edge_continuities", &native.edge_continuities)?;
    namespace.set_arena(ctx, "edge_ownerships", &native.edge_ownerships)?;
    namespace.set_arena(ctx, "vertex_ownerships", &native.vertex_ownerships)?;
    namespace.set_arena(ctx, "face_sidedness", &native.face_sidedness)?;
    namespace.set_arena(ctx, "face_native_keys", &native.face_native_keys)?;
    namespace.set_arena(ctx, "tolerant_vertex_tails", &native.tolerant_vertex_tails)?;
    namespace.set_arena(ctx, "tolerant_edge_tails", &native.tolerant_edge_tails)?;
    namespace.set_arena(
        ctx,
        "tolerant_coedge_parameters",
        &native.tolerant_coedge_parameters,
    )?;
    namespace.set_arena(
        ctx,
        "mesh_surface_sentinels",
        &native.mesh_surface_sentinels,
    )?;
    namespace.set_arena(ctx, "wire_topologies", &native.wire_topologies)?;
    namespace.set_arena(ctx, "transform_hints", &native.transform_hints)?;
    namespace.set_arena(ctx, "body_native_keys", &native.body_native_keys)?;

    Ok((namespace, remainder))
}

/// The typed ASM arenas of a solved model.
pub struct AsmNativeRecords {
    /// Kernel continuity classifications stored on solved edges.
    pub edge_continuities: Vec<EdgeContinuity>,
    /// Native owner-coedge selectors stored on solved edges.
    pub edge_ownerships: Vec<EdgeOwnership>,
    /// Native owner-edge and endpoint-slot fields stored on solved vertices.
    pub vertex_ownerships: Vec<VertexOwnership>,
    /// Native sidedness fields stored on solved faces.
    pub face_sidedness: Vec<FaceSidedness>,
    /// Native Design-join key field for every emitted face, including null keys.
    pub face_native_keys: Vec<FaceNativeKey>,
    /// Native parameter intervals stored on tolerant coedges.
    pub tolerant_coedge_parameters: Vec<TolerantCoedgeParameters>,
    /// Native trailing fields stored on tolerant edges.
    pub tolerant_edge_tails: Vec<TolerantEdgeTail>,
    /// Native trailing fields stored on tolerant vertices.
    pub tolerant_vertex_tails: Vec<TolerantVertexTail>,
    /// Zero-payload mesh-surface records used by emitted faces.
    pub mesh_surface_sentinels: Vec<MeshSurfaceSentinel>,
    /// Native rotation/reflection/shear classifications stored on transforms.
    pub transform_hints: Vec<TransformHints>,
    /// Native Design-join key field for every emitted body, including null keys.
    pub body_native_keys: Vec<BodyNativeKey>,
    /// Native wire records projected onto solved shells.
    pub wire_topologies: Vec<WireTopology>,
}

/// Move the neutral graph into the document and give the embedding codec
/// ownership of the typed kernel records.
pub fn transfer_typed(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    mut brep: AsmBrep,
) -> Result<(AsmNativeRecords, AsmTransferRemainder), CodecError> {
    let attributes = brep.attributes.len();
    transfer_geometry(ctx, &mut ir.geometry, &mut brep, attributes)?;
    let AsmBrep {
        bodies: _,
        regions: _,
        shells: _,
        faces: _,
        loops: _,
        coedges: _,
        edges: _,
        vertices: _,
        points: _,
        surfaces: _,
        curves: _,
        pcurves: _,
        procedural_surfaces: _,
        procedural_curves: _,
        edge_continuities,
        edge_ownerships,
        vertex_ownerships,
        face_sidedness,
        face_native_keys,
        tolerant_coedge_parameters,
        tolerant_edge_tails,
        tolerant_vertex_tails,
        mesh_surface_sentinels,
        transform_hints,
        body_native_keys,
        wire_topologies,
        attributes,
        unknowns,
        stats,
        annotation_records,
        unbounded_faces,
        chain_order: _,
        withheld,
        undecoded_procedural_curve_edges,
        approximated_procedural_curve_edges,
        retained_kinds,
    } = brep;
    ir.model.attributes.extend(attributes);

    Ok((
        AsmNativeRecords {
            edge_continuities,
            edge_ownerships,
            vertex_ownerships,
            face_sidedness,
            face_native_keys,
            tolerant_coedge_parameters,
            tolerant_edge_tails,
            tolerant_vertex_tails,
            mesh_surface_sentinels,
            transform_hints,
            body_native_keys,
            wire_topologies,
        },
        AsmTransferRemainder {
            unknowns,
            stats,
            annotation_records,
            unbounded_faces,
            withheld,
            undecoded_procedural_curve_edges,
            approximated_procedural_curve_edges,
            retained_kinds,
        },
    ))
}

/// The record counts of the topology and carrier arenas, which [`AsmBrep`] and
/// [`Topology`] name alike.
macro_rules! arena_counts {
    ($graph:ident) => {
        [
            $graph.bodies.len(),
            $graph.regions.len(),
            $graph.shells.len(),
            $graph.faces.len(),
            $graph.loops.len(),
            $graph.coedges.len(),
            $graph.edges.len(),
            $graph.vertices.len(),
            $graph.points.len(),
            $graph.surfaces.len(),
            $graph.curves.len(),
            $graph.pcurves.len(),
        ]
    };
}

/// Charges `total` entities against `ctx` using the shared ASM admission label.
pub fn charge_entity_count(ctx: &DecodeContext<'_>, total: u64) -> Result<(), CodecError> {
    ctx.charge_entities(total, "admit ASM entities")
}

fn charge_counts(
    ctx: &DecodeContext<'_>,
    arenas: [usize; 12],
    subds: usize,
    surfaces: usize,
    curves: usize,
    attributes: usize,
) -> Result<(), CodecError> {
    let total = arenas
        .into_iter()
        .chain([subds, surfaces, curves, attributes])
        .try_fold(0_u64, |total, count| {
            total
                .checked_add(u64_from_index(count))
                .ok_or_else(|| CodecError::malformed("ASM entity count overflows u64"))
        })?;
    charge_entity_count(ctx, total)
}

/// Charges the topology/carrier arenas, subdivision cages, procedural lists,
/// and `attributes` of `topology` against `ctx`.
pub fn charge_topology(
    ctx: &DecodeContext<'_>,
    topology: &Topology,
    attributes: usize,
) -> Result<(), CodecError> {
    charge_counts(
        ctx,
        arena_counts!(topology),
        topology.subds.len(),
        topology.procedural_surfaces.len(),
        topology.procedural_curves.len(),
        attributes,
    )
}

/// Localizes subset curves, charges entity counts, and attaches procedural
/// arenas directly onto `geometry` without an intermediate [`AsmBrep`].
pub fn finalize_state_topology(
    ctx: &DecodeContext<'_>,
    geometry: &mut Topology,
    procedural_surfaces: Vec<(
        cadmpeg_ir::ids::SurfaceId,
        cadmpeg_ir::geometry::ProceduralSurface,
    )>,
    procedural_curves: Vec<(
        cadmpeg_ir::ids::CurveId,
        cadmpeg_ir::geometry::ProceduralCurve,
    )>,
    attributes: usize,
) -> Result<(), CodecError> {
    transfer_prepared(
        ctx,
        geometry,
        None,
        procedural_surfaces,
        procedural_curves,
        attributes,
    )
}

/// Moves the geometry arenas of `brep` into `geometry` as
/// [`transfer_into_ir`] does, where the graph carries `attributes`
/// attributes that the caller transfers itself.
pub fn transfer_geometry(
    ctx: &DecodeContext<'_>,
    geometry: &mut Topology,
    brep: &mut AsmBrep,
    attributes: usize,
) -> Result<(), CodecError> {
    let surfaces = std::mem::take(&mut brep.procedural_surfaces);
    let curves = std::mem::take(&mut brep.procedural_curves);
    transfer_prepared(ctx, geometry, Some(brep), surfaces, curves, attributes)
}

fn transfer_prepared(
    ctx: &DecodeContext<'_>,
    geometry: &mut Topology,
    mut from: Option<&mut AsmBrep>,
    surfaces: Vec<(
        cadmpeg_ir::ids::SurfaceId,
        cadmpeg_ir::geometry::ProceduralSurface,
    )>,
    curves: Vec<(
        cadmpeg_ir::ids::CurveId,
        cadmpeg_ir::geometry::ProceduralCurve,
    )>,
    attributes: usize,
) -> Result<(), CodecError> {
    fn move_arena<T>(to: &mut Vec<T>, from: &mut Vec<T>) {
        let records = std::mem::take(from);
        if to.is_empty() {
            *to = records;
        } else {
            to.extend(records);
        }
    }

    let arenas = match from.as_deref() {
        Some(brep) => arena_counts!(brep),
        None => arena_counts!(geometry),
    };
    let (dst_curves, dst_edges, dst_coedges) = match from.as_deref_mut() {
        Some(brep) => (
            &mut brep.curves[..],
            &mut brep.edges[..],
            &mut brep.coedges[..],
        ),
        None => (
            &mut geometry.curves[..],
            &mut geometry.edges[..],
            &mut geometry.coedges[..],
        ),
    };
    super::subsets::localize_subsets(dst_curves, dst_edges, dst_coedges, &curves)?;
    let subds = if from.is_none() {
        geometry.subds.len()
    } else {
        0
    };
    charge_counts(ctx, arenas, subds, surfaces.len(), curves.len(), attributes)?;
    if let Some(brep) = from {
        move_arena(&mut geometry.bodies, &mut brep.bodies);
        move_arena(&mut geometry.regions, &mut brep.regions);
        move_arena(&mut geometry.shells, &mut brep.shells);
        move_arena(&mut geometry.faces, &mut brep.faces);
        move_arena(&mut geometry.loops, &mut brep.loops);
        move_arena(&mut geometry.coedges, &mut brep.coedges);
        move_arena(&mut geometry.edges, &mut brep.edges);
        move_arena(&mut geometry.vertices, &mut brep.vertices);
        move_arena(&mut geometry.points, &mut brep.points);
        move_arena(&mut geometry.surfaces, &mut brep.surfaces);
        move_arena(&mut geometry.curves, &mut brep.curves);
        move_arena(&mut geometry.pcurves, &mut brep.pcurves);
    }
    geometry
        .add_procedural_batch(surfaces)?
        .map_err(CodecError::malformed)?;
    geometry
        .add_procedural_batch(curves)?
        .map_err(CodecError::malformed)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    use super::transfer_into_ir;
    use crate::brep::AsmBrep;
    use crate::test_support::native_token;
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_ir::document::CadIr;

    #[test]
    fn transfer_refuses_entities_before_mutating_the_destination() {
        use cadmpeg_core::decode::ResourceDimension;
        use cadmpeg_core::CodecError;
        use cadmpeg_ir::ids::{BodyId, RegionId};
        use cadmpeg_ir::topology::Region;

        let source = [0_u8];
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(&source, &arena, &policy)
            .expect("test root fits policy");
        let mut brep = AsmBrep::default();
        brep.regions.push(Region::new(
            RegionId::mint("sat:brep:region#1").unwrap(),
            BodyId::mint("sat:brep:body#1").unwrap(),
            Vec::new(),
        ));
        let mut ir = CadIr::empty();
        let error = transfer_into_ir(&ctx, &mut ir, native_token(), brep)
            .err()
            .expect("one entity exceeds zero entities");
        let CodecError::ResourceLimit(limit) = error else {
            panic!("expected entity refusal: {error:?}");
        };
        assert_eq!(limit.dimension, ResourceDimension::Entities);
        assert_eq!(limit.operation, "admit ASM entities");
        assert_eq!(ir.entity_count(), 0);
        assert!(ir.geometry.regions.is_empty());
        assert!(ir.native.namespace_any("test").is_none());
    }

    #[test]
    fn transfer_refuses_to_replace_existing_asm_native_records() {
        #[derive(serde::Deserialize, serde::Serialize)]
        struct HeldRecord {
            id: String,
        }

        let source = [0_u8];
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&source, &arena, &DecodePolicy::default())
            .expect("test root fits policy");
        let mut ir = CadIr::empty();
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("test"))
            .set_arena(
                &ctx,
                "body_native_keys",
                &[HeldRecord {
                    id: "sat:test:held#0".into(),
                }],
            )
            .expect("test native record serializes");
        assert!(transfer_into_ir(&ctx, &mut ir, native_token(), AsmBrep::default()).is_err());
        let held: Vec<HeldRecord> = ir
            .native
            .namespace_any("test")
            .expect("namespace remains present")
            .arena_as("body_native_keys")
            .expect("held record remains readable");
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].id, "sat:test:held#0");
    }
}
