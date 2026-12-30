// SPDX-License-Identifier: Apache-2.0

use super::ObjectDisplay;
use super::{
    append_line_payload, append_record_links, child, source_shaped_plane_brep, stage_brep,
    with_expand_bytes, ArchiveVersion, Body, BodyKind, BrepDraft, BrepTransferInput,
    BrepTransferKind, CadIr, Curve, CurveGeometry, MillimeterScale, NativeUnknownRecord,
    PcurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SourceObjectAssociation, Surface,
    UnknownId,
};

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
    staged.draft.geometry_mut().curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
    ));
    staged.draft.geometry_mut().surfaces.push(Surface::new(
        surface_id.clone(),
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: None,
        }),
    ));
    staged.draft.geometry_mut().bodies.push(Body::new(
        "rhino:object:body#x".try_into().expect("valid identity"),
        BodyKind::Sheet,
    ));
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
fn source_shaped_plane_brep_stages_complete_scaled_valid_ir() {
    let (data, raw) = source_shaped_plane_brep();
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate source-shaped Brep");
    let association = SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("rhino"),
        cadmpeg_core::text::NonBlankString::new("plane-brep".to_string())
            .expect("nonempty source identity"),
    );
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
    assert_eq!(nurbs.control_points()[1].u, 25.4);
    assert_eq!(geometry.coedges[0].radial_next, geometry.coedges[0].id);
    let links = staged.links.clone();
    let mut candidate = CadIr::empty();
    candidate
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "rhino",
            &[NativeUnknownRecord::new(unknown.clone())],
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
        cadmpeg_check::validate::validate_neutral(&candidate).expect("validate the neutral model");
    assert!(report.is_ok(), "{report:?}");
}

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

fn plane_brep_variant(face_reversed: bool, proxy_reversed: bool) -> CadIr {
    let (mut data, mut raw) = source_shaped_plane_brep();
    raw.faces[0].reversed_surface = face_reversed;
    if proxy_reversed {
        let line = super::object_at(&raw.c2, 0).class_uuid;
        let range = super::append_line_payload(&mut data, [1.0, 0.0, 0.0], [0.0, 0.0, 0.0], 2);
        raw.c2[0] = Some(super::child(line, range));
        raw.trims[0].proxy_reversed = true;
        raw.trims[0].domain = super::finite_interval([-1.0, 0.0]);
    }
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate plane Brep");
    let association = SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("rhino"),
        cadmpeg_core::text::NonBlankString::new("plane-brep".to_string())
            .expect("nonempty source identity"),
    );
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
    let report =
        cadmpeg_check::validate::validate_neutral(&ir).expect("validate the neutral model");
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
    let association = SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("rhino"),
        cadmpeg_core::text::NonBlankString::new("free-vertex-brep".to_string())
            .expect("nonempty source identity"),
    );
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
            &[NativeUnknownRecord::new(unknown)],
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
        cadmpeg_check::validate::validate_neutral(&candidate).expect("validate the neutral model");
    assert!(report.is_ok(), "{report:?}");
}

#[test]
fn failed_trim_pcurve_does_not_discard_brep_topology() {
    let (mut data, raw) = source_shaped_plane_brep();
    let pcurve = super::object_at(&raw.c2, 1);
    data[pcurve.class_data_range.start] = 0;
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate source-shaped Brep");
    let association = SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("rhino"),
        cadmpeg_core::text::NonBlankString::new("plane-brep".to_string())
            .expect("nonempty source identity"),
    );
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
fn non_finite_mapped_pole_charges_trim_pcurve_dropped() {
    let (mut data, raw) = source_shaped_plane_brep();
    let surface = super::object_at(&raw.surfaces, 0);
    // Version byte, the plane record, then the end of the U domain.
    let domain_end = surface.class_data_range.start + 1 + 16 * 8 + 8;
    data[domain_end..domain_end + 8].copy_from_slice(&1e-320_f64.to_le_bytes());
    let staged = stage_shaped_plane(&data, raw, "plane").expect("stage the plane");
    let dropped: Vec<_> = staged
        .warnings
        .iter()
        .filter(|warning| {
            warning.contains("invalid NURBS shape: control_points contains a non-finite point")
        })
        .collect();
    assert!(!dropped.is_empty(), "{:?}", staged.warnings);
    assert!(dropped
        .iter()
        .all(|warning| warning.code == Some(crate::loss::RhinoLossCode::TrimPcurveDropped)));
}

#[test]
fn a_trim_on_a_revolution_keeps_its_source_angle() {
    let (mut data, mut raw) = source_shaped_plane_brep();
    let start = data.len();
    data.extend(crate::surfaces::tests::valid_revolution_payload(0x20));
    raw.surfaces = vec![Some(child(crate::surfaces::REV_SURFACE, start..data.len()))];
    let corners = [[4.0, 6.0], [9.0, 6.0], [4.0, 8.0]];
    let class_uuid = super::object_at(&raw.c2, 0).class_uuid;
    for (index, slot) in raw.c2.iter_mut().enumerate() {
        let [from, to] = [corners[index], corners[(index + 1) % 3]];
        let line = append_line_payload(&mut data, [from[0], from[1], 0.0], [to[0], to[1], 0.0], 2);
        *slot = Some(child(class_uuid, line));
    }
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate the Brep");
    let association = SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("rhino"),
        cadmpeg_core::text::NonBlankString::new("revolution-brep".to_string())
            .expect("nonempty source identity"),
    );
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

const ON_UNSET_VALUE: f64 = -1.234_321_012_343_21e308;
const ON_UNSET_POSITIVE_VALUE: f64 = 1.234_321_012_343_21e308;

fn stage_shaped_plane(
    data: &[u8],
    raw: crate::brep::RawBrep,
    key: &str,
) -> Result<BrepDraft, crate::geometry_error::GeometryError> {
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate the Brep");
    with_expand_bytes(data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key,
            association: &super::test_association(),
            display: &ObjectDisplay::default(),
            scale: MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
}

fn with_proxy_domain(endpoints: [f64; 2]) -> (Vec<u8>, crate::brep::RawBrep) {
    let (data, mut raw) = source_shaped_plane_brep();
    let domain = super::finite_interval(endpoints);
    raw.edges[0].proxy_domain = domain;
    raw.trims[0].proxy_domain = domain;
    (data, raw)
}

fn assert_omitted_proxy_domain(staged: &BrepDraft) {
    assert_eq!(staged.kind, BrepTransferKind::FullTopology);
    let geometry = staged.draft.geometry();
    let edge = &geometry.edges[0];
    assert!(edge.carrier.curve().is_some());
    assert!(edge.carrier.param_range().is_none());
    let kept = geometry.edges[1]
        .carrier
        .param_range()
        .expect("a stated proxy domain")
        .get();
    assert_eq!(kept, [0.0, 1.0]);
    let use_ = &geometry.coedges[0].pcurves[0];
    assert!(use_.parameter_range.is_none());
    let pcurve = geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id == use_.pcurve)
        .expect("trim pcurve");
    assert!(pcurve.parameter_range().is_none());
    assert!(geometry.coedges[1].pcurves[0].parameter_range.is_some());
}

#[test]
fn empty_proxy_domain_is_omitted_from_the_edge_and_the_trim() {
    let (data, raw) = with_proxy_domain([ON_UNSET_VALUE, ON_UNSET_POSITIVE_VALUE]);
    let staged = stage_shaped_plane(&data, raw, "empty-proxy")
        .unwrap_or_else(|error| panic!("empty proxy domain refused the Brep: {error}"));
    assert_omitted_proxy_domain(&staged);
}

#[test]
fn unset_proxy_domain_still_stages_the_brep() {
    let (data, raw) = with_proxy_domain([ON_UNSET_VALUE, ON_UNSET_VALUE]);
    let staged = stage_shaped_plane(&data, raw, "unset-proxy")
        .unwrap_or_else(|error| panic!("unset proxy domain refused the Brep: {error}"));
    assert_omitted_proxy_domain(&staged);
}

#[test]
fn free_carrier_fallback_keeps_procedural_surface_link_and_exactness() {
    let curve_id: cadmpeg_ir::ids::CurveId = "rhino:object:curve#x.c3-0"
        .try_into()
        .expect("valid identity");
    let surface_id: cadmpeg_ir::ids::SurfaceId = "rhino:object:surface#x.slot-0"
        .try_into()
        .expect("valid identity");
    let proc_id: cadmpeg_ir::ids::ProceduralSurfaceId = "rhino:object:procedural-surface#x.slot-0"
        .try_into()
        .expect("valid identity");
    let mut staged = BrepDraft {
        links: vec![
            curve_id.to_string(),
            surface_id.to_string(),
            proc_id.to_string(),
            "rhino:object:body#x".to_string(),
        ],
        ..BrepDraft::default()
    };
    staged.draft.geometry_mut().curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
    ));
    staged.draft.geometry_mut().surfaces.push(Surface::new(
        surface_id.clone(),
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: None,
        }),
    ));
    let construction =
        cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
            curve_id.clone(),
            None,
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            None,
            None,
        )
        .expect("valid extrusion construction");
    let procedure = cadmpeg_ir::geometry::ProceduralSurface::new(
        proc_id.clone(),
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
            construction,
        ),
        None,
    );
    staged
        .draft
        .geometry_mut()
        .add_procedural_surface(&surface_id, procedure)
        .expect("attach procedural surface");
    staged
        .draft
        .exactness(&proc_id, cadmpeg_ir::Exactness::Derived);
    staged.draft.geometry_mut().bodies.push(Body::new(
        "rhino:object:body#x".try_into().expect("valid identity"),
        BodyKind::Sheet,
    ));

    let staged = staged.free_carrier_fallback("C2 failure");
    assert_eq!(staged.kind, BrepTransferKind::FreeCarrierFallback);
    assert!(staged.draft.geometry().bodies.is_empty());
    assert_eq!(staged.draft.geometry().procedural_surfaces.len(), 1);
    assert!(
        staged.links.iter().any(|link| link == proc_id.as_str()),
        "procedural surface link dropped: {:?}",
        staged.links
    );
    let mut base = CadIr::empty();
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    with_expand_bytes(&[], |expand| {
        staged
            .draft
            .commit(&mut base, &mut annotations, expand.ctx())
            .expect("commit")
            .expect("draft commit");
    });
    assert_eq!(
        annotations
            .exactness()
            .get(proc_id.as_str())
            .map(cadmpeg_ir::annotations::ExactnessNote::entity),
        Some(cadmpeg_ir::Exactness::Derived)
    );
}

#[test]
fn admit_brep_draft_keeps_consistent_plane_brep() {
    let (data, raw) = source_shaped_plane_brep();
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate source-shaped Brep");
    let association = SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("rhino"),
        cadmpeg_core::text::NonBlankString::new("plane-brep".to_string())
            .expect("nonempty source identity"),
    );
    let admitted = with_expand_bytes(&data, |expand| {
        let staged = stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "plane-ok",
            association: &association,
            display: &ObjectDisplay::default(),
            scale: MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
        .expect("stage plane Brep");
        super::super::admit_brep_draft(expand.ctx(), CadIr::empty().tolerances, staged)
            .expect("admit plane Brep")
    });
    assert_eq!(admitted.kind, BrepTransferKind::FullTopology);
    assert_eq!(admitted.draft.geometry().bodies.len(), 1);
}

#[test]
fn admit_brep_draft_falls_back_when_edge_misses_vertex() {
    let (data, mut raw) = source_shaped_plane_brep();
    raw.vertices[1].point =
        crate::settings::CoordinateLane::Admitted(crate::test_support::point3([25.0, 0.0, 0.0]).0);
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("validate mismatched Brep");
    let association = SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("rhino"),
        cadmpeg_core::text::NonBlankString::new("mismatched-edge-brep".to_string())
            .expect("nonempty source identity"),
    );
    let admitted = with_expand_bytes(&data, |expand| {
        let staged = stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "edge-miss",
            association: &association,
            display: &ObjectDisplay::default(),
            scale: MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
        .expect("stage mismatched Brep");
        super::super::admit_brep_draft(expand.ctx(), CadIr::empty().tolerances, staged)
            .expect("admit mismatched Brep")
    });
    assert_eq!(admitted.kind, BrepTransferKind::FreeCarrierFallback);
    assert!(admitted.draft.geometry().bodies.is_empty());
    assert!(!admitted.draft.geometry().curves.is_empty());
    assert!(!admitted.draft.geometry().surfaces.is_empty());
    assert!(
        admitted.warnings.iter().any(|warning| {
            warning.code == Some(crate::loss::RhinoLossCode::TopologyBrepFallback)
                && warning
                    .message
                    .contains("edge curve endpoints miss the edge's vertex positions")
        }),
        "expected edge consistency fallback warning, got {:?}",
        admitted.warnings
    );
    let mut ir = CadIr::empty();
    admitted
        .draft
        .commit(
            &mut ir,
            &mut cadmpeg_ir::Annotations::default(),
            &cadmpeg_core::decode::test_support::service_decode_context(),
        )
        .unwrap()
        .expect("commit fallback carriers");
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = cadmpeg_check::validate::validate_neutral(&ir).expect("validate fallback");
    assert!(report.is_ok(), "{report:?}");
}

#[test]
fn admit_brep_draft_falls_back_when_pcurve_misses_surface_vertex() {
    let (mut data, mut raw) = source_shaped_plane_brep();
    let shifted = append_line_payload(&mut data, [0.0, 5.0, 0.0], [1.0, 5.0, 0.0], 2);
    let line = crate::wire::Uuid::from_wire(crate::test_support::test_archive::LINE_CLASS);
    raw.c2[0] = Some(child(line, shifted));
    let brep =
        crate::brep::ValidatedRawBrep::try_new(raw).expect("validate mismatched pcurve Brep");
    let association = SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("rhino"),
        cadmpeg_core::text::NonBlankString::new("mismatched-pcurve-brep".to_string())
            .expect("nonempty source identity"),
    );
    let admitted = with_expand_bytes(&data, |expand| {
        let staged = stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "pcurve-miss",
            association: &association,
            display: &ObjectDisplay::default(),
            scale: MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
        .expect("stage mismatched pcurve Brep");
        super::super::admit_brep_draft(expand.ctx(), CadIr::empty().tolerances, staged)
            .expect("admit mismatched pcurve Brep")
    });
    assert_eq!(admitted.kind, BrepTransferKind::FreeCarrierFallback);
    assert!(admitted.draft.geometry().bodies.is_empty());
    assert!(!admitted.draft.geometry().curves.is_empty());
    assert!(!admitted.draft.geometry().surfaces.is_empty());
    assert!(
        admitted.warnings.iter().any(|warning| {
            warning.code == Some(crate::loss::RhinoLossCode::TopologyBrepFallback)
                && warning.message.contains(
                    "pcurve mapped through the face surface misses the edge's vertex positions",
                )
        }),
        "expected pcurve consistency fallback warning, got {:?}",
        admitted.warnings
    );
}
