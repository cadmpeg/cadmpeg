// SPDX-License-Identifier: Apache-2.0
//! Source-less generation writes what it can encode and charges a loss naming
//! each item it drops or degrades.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::topology::{EdgeCarrier, ShellMember};

use crate::loss::F3dLossCode;
use crate::test_support::assert_written_with_loss;
use crate::test_support::native_fixture::{decode_full, f3d_native, f3d_native_mut};
use crate::test_support::round_trip::write_reported;
use crate::test_support::smbh_geometry_fixture::{
    synthetic_geometry_smbh, synthetic_two_body_smbh, synthetic_wire_body_smbh,
};
use crate::test_support::smbh_pcurves_fixture::synthetic_geometry_with_pcurve_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh;

fn source_less(smbh: &[u8]) -> CadIr {
    let decoded = decode_full(&f3d_with_smbh(smbh));
    let (mut ir, _, _) = decoded.into_parts();
    ir.source = None;
    ir
}

fn write(ir: &CadIr) -> (ExportReport, CadIr) {
    let (report, bytes) = write_reported(ir, "the writer writes what it can encode");
    let decoded = decode_full(&bytes);
    crate::test_support::assert_decodes_back(&report, decoded.report());
    (report, decoded.into_parts().0)
}

fn charges(report: &ExportReport, code: &str) -> bool {
    report
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == code)
}

#[test]
fn a_document_with_no_geometry_writes_an_empty_design() {
    let (report, decoded) = write(&CadIr::empty());
    assert!(
        charges(&report, "export/output.empty"),
        "{:#?}",
        report.losses
    );
    assert!(decoded.geometry.bodies.is_empty());
    assert!(decoded.geometry.faces.is_empty());
}

#[test]
fn a_body_that_cannot_be_written_is_dropped_with_the_native_records_naming_it() {
    let mut ir = source_less(&synthetic_geometry_smbh());
    assert!(ir.native.namespace_any("f3d").is_some());
    let body = ir.geometry.bodies[0].id.to_string();
    ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Solid;
    let report = assert_written_with_loss(
        &ir,
        None,
        &F3dLossCode::WriterBodyOmitted.kind().to_string(),
        &body,
    );
    assert!(
        report.losses.iter().any(|loss| {
            loss.code.to_string() == "export/native.records-omitted"
                && loss
                    .message
                    .contains("name topology or geometry the write omits")
        }),
        "{:#?}",
        report.losses
    );
    assert!(
        charges(&report, "export/output.empty"),
        "{:#?}",
        report.losses
    );
}

fn wire_with_vertex_free_edge(curve: SolvedCurveGeometry) -> (CadIr, String) {
    let mut ir = source_less(&synthetic_wire_body_smbh());
    ir.native = cadmpeg_ir::native::Native::default();
    let curve_id = CurveId::mint("generated:test:vertex-free-curve#0").expect("identity grammar");
    ir.geometry
        .curves
        .push(Curve::new(curve_id.clone(), CurveGeometry::Solved(curve)));
    let edge = &mut ir.geometry.edges[0];
    edge.carrier = EdgeCarrier::new(Some(curve_id), None).expect("a curve without a range");
    edge.ends = None;
    let id = edge.id.to_string();
    let used = ir
        .geometry
        .edges
        .iter()
        .flat_map(|edge| edge.vertices().cloned().collect::<Vec<_>>())
        .chain(
            ir.geometry
                .shells
                .iter()
                .flat_map(|shell| shell.free_vertices().cloned().collect::<Vec<_>>()),
        )
        .collect::<std::collections::HashSet<_>>();
    ir.geometry
        .vertices
        .retain(|vertex| used.contains(&vertex.id));
    let points = ir
        .geometry
        .vertices
        .iter()
        .map(|vertex| vertex.point.clone())
        .collect::<std::collections::HashSet<_>>();
    ir.geometry
        .points
        .retain(|point| points.contains(&point.id));
    let curves = ir
        .geometry
        .edges
        .iter()
        .filter_map(|edge| edge.curve().cloned())
        .collect::<std::collections::HashSet<_>>();
    ir.geometry
        .curves
        .retain(|curve| curves.contains(&curve.id));
    (ir, id)
}

#[test]
fn a_vertex_free_edge_on_a_closed_curve_is_written_with_one_vertex_at_its_start() {
    let circle = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
    )
    .expect("circle");
    let (ir, _) = wire_with_vertex_free_edge(SolvedCurveGeometry::Circle(circle));
    let edges = ir.geometry.edges.len();
    let (report, decoded) = write(&ir);
    assert!(report.losses.is_empty(), "{:#?}", report.losses);
    assert_eq!(decoded.geometry.edges.len(), edges);
    let closed = decoded
        .geometry
        .edges
        .iter()
        .find(|edge| edge.start().is_some() && edge.start() == edge.end())
        .expect("the closed edge has one vertex at both ends");
    let vertex = decoded
        .geometry
        .vertices
        .iter()
        .find(|vertex| Some(&vertex.id) == closed.start())
        .expect("the vertex is written");
    let position = decoded
        .geometry
        .points
        .iter()
        .find(|point| point.id == vertex.point)
        .expect("the vertex has a point")
        .position()
        .get();
    assert!(
        (position.x - 5.0).abs() < 1e-9 && position.y.abs() < 1e-9,
        "{position:?}"
    );
}

#[test]
fn a_vertex_free_edge_whose_ends_meet_within_the_allowance_is_written() {
    for (gap, tolerance, written) in [
        (0.005, None, true),
        (0.02, None, false),
        (0.02, Some(0.05), true),
    ] {
        let circle = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            5.0,
        )
        .expect("circle");
        let (mut ir, _) = wire_with_vertex_free_edge(SolvedCurveGeometry::Circle(circle));
        let edge = &mut ir.geometry.edges[0];
        let curve = edge.curve().cloned();
        let range = [0.0, std::f64::consts::TAU - gap / 5.0];
        edge.carrier = EdgeCarrier::new(curve, Some(range)).expect("a stated range");
        edge.tolerance = tolerance.and_then(cadmpeg_ir::scalar::PositiveLength::new);
        let edges = ir.geometry.edges.len();
        let (report, decoded) = write(&ir);
        assert_eq!(
            decoded.geometry.edges.len(),
            if written { edges } else { edges - 1 },
            "{gap} {tolerance:?}: {:#?}",
            report.losses
        );
    }
}

#[test]
fn a_vertex_free_edge_on_an_open_curve_is_omitted_with_a_loss() {
    let line = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("line");
    let (ir, edge) = wire_with_vertex_free_edge(SolvedCurveGeometry::Line(line));
    assert!(ir.geometry.shells.iter().any(|shell| shell
        .members
        .iter()
        .any(|member| matches!(member, ShellMember::WireEdge { id } if id.as_str() == edge))));
    let edges = ir.geometry.edges.len();
    assert_written_with_loss(
        &ir,
        None,
        &F3dLossCode::WriterGeometryOmitted.kind().to_string(),
        &edge,
    );
    let (_, decoded) = write(&ir);
    assert_eq!(decoded.geometry.edges.len(), edges - 1);
}

#[test]
fn a_pcurve_with_no_native_form_is_omitted_and_the_face_written() {
    let mut ir = source_less(&synthetic_geometry_with_pcurve_smbh());
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| !coedge.pcurves.is_empty())
        .expect("the fixture holds a coedge pcurve");
    let duplicate = coedge.pcurves[0].clone();
    coedge.pcurves.push(duplicate);
    let pcurve = coedge.pcurves[0].pcurve.to_string();
    let faces = ir.geometry.faces.len();
    assert_written_with_loss(
        &ir,
        None,
        &F3dLossCode::WriterPcurveOmitted.kind().to_string(),
        &pcurve,
    );
    let (_, decoded) = write(&ir);
    assert_eq!(decoded.geometry.faces.len(), faces);
    assert!(decoded.geometry.pcurves.is_empty());
}

#[test]
fn a_document_asset_is_dropped_by_name() {
    let mut ir = CadIr::empty();
    ir.model.assets.push(
        cadmpeg_ir::assets::Asset::try_new(
            cadmpeg_ir::assets::AssetId::mint("generated:test:asset#0").expect("identity grammar"),
            Some("decal.png".into()),
            None,
            cadmpeg_ir::assets::AssetContent::External {
                uri: cadmpeg_core::text::NonBlankString::new("decal.png").expect("nonblank"),
            },
            None,
        )
        .expect("asset"),
    );
    assert_written_with_loss(
        &ir,
        None,
        &F3dLossCode::WriterAssetOmitted.kind().to_string(),
        "generated:test:asset#0",
    );
}

#[test]
fn a_pole_loop_is_dropped_and_its_face_written() {
    use cadmpeg_ir::topology::{FaceLoops, Loop, LoopBoundary, PcurveUse, Point, Vertex};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
    let face = ir.geometry.faces[0].id.clone();
    let point = cadmpeg_ir::ids::PointId::mint("generated:test:pole-point#0").expect("identity");
    let vertex = cadmpeg_ir::ids::VertexId::mint("generated:test:pole#0").expect("identity");
    let pole = cadmpeg_ir::ids::LoopId::mint("generated:test:pole-loop#0").expect("identity");
    let pcurve = source_less(&synthetic_geometry_with_pcurve_smbh())
        .geometry
        .pcurves
        .remove(0);
    let pcurve_use = PcurveUse::new(pcurve.id.clone());
    ir.geometry.pcurves.push(pcurve);
    ir.geometry.points.push(Point::new(
        point.clone(),
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.5, 0.5, 0.0)).expect("finite"),
        None,
    ));
    ir.geometry
        .vertices
        .push(Vertex::new(vertex.clone(), point));
    ir.geometry.loops.push(Loop {
        id: pole.clone(),
        face: face.clone(),
        boundary: LoopBoundary::Vertex {
            vertex,
            pcurves: vec![pcurve_use],
        },
    });
    match &mut ir.geometry.faces[0].loops {
        FaceLoops::Unspecified { loops } | FaceLoops::PartialUnspecified { loops } => {
            loops.push(pole.clone());
        }
        FaceLoops::Classified { inner, .. } | FaceLoops::PartialClassified { inner, .. } => {
            inner.push(pole.clone());
        }
    }
    let faces = ir.geometry.faces.len();
    assert_written_with_loss(
        &ir,
        None,
        &F3dLossCode::WriterGeometryOmitted.kind().to_string(),
        pole.as_str(),
    );
    let (report, decoded) = write(&ir);
    assert!(
        report
            .losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::WriterBodyOmitted.kind()),
        "{:#?}",
        report.losses
    );
    assert!(
        !charges(
            &report,
            &F3dLossCode::WriterPcurveOmitted.kind().to_string()
        ),
        "{:#?}",
        report.losses
    );
    assert_eq!(decoded.geometry.faces.len(), faces);
}

#[test]
fn a_wire_body_is_written_whatever_the_order_of_its_edge_table() {
    let mut ir = source_less(&synthetic_wire_body_smbh());
    ir.native = cadmpeg_ir::native::Native::default();
    let mut second = ir.geometry.edges[0].clone();
    second.id = cadmpeg_ir::ids::EdgeId::mint("generated:test:edge#1").expect("identity");
    ir.geometry.shells[0].add_wire_edge(second.id.clone());
    ir.geometry.edges.insert(0, second);
    let (report, decoded) = write(&ir);
    assert!(report.losses.is_empty(), "{:#?}", report.losses);
    assert_eq!(decoded.geometry.bodies.len(), 1);
    assert_eq!(decoded.geometry.shells[0].wire_edges().count(), 2);
}

#[test]
fn an_open_edge_with_no_stated_range_is_written_between_its_vertices() {
    let mut ir = source_less(&synthetic_wire_body_smbh());
    ir.native = cadmpeg_ir::native::Native::default();
    let stated = ir
        .geometry
        .edges
        .iter()
        .map(|edge| {
            (
                edge.id.to_string(),
                edge.param_range()
                    .map(cadmpeg_ir::scalar::FiniteVector::get),
            )
        })
        .collect::<Vec<_>>();
    assert!(stated.iter().all(|(_, range)| range.is_some()));
    for edge in &mut ir.geometry.edges {
        edge.carrier =
            EdgeCarrier::new(edge.curve().cloned(), None).expect("a curve without a range");
    }
    let (report, decoded) = write(&ir);
    assert!(report.losses.is_empty(), "{:#?}", report.losses);
    for ((_, expected), edge) in stated.iter().zip(&decoded.geometry.edges) {
        let [low, high] = expected.expect("stated");
        let [written_low, written_high] = edge.param_range().expect("written").get();
        assert!(
            (low - written_low).abs() < 1e-9 && (high - written_high).abs() < 1e-9,
            "{expected:?} != {:?}",
            [written_low, written_high]
        );
    }
}

#[test]
fn an_open_edge_whose_vertex_misses_its_spline_is_written_with_record_invalid() {
    let mut ir = source_less(&synthetic_wire_body_smbh());
    ir.native = cadmpeg_ir::native::Native::default();
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| {
            edge.ends
                .as_ref()
                .is_some_and(|ends| ends.start != ends.end)
        })
        .expect("the fixture holds an open edge");
    edge.carrier = EdgeCarrier::new(edge.curve().cloned(), None).expect("a curve without a range");
    let id = edge.id.to_string();
    let curve = edge.curve().cloned().expect("an edge on a curve");
    let start = edge.ends.as_ref().expect("an open edge").start.clone();
    let end = edge.ends.as_ref().expect("an open edge").end.clone();
    let start_point = ir
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id == start)
        .expect("the start vertex")
        .point
        .clone();
    let from = ir
        .geometry
        .points
        .iter()
        .find(|row| row.id == start_point)
        .expect("the start point")
        .position()
        .get();
    let point = ir
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id == end)
        .expect("the end vertex")
        .point
        .clone();
    let row = ir
        .geometry
        .points
        .iter_mut()
        .find(|row| row.id == point)
        .expect("the end point");
    let position = row.position().get();
    *row = cadmpeg_ir::topology::Point::new(
        point,
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(
            position.x,
            position.y + 1.0,
            position.z,
        ))
        .expect("finite"),
        None,
    );
    ir.geometry
        .curves
        .iter_mut()
        .find(|row| row.id == curve)
        .expect("the edge curve")
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![from, position],
            None,
            false,
        )
        .expect("a straight spline"),
    ));
    assert_written_with_loss(&ir, None, "export/record.invalid", &id);
}

#[test]
fn geometry_of_a_design_with_no_body_is_named_as_not_written() {
    let mut ir = CadIr::empty();
    let line = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("line");
    ir.geometry.curves.push(Curve::new(
        CurveId::mint("generated:test:loose-line#0").expect("identity grammar"),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
    ));
    let report = assert_written_with_loss(
        &ir,
        None,
        &F3dLossCode::WriterGeometryOmitted.kind().to_string(),
        "generated:test:loose-line#0",
    );
    assert!(
        charges(&report, "export/output.empty"),
        "{:#?}",
        report.losses
    );
}

#[test]
fn a_body_without_a_retained_key_takes_a_key_no_other_body_holds() {
    let mut ir = source_less(&synthetic_two_body_smbh([7, 1]));
    let first = ir.geometry.bodies[0].id.to_string();
    {
        let mut native = f3d_native_mut(&mut ir);
        assert_eq!(native.body_native_keys.len(), 2);
        native
            .body_native_keys
            .retain(|key| key.body.as_str() != first);
    }
    let (_, decoded) = write(&ir);
    let keys = f3d_native(&decoded)
        .body_native_keys
        .iter()
        .map(|key| key.asm_body_key)
        .collect::<Vec<_>>();
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert_ne!(keys[0], keys[1], "{keys:?}");
    assert!(
        keys.contains(&Some(1)),
        "the retained key is kept: {keys:?}"
    );
}

fn cube_with_unknown_surfaces(kept: &[&str]) -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
    let replaced = ir
        .geometry
        .faces
        .iter()
        .filter(|face| {
            !face
                .name
                .as_deref()
                .is_some_and(|name| kept.contains(&name))
        })
        .map(|face| face.surface.clone())
        .collect::<Vec<_>>();
    assert_eq!(replaced.len(), 6 - kept.len());
    for surface in replaced {
        let row = ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|row| row.id == surface)
            .expect("the face's surface");
        row.geometry = cadmpeg_ir::geometry::SurfaceGeometry::Solved(
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { record: None },
        );
    }
    ir
}

fn cube_with_cacheless_blend(face: usize) -> CadIr {
    use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
    use cadmpeg_ir::geometry::{ProceduralSurface, SurfaceGeometry};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
    let construction =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint("generated:test:blend#0").expect("identity");
    let supports = [2, 3].map(|support| {
        Some(BlendSupport {
            surface: ir.geometry.faces[support].surface.clone(),
            reversed: false,
        })
    });
    let payload = BlendSurfacePayload::try_new(
        supports,
        None,
        BlendRadiusLaw::constant(1.0).expect("finite radius"),
        BlendCrossSection::Circular,
        None,
    )
    .expect("a cacheless rolling-ball blend");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Blend(payload),
        None,
    ));
    let surface = ir.geometry.faces[face].surface.clone();
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|row| row.id == surface)
        .expect("the face's surface")
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    ir
}

fn assert_valid(ir: &CadIr) {
    let validation =
        cadmpeg_check::validate::validate_neutral(ir).expect("validate the neutral model");
    assert!(
        validation.is_ok(),
        "validation findings: {:#?}",
        validation.findings
    );
}

#[test]
fn a_face_on_a_carrier_with_no_form_is_dropped_and_the_body_written_as_a_sheet() {
    let ir = cube_with_cacheless_blend(0);
    let face = ir.geometry.faces[0].id.to_string();
    let surface = ir.geometry.faces[0].surface.to_string();
    let report = assert_written_with_loss(
        &ir,
        None,
        &F3dLossCode::WriterFaceOmitted.kind().to_string(),
        &format!("face {face} (surface {surface})"),
    );
    assert!(
        !charges(&report, &F3dLossCode::WriterBodyOmitted.kind().to_string()),
        "{:#?}",
        report.losses
    );
    let (_, decoded) = write(&ir);
    assert_eq!(decoded.geometry.bodies.len(), 1);
    assert_eq!(
        decoded.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Sheet
    );
    assert_eq!(decoded.geometry.faces.len(), 5);
    assert_valid(&decoded);
}

#[test]
fn a_face_on_an_edge_with_no_curve_form_is_dropped() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
    let edge = ir.geometry.edges[0].id.clone();
    let curve = ir.geometry.edges[0]
        .curve()
        .cloned()
        .expect("a cube edge curve");
    ir.geometry
        .curves
        .iter_mut()
        .find(|row| row.id == curve)
        .expect("the edge's curve")
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
    let users = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.edge == edge)
        .filter_map(|coedge| {
            ir.geometry
                .loops
                .iter()
                .find(|row| row.id == coedge.owner_loop)
        })
        .map(|row| row.face.to_string())
        .collect::<Vec<_>>();
    assert_eq!(users.len(), 2);
    let report = assert_written_with_loss(
        &ir,
        None,
        &F3dLossCode::WriterFaceOmitted.kind().to_string(),
        &format!("edge {edge} on curve {curve}"),
    );
    for face in &users {
        assert!(
            report
                .losses
                .iter()
                .any(|loss| loss.message.contains(&format!("face {face} (edge"))),
            "{:#?}",
            report.losses
        );
    }
    let (_, decoded) = write(&ir);
    assert_eq!(decoded.geometry.faces.len(), 4);
    assert_eq!(
        decoded.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Sheet
    );
}

#[test]
fn the_faces_on_an_offset_curve_without_a_solved_form_are_written() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
    let curve = cadmpeg_test_support::cacheless::state_first_edge_as_an_offset(&mut ir);
    let report = assert_written_with_loss(
        &ir,
        None,
        &F3dLossCode::WriterEdgeCurvesFitted.kind().to_string(),
        curve.as_str(),
    );
    assert!(
        !charges(&report, &F3dLossCode::WriterFaceOmitted.kind().to_string()),
        "{:#?}",
        report.losses
    );
    let (_, decoded) = write(&ir);
    assert_eq!(decoded.geometry.faces.len(), 6);
    assert_eq!(
        decoded.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Solid
    );
    assert_valid(&decoded);
}

#[test]
fn faces_left_apart_are_written_in_separate_shells() {
    let ir = cube_with_unknown_surfaces(&["top face", "bottom face"]);
    let (report, decoded) = write(&ir);
    assert!(
        charges(&report, &F3dLossCode::WriterFaceOmitted.kind().to_string()),
        "{:#?}",
        report.losses
    );
    assert_eq!(decoded.geometry.faces.len(), 2);
    assert_eq!(decoded.geometry.shells.len(), 2);
    assert_eq!(decoded.geometry.regions.len(), 1);
    assert_eq!(decoded.geometry.regions[0].stated_shells().count(), 2);
    for shell in &decoded.geometry.shells {
        assert_eq!(
            decoded
                .geometry
                .faces
                .iter()
                .filter(|face| face.shell == shell.id)
                .count(),
            1
        );
    }
    let validation =
        cadmpeg_check::validate::validate_neutral(&decoded).expect("validate the neutral model");
    assert!(
        !validation.findings.iter().any(|finding| finding.check
            == cadmpeg_ir::report::check::Check::ShellTopology
            && finding.severity == cadmpeg_ir::report::Severity::Error),
        "{:#?}",
        validation.findings
    );
}

#[test]
fn a_carrier_whose_encoding_fails_still_drops_its_body() {
    let mut ir = cube_with_cacheless_blend(0);
    let duplicate = ir.geometry.procedural_surfaces[0].clone();
    ir.geometry.procedural_surfaces.push(duplicate);
    let report = assert_written_with_loss(
        &ir,
        None,
        &F3dLossCode::WriterBodyOmitted.kind().to_string(),
        "multiple procedural constructions",
    );
    assert!(
        !charges(&report, &F3dLossCode::WriterFaceOmitted.kind().to_string()),
        "{:#?}",
        report.losses
    );
}

#[test]
fn bounded_hyperbola_edge_keeps_its_faces() {
    use cadmpeg_ir::geometry::analytic::HyperbolaCurve;
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
    let edge = &mut ir.geometry.edges[0];
    let curve = edge.curve().cloned().expect("a cube edge curve");
    edge.carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(Some(curve.clone()), Some([0.0, 1.0])).unwrap();
    ir.geometry
        .curves
        .iter_mut()
        .find(|row| row.id == curve)
        .expect("the edge's curve")
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
        HyperbolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
            1.0,
        )
        .unwrap(),
    ));
    let (_, decoded) = write(&ir);
    assert_eq!(decoded.geometry.faces.len(), 6);
}

#[test]
fn cacheless_intersection_curve_is_fitted_and_keeps_its_faces() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::geometry::{ProceduralCurve, SolvedSurfaceGeometry};
    use cadmpeg_ir::math::Point2;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
    let edge = ir.geometry.edges[0].clone();
    let curve_id = edge.curve().cloned().expect("a cube edge curve");
    let ends = edge.ends.clone().expect("cube edge ends");
    let face_surface = ir
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.edge == edge.id)
        .and_then(|coedge| {
            ir.geometry
                .loops
                .iter()
                .find(|lp| lp.id == coedge.owner_loop)
                .and_then(|lp| ir.geometry.faces.iter().find(|face| face.id == lp.face))
        })
        .map(|face| face.surface.clone())
        .expect("adjacent face surface");
    let Some(SolvedSurfaceGeometry::Plane(plane)) = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face_surface)
        .and_then(|surface| surface.geometry.solved())
    else {
        panic!("cube face should be a plane");
    };
    let origin = plane.origin().get();
    let normal = *plane.frame().axis().as_raw();
    let u_axis = *plane.frame().reference().as_raw();
    let v_axis = normal.cross(u_axis);
    let vertex_uv = |vertex_id: &cadmpeg_ir::ids::VertexId| {
        let p = ir
            .geometry
            .vertices
            .iter()
            .find(|v| &v.id == vertex_id)
            .and_then(|v| ir.geometry.points.iter().find(|pt| pt.id == v.point))
            .expect("vertex point")
            .position()
            .get();
        let d = Vector3::new(p.x - origin.x, p.y - origin.y, p.z - origin.z);
        Point2::new(d.dot(u_axis), d.dot(v_axis))
    };
    let uv0 = vertex_uv(&ends.start);
    let uv1 = vertex_uv(&ends.end);
    let range = edge.param_range().expect("cube edge range").get();
    let span = range[1] - range[0];
    let line_pcurve = LinePcurve::try_new(
        Point2::new(
            uv0.u - (uv1.u - uv0.u) * range[0] / span,
            uv0.v - (uv1.v - uv0.v) * range[0] / span,
        ),
        Point2::new((uv1.u - uv0.u) / span, (uv1.v - uv0.v) / span),
    )
    .expect("line pcurve along edge");
    let construction =
        cadmpeg_ir::ids::ProceduralCurveId::mint("generated:test:intersection#0").unwrap();
    let context = IntcurveSupportContext::without_discontinuities(
        [
            IntcurveSupportSide {
                surface: Some(face_surface),
                pcurve: Some(SupportPcurve {
                    geometry: PcurveGeometry::Line(line_pcurve),
                    parameter_range: None,
                }),
                ..IntcurveSupportSide::new()
            },
            IntcurveSupportSide::new(),
        ],
        range,
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },
            fit_tolerance: None,
        },
    ));
    ir.geometry
        .curves
        .iter_mut()
        .find(|row| row.id == curve_id)
        .unwrap()
        .geometry = CurveGeometry::Procedural {
        construction,
        cache: None,
    };
    let (report, decoded) = write(&ir);
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == F3dLossCode::WriterEdgeCurvesFitted.kind()
                && loss
                    .message
                    .contains("fitted to it within the model tolerance")
        }),
        "{:#?}",
        report.losses
    );
    assert_eq!(decoded.geometry.faces.len(), 6);
    assert_eq!(decoded.geometry.bodies.len(), 1);
    assert_eq!(
        decoded.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Solid
    );
}

mod edge_ranges;
mod native_records;
mod per_record;
mod placed_carriers;
mod swept;
