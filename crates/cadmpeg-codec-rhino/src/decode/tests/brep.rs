// SPDX-License-Identifier: Apache-2.0

use super::super::decode_pcurves;
use super::ObjectDisplay;
use super::{
    append_line_payload, append_record_links, brep_free_vertex_indices, child, face_components,
    line_nurbs, region_shell_groups_without_records, source_shaped_plane_brep, stage_brep,
    with_expand_bytes, ArchiveVersion, Body, BodyKind, BrepDraft, BrepTransferInput,
    BrepTransferKind, CadIr, Curve, CurveGeometry, MillimeterScale, NativeUnknownRecord,
    PcurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SourceObjectAssociation, Surface,
    UnknownId,
};
use crate::loss::RhinoLossCode;

#[test]
fn plane_pcurve_scaling_keeps_the_plane_surface() {
    let plane = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("valid plane");
    let surface_id: cadmpeg_ir::ids::SurfaceId = "rhino:object:surface#plane"
        .try_into()
        .expect("valid identity");
    let mut staged = BrepDraft::default();
    staged.draft.geometry_mut().surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            plane,
        )),
        source_object: None,
    });
    let scale = crate::test_support::millimeter_scale(25.4);
    super::super::scale_plane_pcurves(&mut staged, scale).expect("scale plane pcurves");
    assert_eq!(staged.draft.geometry().surfaces[0].id, surface_id);
}

#[test]
fn fallback_discards_topology_and_unknown_record_self_link() {
    let curve_id: cadmpeg_ir::ids::CurveId = "rhino:object:curve#x.c3-0"
        .try_into()
        .expect("valid identity");
    let surface_id: cadmpeg_ir::ids::SurfaceId = "rhino:object:surface#x.slot-0"
        .try_into()
        .expect("valid identity");
    let mut staged = BrepDraft {
        links: vec![
            curve_id.to_string(),
            surface_id.to_string(),
            "rhino:object:body#x".to_string(),
            "rhino:object:record#x".to_string(),
        ],
        ..BrepDraft::default()
    };
    staged.draft.geometry_mut().curves.push(Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        source_object: None,
    });
    staged.draft.geometry_mut().surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: None,
        }),
        source_object: None,
    });
    staged.draft.geometry_mut().bodies.push(Body {
        id: "rhino:object:body#x".try_into().expect("valid identity"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    staged = staged.free_carrier_fallback("C2 failure");
    assert_eq!(staged.kind, BrepTransferKind::FreeCarrierFallback);
    assert!(staged.draft.geometry().bodies.is_empty());
    assert_eq!(
        staged.links,
        vec![curve_id.to_string(), surface_id.to_string()]
    );
    assert!(staged.warnings.iter().any(|warning| warning.contains("C2")));
}

#[test]
fn failed_brep_retains_its_mathematics_as_support_geometry() {
    let (data, raw) = source_shaped_plane_brep();
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("source Brep");
    let association = SourceObjectAssociation {
        format: cadmpeg_ir::codec_id!("rhino"),
        geometry_role: None,
        object_id: cadmpeg_core::nonblank_literal!("failed-brep"),
        instance_path: Vec::new(),
    };
    let staged = with_expand_bytes(&data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "failed",
            association: &association,
            display: &ObjectDisplay::default(),
            scale: crate::test_support::millimeter_scale(1.0),
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
    .expect("stage source Brep");
    assert!(staged.draft.geometry().surfaces.iter().all(|surface| {
        surface
            .source_object
            .as_ref()
            .expect("source")
            .geometry_role
            == Some(cadmpeg_ir::SourceGeometryRole::Support)
    }));
    let geometry = staged.draft.geometry().surfaces[0].geometry.clone();
    let staged = staged.free_carrier_fallback("unreadable trim");
    let retained = &staged.draft.geometry().surfaces[0];
    assert_eq!(retained.geometry, geometry);
    let source = retained.source_object.as_ref().expect("source metadata");
    assert_eq!(
        source.geometry_role,
        Some(cadmpeg_ir::SourceGeometryRole::Support)
    );
    assert_eq!(source.object_id.as_str(), "failed-brep");
}

#[test]
fn fallback_candidate_links_free_carrier_before_full_ir_validation() {
    let unknown: UnknownId = "rhino:object:record#x".try_into().expect("valid identity");
    let curve_id: cadmpeg_ir::ids::CurveId = "rhino:object:curve#x.c3-0"
        .try_into()
        .expect("valid identity");
    let mut candidate = CadIr::empty();
    candidate
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "rhino",
            &[NativeUnknownRecord {
                id: unknown.clone(),
                links: Vec::new(),
            }],
        )
        .expect("required invariant");
    let mut staged = BrepDraft {
        kind: BrepTransferKind::FreeCarrierFallback,
        links: vec![unknown.to_string(), curve_id.to_string()],
        ..BrepDraft::default()
    };
    staged.draft.geometry_mut().curves.push(Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(line_nurbs(0.0, 1.0, false))),
        source_object: None,
    });
    let links = staged.links.clone();
    staged
        .draft
        .commit(
            &mut candidate,
            &mut cadmpeg_ir::Annotations::default(),
            &cadmpeg_core::decode::test_support::service_decode_context(),
        )
        .unwrap()
        .expect("commit fallback carrier");
    append_record_links(&mut candidate, &unknown, &links);
    assert_eq!(
        candidate
            .native_unknowns("rhino")
            .expect("required invariant")[0]
            .links
            .iter()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .collect::<Vec<_>>(),
        vec![curve_id.to_string()]
    );
    cadmpeg_ir::examples::add_document_root(&mut candidate);
    let report =
        cadmpeg_ir::validate::validate_neutral(&candidate).expect("validate the neutral model");
    assert!(report.is_ok(), "{report:?}");
}

#[test]
fn colliding_staged_ids_are_rejected_without_mutating_the_candidate() {
    let curve_id: cadmpeg_ir::ids::CurveId = "rhino:object:curve#x.c3-0"
        .try_into()
        .expect("valid identity");
    let curve = Curve {
        parameter_range: None,
        id: curve_id,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(line_nurbs(0.0, 1.0, false))),
        source_object: None,
    };
    let mut live = CadIr::empty();
    live.geometry.curves.push(curve.clone());
    let mut candidate = live.clone();
    let mut staged = BrepDraft::default();
    staged.draft.geometry_mut().curves.push(curve);
    assert!(staged
        .draft
        .commit(
            &mut candidate,
            &mut cadmpeg_ir::Annotations::default(),
            &cadmpeg_core::decode::test_support::service_decode_context()
        )
        .unwrap()
        .is_err());
    assert_eq!(candidate, live);
    assert_eq!(live.geometry.curves.len(), 1);
}

#[test]
fn source_shaped_plane_brep_stages_complete_scaled_valid_ir() {
    let (data, raw) = source_shaped_plane_brep();
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate source-shaped Brep");
    let association = SourceObjectAssociation {
        geometry_role: None,
        format: cadmpeg_ir::codec_id!("rhino"),
        object_id: cadmpeg_core::text::NonBlankString::new("plane-brep".to_string())
            .expect("nonempty source identity"),
        instance_path: Vec::new(),
    };
    let unknown: UnknownId = "rhino:object:record#plane"
        .try_into()
        .expect("valid identity");
    let staged = with_expand_bytes(&data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "plane",
            association: &association,
            display: &ObjectDisplay::default(),
            scale: crate::test_support::millimeter_scale(25.4),
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
    .expect("stage plane Brep");
    assert_eq!(staged.kind, BrepTransferKind::FullTopology);
    let geometry = staged.draft.geometry();
    assert_eq!(
        (
            geometry.bodies.len(),
            geometry.regions.len(),
            geometry.shells.len(),
            geometry.faces.len(),
            geometry.loops.len(),
            geometry.coedges.len(),
            geometry.edges.len(),
            geometry.vertices.len(),
            geometry.pcurves.len(),
            geometry.curves.len(),
            geometry.surfaces.len(),
        ),
        (1, 1, 1, 1, 1, 3, 3, 3, 3, 3, 1)
    );
    assert_eq!(geometry.points[1].position().get().x, 25.4);
    assert_eq!(
        geometry.vertices[0]
            .tolerance
            .map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(0.254)
    );
    assert_eq!(
        geometry.edges[0]
            .tolerance
            .map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(0.254)
    );
    assert_eq!(
        geometry.pcurves[0]
            .fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        Some(0.02)
    );
    let PcurveGeometry::Nurbs { nurbs } = &geometry.pcurves[0].geometry else {
        panic!("line C2 must be a NURBS pcurve");
    };
    // Plane parameters are lengths: the native `u = 1.0` trim endpoint
    // scales with the document (inches -> millimeters).
    assert_eq!(nurbs.control_points()[1].u, 25.4);
    assert_eq!(geometry.coedges[0].radial_next, geometry.coedges[0].id);
    let links = staged.links.clone();
    let mut candidate = CadIr::empty();
    candidate
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "rhino",
            &[NativeUnknownRecord {
                id: unknown.clone(),
                links: Vec::new(),
            }],
        )
        .expect("required invariant");
    staged
        .draft
        .commit(
            &mut candidate,
            &mut cadmpeg_ir::Annotations::default(),
            &cadmpeg_core::decode::test_support::service_decode_context(),
        )
        .unwrap()
        .expect("commit staged plane B-rep");
    append_record_links(&mut candidate, &unknown, &links);
    cadmpeg_ir::examples::add_document_root(&mut candidate);
    let report =
        cadmpeg_ir::validate::validate_neutral(&candidate).expect("validate the neutral model");
    assert!(report.is_ok(), "{report:?}");
}

/// The trim tolerances are parameters of the surface. Only the legacy
/// model-space tolerance of the trim measures its edge.
#[test]
fn a_singular_edge_has_the_model_space_tolerance_of_its_trim() {
    let (data, mut raw) = source_shaped_plane_brep();
    let mut singular = raw.trims[2].clone();
    singular.index = 3;
    singular.edge = None;
    singular.vertices = [0, 0];
    singular.trim_type = crate::brep::RawTrimKind::Singular;
    singular.tolerances = [0.02, 0.03];
    singular.legacy_tolerances = [0.02, 0.5];
    raw.trims.push(singular);
    raw.loops[0].trims.push(3);
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate singular Brep");
    let staged = with_expand_bytes(&data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "singular",
            association: &super::test_association(),
            display: &ObjectDisplay::default(),
            scale: crate::test_support::millimeter_scale(25.4),
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
    .expect("stage singular Brep");
    let edges = &staged.draft.geometry().edges;
    assert_eq!(edges.len(), 4);
    assert_eq!(
        edges[3]
            .tolerance
            .map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(12.7)
    );
}

/// The loop list of a face can state its outer loop before a loop that the
/// loop array stores first.
#[test]
fn a_face_states_the_roles_of_its_loops_in_its_own_order() {
    let (data, mut raw) = source_shaped_plane_brep();
    let shifted = |values: [i32; 2]| values.map(|value| value + 3);
    for index in 0..3 {
        let mut vertex = raw.vertices[index].clone();
        vertex.index += 3;
        for edge in &mut vertex.edges {
            *edge += 3;
        }
        raw.vertices.push(vertex);
        let mut edge = raw.edges[index].clone();
        edge.index += 3;
        edge.vertices = shifted(edge.vertices);
        edge.trims = vec![edge.index];
        raw.edges.push(edge);
        let mut trim = raw.trims[index].clone();
        trim.index += 3;
        trim.edge = Some(trim.index);
        trim.vertices = shifted(trim.vertices);
        trim.loop_index = 0;
        raw.trims.push(trim);
        raw.trims[index].loop_index = 1;
    }
    let mut hole = raw.loops[0].clone();
    hole.trims = vec![3, 4, 5];
    hole.loop_type = crate::brep::RawLoopKind::Inner;
    raw.loops[0].index = 1;
    raw.loops.insert(0, hole);
    raw.faces[0].loops = vec![1, 0];
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate a face with a hole");
    let staged = with_expand_bytes(&data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "hole",
            association: &super::test_association(),
            display: &ObjectDisplay::default(),
            scale: MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
    .expect("stage a face with a hole");
    let geometry = staged.draft.geometry();
    let loops = &geometry.loops;
    assert_eq!(
        geometry.faces[0].loops,
        cadmpeg_ir::topology::FaceLoops::classified(loops[1].id.clone(), vec![loops[0].id.clone()])
    );
}

/// The plane triangle Brep with each combination of a reversed face and a
/// trim whose C2 curve runs against it, staged, committed, and validated.
fn plane_brep_variant(face_reversed: bool, proxy_reversed: bool) -> CadIr {
    let (mut data, mut raw) = source_shaped_plane_brep();
    raw.faces[0].reversed_surface = face_reversed;
    if proxy_reversed {
        let line = raw.c2.slots[0].as_ref().expect("trim C2 curve").class_uuid;
        let range = super::append_line_payload(&mut data, [1.0, 0.0, 0.0], [0.0, 0.0, 0.0], 2);
        raw.c2.slots[0] = Some(super::child(line, range));
        raw.trims[0].proxy_reversed = true;
        raw.trims[0].domain = super::finite_interval([-1.0, 0.0]);
    }
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate plane Brep");
    let association = SourceObjectAssociation {
        geometry_role: None,
        format: cadmpeg_ir::codec_id!("rhino"),
        object_id: cadmpeg_core::text::NonBlankString::new("plane-brep".to_string())
            .expect("nonempty source identity"),
        instance_path: Vec::new(),
    };
    let staged = with_expand_bytes(&data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "plane",
            association: &association,
            display: &ObjectDisplay::default(),
            scale: MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
    .expect("stage plane Brep");
    assert_eq!(staged.kind, BrepTransferKind::FullTopology);
    let mut ir = CadIr::empty();
    staged
        .draft
        .commit(
            &mut ir,
            &mut cadmpeg_ir::Annotations::default(),
            &cadmpeg_core::decode::test_support::service_decode_context(),
        )
        .unwrap()
        .expect("commit staged plane Brep");
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = cadmpeg_ir::validate::validate_neutral(&ir).expect("validate the neutral model");
    assert!(report.is_ok(), "{report:?}");
    ir
}

#[test]
fn an_outer_loop_runs_counterclockwise_about_the_face_normal_with_each_use_on_its_coedge() {
    for face_reversed in [false, true] {
        for proxy_reversed in [false, true] {
            let ir = plane_brep_variant(face_reversed, proxy_reversed);
            assert_uses_on_counterclockwise_loop(&ir, (face_reversed, proxy_reversed));
        }
    }
}

#[test]
fn a_trim_of_a_reversed_proxy_is_written_back_along_its_coedge() {
    use cadmpeg_ir::codec::write::target::TargetRequest;
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    for face_reversed in [false, true] {
        let ir = plane_brep_variant(face_reversed, true);
        let mut bytes = Vec::new();
        let report = crate::RhinoCodec
            .plan(
                EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                    crate::RhinoArchiveVersion::V8.descriptor().id.as_str(),
                )),
            )
            .and_then(|plan| plan.write_to(&mut bytes))
            .expect("write the plane Brep");
        assert!(
            report
                .losses
                .iter()
                .all(|loss| !loss.code.to_string().starts_with("export/record")),
            "{:?}",
            report.losses
        );
        let decoded = crate::RhinoCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode the written plane Brep");
        let decoded = decoded.ir();
        assert_eq!(decoded.geometry.bodies.len(), 1);
        assert_eq!(decoded.geometry.faces.len(), 1);
        assert_uses_on_counterclockwise_loop(decoded, (face_reversed, true));
    }
}

/// Asserts that the outer loop of the one face of `ir` runs
/// counterclockwise about the face normal and that each pcurve use runs from
/// the start to the end of its coedge.
fn assert_uses_on_counterclockwise_loop(ir: &CadIr, case: (bool, bool)) {
    use cadmpeg_ir::topology::Sense;

    let geometry = &ir.geometry;
    let face = &geometry.faces[0];
    let normal = cadmpeg_ir::math::Vector3::new(
        0.0,
        0.0,
        if face.sense == Sense::Reversed {
            -1.0
        } else {
            1.0
        },
    );
    let loop_ = &geometry.loops[0];
    for id in loop_.coedges() {
        let coedge = geometry
            .coedges
            .iter()
            .find(|coedge| coedge.id == *id)
            .expect("coedge");
        let [start, end] = crate::test_support::coedge_ends(ir, coedge);
        let [use_] = coedge.pcurves.as_slice() else {
            panic!("one pcurve use per coedge");
        };
        let pcurve = geometry
            .pcurves
            .iter()
            .find(|pcurve| pcurve.id == use_.pcurve)
            .expect("pcurve");
        let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
            panic!("line C2 must be a NURBS pcurve");
        };
        let lifted = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            nurbs
                .lift(|point| cadmpeg_ir::math::Point3::new(point.u, point.v, 0.0))
                .expect("lift pcurve"),
        ));
        let range = use_.parameter_range.expect("use interval").endpoints();
        let [use_start, use_end] = range.map(|parameter| {
            cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &lifted,
                parameter,
            )
            .expect("evaluate pcurve")
            .get()
        });
        let case = (case, coedge.id.as_str());
        assert!(use_start.distance(start) < 1e-12, "{case:?}");
        assert!(use_end.distance(end) < 1e-12, "{case:?}");
    }
    let twice_area = crate::test_support::loop_twice_area_about(ir, loop_, normal);
    assert!((twice_area - 1.0).abs() < 1e-12, "{case:?}: {twice_area}");
}

#[test]
fn isolated_brep_vertices_are_owned_by_the_only_shell() {
    let (data, mut raw) = source_shaped_plane_brep();
    raw.vertices.push(crate::brep::RawBrepVertex {
        index: 3,
        point: crate::settings::CoordinateLane::Admitted(
            crate::test_support::point3([2.0, 2.0, 0.0]).0,
        ),
        edges: Vec::new(),
        tolerance: 0.0,
        source_range: 0..0,
    });
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate Brep");
    let association = SourceObjectAssociation {
        geometry_role: None,
        format: cadmpeg_ir::codec_id!("rhino"),
        object_id: cadmpeg_core::text::NonBlankString::new("free-vertex-brep".to_string())
            .expect("nonempty source identity"),
        instance_path: Vec::new(),
    };
    let unknown: UnknownId = "rhino:object:record#free-vertex"
        .try_into()
        .expect("valid identity");
    let staged = with_expand_bytes(&data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "free-vertex",
            association: &association,
            display: &ObjectDisplay::default(),
            scale: MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
    .expect("stage Brep with an isolated vertex");
    assert_eq!(staged.kind, BrepTransferKind::FullTopology);
    assert_eq!(
        staged.draft.geometry().shells[0]
            .free_vertices()
            .cloned()
            .collect::<Vec<_>>(),
        vec!["rhino:object:vertex#free-vertex.slot-3"
            .try_into()
            .expect("valid identity")]
    );

    let mut candidate = CadIr::empty();
    candidate
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "rhino",
            &[NativeUnknownRecord {
                id: unknown,
                links: Vec::new(),
            }],
        )
        .expect("required invariant");
    staged
        .draft
        .commit(
            &mut candidate,
            &mut cadmpeg_ir::Annotations::default(),
            &cadmpeg_core::decode::test_support::service_decode_context(),
        )
        .unwrap()
        .expect("commit Brep with an isolated vertex");
    cadmpeg_ir::examples::add_document_root(&mut candidate);
    let report =
        cadmpeg_ir::validate::validate_neutral(&candidate).expect("validate the neutral model");
    assert!(report.is_ok(), "{report:?}");
}

#[test]
fn failed_trim_pcurve_does_not_discard_brep_topology() {
    let (mut data, raw) = source_shaped_plane_brep();
    let pcurve = raw.c2.slots[1].as_ref().expect("C2 slot");
    data[pcurve.class_data_range.start] = 0;
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate source-shaped Brep");
    let association = SourceObjectAssociation {
        geometry_role: None,
        format: cadmpeg_ir::codec_id!("rhino"),
        object_id: cadmpeg_core::text::NonBlankString::new("plane-brep".to_string())
            .expect("nonempty source identity"),
        instance_path: Vec::new(),
    };
    let staged = with_expand_bytes(&data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "plane",
            association: &association,
            display: &ObjectDisplay::default(),
            scale: MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
    .expect("stage Brep without one pcurve");
    assert_eq!(staged.kind, BrepTransferKind::FullTopology);
    assert_eq!(staged.draft.geometry().pcurves.len(), 2);
    assert!(staged
        .warnings
        .iter()
        .any(|warning| warning.contains("trim 1 C2 omitted")));
}

#[test]
fn disconnected_incidence_produces_deterministic_shell_groups() {
    let grouping = with_expand_bytes(&[], |expand| {
        region_shell_groups_without_records(expand.ctx(), &[1, 0, 1, 0])
            .expect("shell-group allocation")
    });
    assert!(grouping.fallback);
    assert_eq!(grouping.face_groups, vec![1, 0, 1, 0]);
    assert_eq!(
        grouping
            .shells
            .iter()
            .map(|shell| shell.region)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
    assert_eq!(
        grouping
            .shells
            .iter()
            .map(|shell| shell.faces.clone())
            .collect::<Vec<_>>(),
        vec![vec![1, 3], vec![0, 2]]
    );
}

#[test]
fn face_components_label_an_isolated_face() {
    let resolved = crate::brep::ResolvedBrep {
        faces: vec![crate::brep::ResolvedFace {
            surface: 0,
            loops: Vec::new(),
        }],
        ..crate::brep::ResolvedBrep::default()
    };
    assert_eq!(face_components(&resolved), [0]);
}

fn connected_face_fixture() -> crate::brep::ResolvedBrep {
    let tolerance = crate::brep::BrepTolerance::new(0.0).expect("valid tolerance");
    crate::brep::ResolvedBrep {
        edges: vec![crate::brep::ResolvedEdge {
            curve: 0,
            vertices: [0, 0],
            trims: vec![0],
            tolerance,
        }],
        trims: vec![crate::brep::ResolvedTrim {
            curve: None,
            edge: Some(0),
            vertices: [0, 0],
            loop_index: 0,
            parameter_tolerance: tolerance,
            model_tolerance: tolerance,
        }],
        loops: vec![crate::brep::ResolvedLoop {
            trims: vec![0],
            face: 0,
        }],
        faces: vec![crate::brep::ResolvedFace {
            surface: 0,
            loops: vec![0],
        }],
        ..crate::brep::ResolvedBrep::default()
    }
}

#[test]
fn face_components_label_a_connected_face() {
    let resolved = connected_face_fixture();
    assert_eq!(face_components(&resolved), [0]);
}

#[test]
fn brep_free_vertex_indices_list_an_isolated_vertex() {
    let resolved = crate::brep::ResolvedBrep {
        vertices: vec![crate::brep::ResolvedVertex {
            edges: Vec::new(),
            tolerance: crate::brep::BrepTolerance::new(0.0).expect("valid tolerance"),
        }],
        ..crate::brep::ResolvedBrep::default()
    };
    assert_eq!(
        with_expand_bytes(&[], |expand| brep_free_vertex_indices(
            expand.ctx(),
            &resolved
        ))
        .expect("compute the B-rep free vertex indices"),
        vec![0]
    );
}

#[test]
fn brep_mesh_cache_stages_one_tessellation() {
    let (mut data, mut raw) = source_shaped_plane_brep();
    let mesh_start = data.len();
    data.push(0x30);
    data.extend(3_i32.to_le_bytes());
    data.extend(1_i32.to_le_bytes());
    for _ in 0..4 {
        data.extend(0.0_f64.to_le_bytes());
        data.extend(1.0_f64.to_le_bytes());
    }
    data.extend([0; 16]);
    data.extend([0; 64]);
    data.extend(0_i32.to_le_bytes());
    data.extend([0; 5]);
    data.extend(1_i32.to_le_bytes());
    data.extend([0, 1, 2, 2]);
    let vertex_bytes = [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
    data.extend(
        u32::try_from(vertex_bytes.len())
            .expect("vertex size")
            .to_le_bytes(),
    );
    data.extend(crc32fast::hash(&vertex_bytes).to_le_bytes());
    data.push(0);
    data.extend(vertex_bytes);
    for _ in 0..4 {
        data.extend(0_u32.to_le_bytes());
    }
    raw.render_meshes.push(Some(crate::brep::RawBrepMesh {
        mesh: crate::brep::RawBrepChild {
            class_uuid: crate::mesh::ON_MESH,
            class_data_range: mesh_start..data.len(),
            source_range: mesh_start..data.len(),
        },
        userdata: Vec::new(),
    }));
    let brep = crate::brep::ValidatedRawBrep::try_new(raw)
        .expect("validate Brep with one mesh cache slot");
    let association = SourceObjectAssociation {
        geometry_role: None,
        format: cadmpeg_ir::codec_id!("rhino"),
        object_id: cadmpeg_core::text::NonBlankString::new("plane-brep".to_string())
            .expect("nonempty source identity"),
        instance_path: Vec::new(),
    };
    let staged = with_expand_bytes(&data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "plane",
            association: &association,
            display: &ObjectDisplay::default(),
            scale: MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
    .expect("mesh cache fits service limits");
    assert_eq!(staged.draft.model().tessellations.len(), 1);
}

#[test]
fn a_trim_on_a_revolution_keeps_its_source_angle() {
    let (mut data, mut raw) = source_shaped_plane_brep();
    let start = data.len();
    data.extend(crate::surfaces::tests::valid_revolution_payload(0x20));
    raw.surfaces.slots = vec![Some(child(crate::surfaces::REV_SURFACE, start..data.len()))];
    let corners = [[4.0, 6.0], [9.0, 6.0], [4.0, 8.0]];
    for (index, slot) in raw.c2.slots.iter_mut().enumerate() {
        let [from, to] = [corners[index], corners[(index + 1) % 3]];
        let line = append_line_payload(&mut data, [from[0], from[1], 0.0], [to[0], to[1], 0.0], 2);
        let slot = slot.as_mut().expect("a C2 child");
        slot.source_range = line.clone();
        slot.class_data_range = line;
    }
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate the Brep");
    let association = SourceObjectAssociation {
        geometry_role: None,
        format: cadmpeg_ir::codec_id!("rhino"),
        object_id: cadmpeg_core::text::NonBlankString::new("revolution-brep".to_string())
            .expect("nonempty source identity"),
        instance_path: Vec::new(),
    };
    let staged = with_expand_bytes(&data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "revolution",
            association: &association,
            display: &ObjectDisplay::default(),
            scale: MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
    .expect("stage the Brep");
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry = staged.draft.geometry().clone();
    let model = cadmpeg_ir::index::ModelIndex::build(&ir);
    let geometry = &ir.geometry;
    assert_eq!(geometry.pcurves.len(), 3, "{:?}", staged.warnings);
    // The profile runs from x = 2 to x = 3 over [6, 8] and turns about the
    // z direction through (1, 2, 3) from 0.25 to 1.25 over [4, 9].
    let source_point = |[u, v]: [f64; 2]| {
        let (sin, cos) = (0.25 + (u - 4.0) / 5.0).sin_cos();
        let (x, y) = (2.0 + (v - 6.0) / 2.0 - 1.0, -2.0);
        cadmpeg_ir::math::Point3::new(1.0 + x * cos - y * sin, 2.0 + x * sin + y * cos, 0.0)
    };
    for (index, pcurve) in geometry.pcurves.iter().enumerate() {
        let [from, to] = [corners[index], corners[(index + 1) % 3]];
        for fraction in [0.0, 0.2, 0.5, 0.9, 1.0] {
            let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &pcurve.geometry,
                fraction,
            )
            .expect("pcurve point");
            let point = cadmpeg_ir::eval::model_surface_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &model,
                &geometry.surfaces[0].id,
                uv.u,
                uv.v,
            )
            .expect("surface point");
            let source =
                std::array::from_fn(|axis| from[axis] + fraction * (to[axis] - from[axis]));
            let gap = point.get().vector_from(source_point(source)).norm();
            assert!(gap < 1.0e-5, "trim {index} at {fraction}: {gap}");
        }
    }
}

#[test]
fn reused_brep_c2_curve_decodes_every_pcurve() {
    let (data, mut raw) = source_shaped_plane_brep();
    raw.trims[1].curve = Some(0);
    let brep =
        crate::brep::ValidatedRawBrep::try_new(raw).expect("validate Brep with a shared C2 slot");
    let success = with_expand_bytes(&data, |expand| {
        decode_pcurves(
            expand.ctx(),
            &data,
            ArchiveVersion::V5,
            brep.raw(),
            brep.resolved(),
            "plane",
            &std::collections::HashMap::new(),
        )
    })
    .expect("decode pcurves");
    assert_eq!(success.values.len(), 3);
}

/// A dropped Brep display-mesh cache slot carries the mesh-cache code itself.
#[test]
fn a_dropped_brep_mesh_cache_slot_carries_the_mesh_cache_code() {
    let mut staged = BrepDraft::default();
    staged.mesh_cache_slot_dropped("render", 2, &"payload is truncated");
    assert_eq!(
        staged
            .warnings
            .iter()
            .map(|diagnostic| (diagnostic.code, diagnostic.message.as_str()))
            .collect::<Vec<_>>(),
        [(
            Some(RhinoLossCode::BrepMeshCacheDegraded),
            "invalid render mesh cache slot 2: payload is truncated"
        )]
    );
}

#[test]
fn fallback_keeps_thousands_of_free_carriers() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut staged = BrepDraft::default();
    for index in 0..4096 {
        let id: cadmpeg_ir::ids::CurveId =
            format!("rhino:object:curve#{index:08}").try_into().unwrap();
        staged.draft.geometry_mut().curves.push(Curve {
            id: id.clone(),
            parameter_range: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
        staged.links.push(id.to_string());
        staged.draft.exactness(&id, cadmpeg_ir::Exactness::Derived);
    }
    let staged = staged.free_carrier_fallback("synthetic topology rejection");
    assert_eq!(staged.draft.geometry().curves.len(), 4096);
    assert_eq!(staged.links.len(), 4096);
    ctx.finish_session().unwrap();
}
