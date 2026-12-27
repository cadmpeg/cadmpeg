// SPDX-License-Identifier: Apache-2.0

use super::super::write_at;
use super::assert_charged;
use crate::loss::IgesLossCode;
use crate::test_support::decode;
use crate::test_support::plan_at;
use crate::test_support::test_curves_and_surfaces::{composite_curve_with_join_gap, line_file};
use crate::writer::same_float;
use crate::IgesVersion;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_test_support::EditableDecodeResult;

fn reversed_composite_with_shared_vertex() -> EditableDecodeResult {
    let decoded = decode(composite_curve_with_join_gap(0.001_001));
    let mut decoded = EditableDecodeResult::from(decoded);
    {
        use cadmpeg_ir::{
            ids::{EdgeId, PointId, VertexId},
            topology::{Edge, EdgeCarrier, Point, Vertex},
        };
        let mut ir = decoded.ir_mut();
        let curve = ir
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == "iges:model:curve#D3")
            .unwrap();
        let curve_id = curve.id.clone();
        let range = curve.parameter_range.unwrap().endpoints();
        let positions = range.map(|parameter| {
            cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &curve.geometry,
                parameter,
            )
            .unwrap()
        });
        let vertices = ["start", "end"]
            .map(|suffix| VertexId::mint(format!("test:model:vertex#child-{suffix}")).unwrap());
        for (index, position) in positions.into_iter().enumerate() {
            let point = PointId::mint(format!("test:model:point#child-{index}")).unwrap();
            ir.geometry
                .points
                .push(Point::new(point.clone(), position, None));
            ir.geometry
                .vertices
                .push(Vertex::new(vertices[index].clone(), point));
        }
        let edge = EdgeId::mint("test:model:edge#child").unwrap();
        ir.geometry.shells[0].add_wire_edge(edge.clone());
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertices[0].clone(),
                vertices[1].clone(),
            )),
            ..Edge::new(edge, EdgeCarrier::new(Some(curve_id), Some(range)).unwrap())
        });
    }
    let second_start = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| {
            edge.curve()
                .is_some_and(|curve| curve.as_str() == "iges:model:curve#D3")
        })
        .expect("second Type 102 child edge")
        .ends
        .as_ref()
        .unwrap()
        .start
        .clone();
    {
        let mut ir = decoded.ir_mut();
        let composite = ir
            .geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id.as_str() == "iges:model:curve#D5")
            .expect("Type 102 composite curve");
        let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
            &mut composite.geometry
        else {
            panic!("expected retained Type 102 composite geometry");
        };
        segments[1].same_sense = false;
        let composite_edge = ir
            .geometry
            .edges
            .iter_mut()
            .find(|edge| {
                edge.curve()
                    .is_some_and(|curve| curve.as_str() == "iges:model:curve#D5")
            })
            .expect("Type 102 composite edge");
        let previous_end = composite_edge.ends.as_ref().unwrap().end.clone();
        composite_edge.ends.as_mut().unwrap().end = second_start;
        ir.geometry.shells[0].add_free_vertex(previous_end);
    }
    decoded
}

#[test]
fn encode_drops_a_reversed_composite_with_shared_wire_vertex() {
    let decoded = reversed_composite_with_shared_vertex();
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
    let plan = plan_at(IgesVersion::V5_0, decoded.ir(), None).unwrap();
    assert_charged(&plan, "iges/writer.body-omitted");
}

#[test]
fn encode_drops_the_wire_beside_an_orphan_vertex_and_names_the_vertex() {
    let mut decoded = reversed_composite_with_shared_vertex();
    decoded.ir_mut().geometry.shells[0]
        .members
        .retain(|member| !matches!(member, cadmpeg_ir::topology::ShellMember::FreeVertex { .. }));
    let plan = plan_at(IgesVersion::V5_0, decoded.ir(), None).unwrap();
    assert_charged(&plan, "iges/writer.body-omitted");
}

#[test]
fn encode_reverses_a_composite_constituent_as_a_directed_type_102_child() {
    let mut decoded = reversed_composite_with_shared_vertex();
    {
        let mut ir = decoded.ir_mut();
        let source = ir
            .geometry
            .edges
            .iter()
            .find(|edge| {
                edge.curve()
                    .is_some_and(|curve| curve.as_str() == "iges:model:curve#D5")
            })
            .expect("Type 102 composite edge")
            .ends
            .as_ref()
            .unwrap()
            .end
            .clone();
        let mut detached = ir
            .geometry
            .vertices
            .iter()
            .find(|vertex| vertex.id == source)
            .expect("composite end vertex")
            .clone();
        detached.id = "cadir:model:vertex#detached-composite-end"
            .try_into()
            .expect("vertex ID");
        let detached_id = detached.id.clone();
        ir.geometry.vertices.push(detached);
        ir.geometry
            .edges
            .iter_mut()
            .find(|edge| {
                edge.curve()
                    .is_some_and(|curve| curve.as_str() == "iges:model:curve#D5")
            })
            .expect("Type 102 composite edge")
            .ends
            .as_mut()
            .unwrap()
            .end = detached_id;
    }
    let (_, written) = write_at(decoded.ir(), IgesVersion::V5_0);
    let round_trip = decode(written);
    assert!(round_trip.ir().geometry.curves.iter().any(|curve| {
        matches!(curve.geometry.solved(), Some(SolvedCurveGeometry::Line(line_curve))
        if {
            let origin = line_curve.origin().get();
            let direction = *line_curve.direction().as_raw();
            same_float(origin.x, 2.0) && same_float(direction.x, -1.0)
        })
    }));
    let validation = cadmpeg_check::validate::validate_neutral(round_trip.ir())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn synthesized_wire_refuses_shared_vertex_identity() {
    let decoded = decode(line_file(0));
    let mut ir = decoded.ir().clone();
    let mut second = ir.geometry.edges[0].clone();
    second.id = "cadir:model:edge#parallel".try_into().expect("edge ID");
    ir.geometry.shells[0].add_wire_edge(second.id.clone());
    ir.geometry.edges.push(second);
    ir.geometry
        .edges
        .sort_by(|left, right| left.id.cmp(&right.id));
    let validation =
        cadmpeg_check::validate::validate_neutral(&ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
    assert_eq!(
        ir.geometry.edges[0].ends.as_ref().unwrap().start,
        ir.geometry.edges[1].ends.as_ref().unwrap().start
    );

    let error = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3)
        .err()
        .expect("shared wire vertex must be refused");
    assert!(
        error.records.contains(ir.geometry.bodies[0].id.as_str()),
        "{:?}",
        error.records
    );
    let error = error.error;
    assert!(matches!(error, cadmpeg_core::CodecError::NotImplemented(_)));
    assert!(error.to_string().contains("shared wire vertex"), "{error}");
}

#[test]
fn a_named_wire_body_is_written_as_its_curves() {
    let decoded = decode(line_file(0));
    let mut ir = decoded.ir().clone();
    ir.geometry.bodies[0].name = Some("Owned wire".into());
    let validation =
        cadmpeg_check::validate::validate_neutral(&ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);

    let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).expect("synthesis");
    for code in [
        IgesLossCode::WriterWireBodyUnjoined,
        IgesLossCode::WriterBodyNameNotRepresented,
    ] {
        assert_eq!(
            generated
                .losses
                .iter()
                .filter(|loss| loss.code == code.kind())
                .count(),
            1,
            "{:#?}",
            generated.losses
        );
    }
    let round_trip = decode(generated.bytes);
    assert_eq!(
        loose_segments(round_trip.ir()),
        [[[1.0, 2.0, 3.0], [4.0, 6.0, 3.0]]]
    );
}

#[test]
fn a_composite_edge_of_a_wire_body_is_written_once_with_its_constituents() {
    let decoded = decode(composite_curve_with_join_gap(0.001_001));
    let mut ir = decoded.ir().clone();
    let whole = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).expect("synthesis");
    assert_eq!(whole.counts.get("102_composite_curve"), Some(&1));
    // Constituents that no source entity marks as dependent, with ids that
    // sort before that of the composite.
    for curve in &mut ir.geometry.curves {
        curve.source_object = None;
    }
    ir.geometry.bodies[0].name = Some("Owned wire".into());
    for version in [IgesVersion::V4_0, IgesVersion::V5_3] {
        let generated = crate::writer::tests::synthesize(&ir, version).expect("synthesis");
        assert_eq!(generated.counts, whole.counts, "{version:?}");
    }
}

/// A wire body whose composite edge ends in the middle of its last
/// constituent, where another edge of the body trims that constituent. Returns
/// the start of the composite, that middle, and the end of the constituent.
fn composite_with_a_trimmed_constituent(
) -> (EditableDecodeResult, [cadmpeg_ir::units::FinitePoint3; 3]) {
    use cadmpeg_ir::topology::EdgeCarrier;

    let mut decoded = reversed_composite_with_shared_vertex();
    let positions = {
        let mut ir = decoded.ir_mut();
        let geometry = &mut ir.geometry;
        geometry.bodies[0].name = Some("Owned wire".into());
        let child = geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == "iges:model:curve#D3")
            .expect("the constituent");
        let [low, high] = child.parameter_range.expect("a range").endpoints();
        let half = low + (high - low) / 2.0;
        let [middle, end] = [half, high].map(|parameter| {
            cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &child.geometry,
                parameter,
            )
            .expect("a point of the line")
        });
        for curve in &mut geometry.curves {
            if let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
                &mut curve.geometry
            {
                segments[1].same_sense = true;
            }
        }
        // The edge on the constituent ends at its middle, and so does the
        // edge on the composite.
        let child_edge = geometry
            .edges
            .iter_mut()
            .find(|edge| edge.id.as_str() == "test:model:edge#child")
            .expect("the edge on the constituent");
        child_edge.carrier =
            EdgeCarrier::new(child_edge.curve().cloned(), Some([low, half])).expect("a carrier");
        let vertex = child_edge.ends.as_ref().expect("the ends").end.clone();
        let composite_edge = geometry
            .edges
            .iter_mut()
            .find(|edge| {
                edge.curve()
                    .is_some_and(|curve| curve.as_str() == "iges:model:curve#D5")
            })
            .expect("the edge on the composite");
        let range = composite_edge.param_range().map(|range| {
            let [first, last] = range.get();
            [first, last - (high - half)]
        });
        composite_edge.carrier =
            EdgeCarrier::new(composite_edge.curve().cloned(), range).expect("a carrier");
        let ends = composite_edge.ends.as_mut().expect("the ends");
        ends.end = vertex.clone();
        let start = ends.start.clone();
        let point = |vertex: &cadmpeg_ir::ids::VertexId| {
            let row = geometry.vertices.iter().find(|row| row.id == *vertex);
            row.expect("the vertex").point.clone()
        };
        let (start, moved) = (point(&start), point(&vertex));
        for row in &mut geometry.points {
            if row.id == moved {
                *row = cadmpeg_ir::topology::Point::new(moved.clone(), middle, None);
            }
        }
        let start = geometry.points.iter().find(|row| row.id == start);
        let start = start.expect("the point").position();
        [start, middle, end]
    };
    (decoded, positions)
}

fn near(left: [f64; 3], right: cadmpeg_ir::units::FinitePoint3) -> bool {
    let right = right.get();
    left.iter()
        .zip([right.x, right.y, right.z])
        .all(|(left, right)| (left - right).abs() <= 1.0e-9)
}

/// An edge of the body trims a constituent of the composite. The composite
/// keeps that trim, although the edge leaves with the body.
#[test]
fn a_composite_edge_of_a_wire_body_keeps_the_trim_of_its_constituent() {
    let (decoded, [start, middle, end]) = composite_with_a_trimmed_constituent();
    for version in [IgesVersion::V4_0, IgesVersion::V5_3] {
        let generated = crate::writer::tests::synthesize(decoded.ir(), version).expect("synthesis");
        assert_eq!(generated.counts.get("102_composite_curve"), Some(&1));
        let read = decode(generated.bytes);
        let segments = loose_segments(read.ir());
        assert!(
            segments
                .iter()
                .any(|[from, to]| near(*from, start) && near(*to, middle)),
            "{version:?} {segments:?}"
        );
        assert!(
            !segments.iter().flatten().any(|at| near(*at, end)),
            "{version:?} {segments:?}"
        );
    }
}

/// A free composite lists the same constituents. It keeps their own ranges, and
/// the composite edge of the body has copies.
#[test]
fn a_trimmed_constituent_stays_whole_for_a_free_composite() {
    let (mut decoded, [start, middle, end]) = composite_with_a_trimmed_constituent();
    {
        let mut ir = decoded.ir_mut();
        let composite = ir
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == "iges:model:curve#D5");
        let mut free = composite.expect("the composite").clone();
        free.id = cadmpeg_ir::ids::CurveId::mint("test:model:curve#free").expect("an id");
        free.source_object = None;
        free.parameter_range = None;
        ir.geometry.curves.push(free);
    }
    let generated =
        crate::writer::tests::synthesize(decoded.ir(), IgesVersion::V5_3).expect("synthesis");
    assert_eq!(generated.counts.get("102_composite_curve"), Some(&2));
    // Two for each composite, and the edge on the constituent.
    assert_eq!(generated.counts.get("110_line"), Some(&5));
    let segments = loose_segments(decode(generated.bytes).ir());
    for stop in [middle, end] {
        assert!(
            segments
                .iter()
                .any(|[from, to]| near(*from, start) && near(*to, stop)),
            "{segments:?}"
        );
    }
}

/// IGES 4.0 has no composite of one curve, so the constituent stands for the
/// free composite. It is whole, though the body uses only a part of it.
#[test]
fn a_trimmed_constituent_stays_whole_where_it_stands_for_its_free_composite() {
    let (mut decoded, [start, middle, end]) = composite_with_a_trimmed_constituent();
    {
        let mut ir = decoded.ir_mut();
        let geometry = &mut ir.geometry;
        let composite = geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == "iges:model:curve#D5");
        let mut free = composite.expect("the composite").clone();
        free.id = cadmpeg_ir::ids::CurveId::mint("test:model:curve#free").expect("an id");
        free.source_object = None;
        free.parameter_range = None;
        if let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
            &mut free.geometry
        {
            let shared = segments
                .iter()
                .find(|segment| segment.curve.as_str() == "iges:model:curve#D3")
                .expect("the shared constituent")
                .clone();
            *segments = vec![shared].try_into().expect("one segment");
        }
        geometry.curves.push(free);
        for curve in &mut geometry.curves {
            curve.source_object = None;
        }
    }
    let generated =
        crate::writer::tests::synthesize(decoded.ir(), IgesVersion::V4_0).expect("synthesis");
    assert!(!generated
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterFreeGeometryOmitted.kind()));
    let segments = loose_segments(decode(generated.bytes).ir());
    // The composite of the body, the edge on the constituent, and the whole
    // constituent, of which `middle` halves the length.
    assert_eq!(segments.len(), 3, "{segments:?}");
    let [middle_at, end_at] = [middle, end].map(|point| {
        let point = point.get();
        [point.x, point.y, point.z]
    });
    let first = std::array::from_fn(|axis| 2.0 * middle_at[axis] - end_at[axis]);
    let same = |left: [f64; 3], right: [f64; 3]| {
        left.iter()
            .zip(right)
            .all(|(left, right)| (left - right).abs() <= 1.0e-9)
    };
    assert!(
        segments
            .iter()
            .any(|[from, to]| near(*from, start) && near(*to, middle)),
        "{segments:?}"
    );
    for stop in [middle, end] {
        assert!(
            segments
                .iter()
                .any(|[from, to]| same(*from, first) && near(*to, stop)),
            "{segments:?}"
        );
    }
}

#[test]
fn a_constructed_curve_of_a_wire_body_is_written_in_its_solved_form_with_a_loss() {
    use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::ProceduralCurve;
    use cadmpeg_ir::math::{Point3, Vector3};

    let decoded = decode(line_file(0));
    let mut ir = decoded.ir().clone();
    ir.geometry.bodies[0].name = Some("Owned wire".into());
    let construction = cadmpeg_ir::ids::ProceduralCurveId::mint("test:model:construction#wire")
        .expect("valid identity");
    let id = ir.geometry.curves[0].id.clone();
    let helix = HelixCurveConstruction::try_new(
        [0.0, 1.0],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(6.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 6.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, 2.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        0.0,
        None,
    )
    .expect("a helix curve");
    ir.geometry
        .add_procedural_curve(
            &id,
            ProceduralCurve::new(construction, ProceduralCurveDefinition::Helix(helix)),
        )
        .expect("the construction defines the curve");

    let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).expect("synthesis");
    assert!(generated.losses.iter().any(|loss| {
        loss.code == IgesLossCode::ProceduralReduced.kind()
            && loss.message.contains("test:model:construction#wire")
    }));
    assert_eq!(
        loose_segments(decode(generated.bytes).ir()),
        [[[1.0, 2.0, 3.0], [4.0, 6.0, 3.0]]]
    );
}

#[test]
fn a_curve_that_a_construction_names_is_written_only_as_its_trimmed_copy() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};

    let decoded = decode(line_file(0));
    let mut ir = decoded.ir().clone();
    ir.geometry.bodies[0].name = Some("Owned wire".into());
    ir.geometry.curves[0].parameter_range = None;
    ir.geometry.curves[0].source_object = None;
    let directrix = ir.geometry.curves[0].id.clone();
    let up = Vector3::new(0.0, 0.0, 1.0);
    let plane = PlaneSurface::try_new(Point3::new(1.0, 2.0, 3.0), Vector3::new(0.8, -0.6, 0.0), up)
        .expect("a plane");
    let surface = SurfaceId::mint("test:model:surface#swept").expect("valid identity");
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
    ));
    let extrusion = ExtrusionSurfaceConstruction::try_new(directrix, None, up, None, None)
        .expect("an extrusion");
    ir.geometry
        .add_procedural_surface(
            &surface,
            ProceduralSurface::new(
                ProceduralSurfaceId::mint("test:model:procedural_surface#swept")
                    .expect("valid identity"),
                ProceduralSurfaceDefinition::Extrusion(extrusion),
                None,
            ),
        )
        .expect("the construction defines the surface");

    let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).expect("synthesis");
    let lines = generated
        .entities
        .iter()
        .filter(|entity| entity.type_code == 110)
        .map(|entity| entity.form)
        .collect::<Vec<_>>();
    assert_eq!(lines, [0], "{:?}", generated.counts);
}

#[test]
fn a_curve_that_a_free_edge_also_uses_is_written_beside_the_trimmed_copies() {
    let (mut ir, _) = cube_with_a_wire();
    let lines = |ir: &cadmpeg_ir::CadIr| {
        let generated = crate::writer::tests::synthesize(ir, IgesVersion::V5_3).expect("synthesis");
        generated.counts.get("110_line").copied().unwrap_or(0)
    };
    // The wire goes on a line of its own, which it takes over.
    let line = ir.geometry.edges[0].curve().expect("a curve").clone();
    let mut own = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == line)
        .expect("the line")
        .clone();
    own.id = cadmpeg_ir::ids::CurveId::mint("test:model:curve#wire").expect("an id");
    for edge in &mut ir.geometry.edges {
        if edge.id.as_str().starts_with("test:model:edge#wire-") && edge.curve().is_some() {
            edge.set_curve(Some(own.id.clone())).expect("a carrier");
        }
    }
    let mut free = ir.geometry.edges[0].clone();
    let own_id = own.id.clone();
    ir.geometry.curves.push(own);
    let alone = lines(&ir);
    // An edge of the free-geometry body of the decoder on the same line.
    free.id = cadmpeg_ir::ids::EdgeId::mint("test:model:edge#free").expect("an id");
    free.set_curve(Some(own_id)).expect("a carrier");
    let edge = free.id.clone();
    ir.geometry.edges.push(free);
    ir.geometry
        .push_wire_body(
            cadmpeg_ir::topology::wire_body::WireBodyIds {
                body: cadmpeg_ir::ids::BodyId::mint("iges:model:body#free-geometry")
                    .expect("an id"),
                region: cadmpeg_ir::ids::RegionId::mint("iges:model:region#free-geometry")
                    .expect("an id"),
                shell: cadmpeg_ir::ids::ShellId::mint("iges:model:shell#free-geometry")
                    .expect("an id"),
            },
            vec![edge],
            Vec::new(),
        )
        .expect("a wire body")
        .name = Some("IGES free geometry".into());
    assert_eq!(lines(&ir), alone + 1);
}

#[test]
fn free_geometry_body_with_cleared_name_charges_no_wire_loss() {
    let mut decoded =
        crate::test_support::decode(crate::test_support::test_curves_and_surfaces::line_file(0))
            .ir()
            .clone();
    let body = decoded
        .geometry
        .bodies
        .iter_mut()
        .find(|body| body.id.as_str() == "iges:model:body#free-geometry")
        .expect("decoder free-geometry body");
    body.name = None;
    let plan = crate::test_support::plan_at(crate::IgesVersion::V5_3, &decoded, None)
        .expect("encode with cleared free-geometry body name");
    assert!(
        !plan
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::IgesLossCode::WriterWireBodyUnjoined.kind()),
        "{:#?}",
        plan.report().losses
    );
}

/// The end positions of each edge that no face uses, in order.
fn loose_segments(ir: &cadmpeg_ir::CadIr) -> Vec<[[f64; 3]; 2]> {
    let used = ir
        .geometry
        .coedges
        .iter()
        .map(|coedge| &coedge.edge)
        .collect::<std::collections::BTreeSet<_>>();
    let position = |vertex: &cadmpeg_ir::ids::VertexId| {
        let vertex = ir.geometry.vertices.iter().find(|row| row.id == *vertex);
        let point = &vertex.expect("the vertex").point;
        let point = ir.geometry.points.iter().find(|row| row.id == *point);
        let position = point.expect("the point").position().get();
        [position.x, position.y, position.z]
    };
    let mut segments = ir
        .geometry
        .edges
        .iter()
        .filter(|edge| !used.contains(&edge.id))
        .map(|edge| {
            let ends = edge.ends.as_ref().expect("the ends");
            [position(&ends.start), position(&ends.end)]
        })
        .collect::<Vec<_>>();
    segments.sort_by(|left, right| left.partial_cmp(right).expect("finite positions"));
    segments
}

/// The unit cube with a wire body on the line of its first edge: one edge over
/// the first half of that line, one from there to twice its length, an edge
/// without a curve, and a free vertex at (7, 8, 9). Returns the positions at
/// parameters 0, 0.5, and 2.
fn cube_with_a_wire() -> (cadmpeg_ir::CadIr, [[f64; 3]; 3]) {
    use cadmpeg_ir::ids::{BodyId, EdgeId, PointId, RegionId, ShellId, VertexId};
    use cadmpeg_ir::topology::wire_body::WireBodyIds;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube builds");
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let curve = ir.geometry.edges[0].curve().expect("a curve").clone();
    let line = ir
        .geometry
        .curves
        .iter()
        .find(|row| row.id == curve)
        .expect("the line")
        .geometry
        .clone();
    let parameters = [0.0, 0.5, 2.0];
    let positions = parameters.map(|parameter| {
        cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &line,
            parameter,
        )
        .expect("a point of the line")
    });
    let vertices = positions
        .into_iter()
        .chain([
            cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(7.0, 8.0, 9.0))
                .expect("a finite point"),
        ])
        .enumerate()
        .map(|(ordinal, position)| {
            let point = PointId::mint(format!("test:model:point#wire-{ordinal}")).expect("an id");
            let vertex =
                VertexId::mint(format!("test:model:vertex#wire-{ordinal}")).expect("an id");
            ir.geometry
                .points
                .push(Point::new(point.clone(), position, None));
            ir.geometry
                .vertices
                .push(Vertex::new(vertex.clone(), point));
            vertex
        })
        .collect::<Vec<_>>();
    let mut edges = Vec::new();
    for (ordinal, (carrier, [start, end])) in [
        (Some([0.0, 0.5]), [0, 1]),
        (Some([0.5, 2.0]), [1, 2]),
        (None, [2, 0]),
    ]
    .into_iter()
    .enumerate()
    {
        let id = EdgeId::mint(format!("test:model:edge#wire-{ordinal}")).expect("an id");
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(
                vertices[start].clone(),
                vertices[end].clone(),
            )),
            ..Edge::new(
                id.clone(),
                EdgeCarrier::new(carrier.map(|_| curve.clone()), carrier).expect("a carrier"),
            )
        });
        edges.push(id);
    }
    ir.geometry
        .push_wire_body(
            WireBodyIds {
                body: BodyId::mint("test:model:body#wire").expect("an id"),
                region: RegionId::mint("test:model:region#wire").expect("an id"),
                shell: ShellId::mint("test:model:shell#wire").expect("an id"),
            },
            edges,
            vec![vertices[3].clone()],
        )
        .expect("a wire body");
    (
        ir,
        positions.map(|point| {
            let point = point.get();
            [point.x, point.y, point.z]
        }),
    )
}

#[test]
fn a_wire_body_beside_a_solid_is_written_as_trimmed_curves_in_its_place() {
    let (mut ir, [start, middle, end]) = cube_with_a_wire();
    for shift in [0.0, 5.0] {
        ir.geometry
            .bodies
            .last_mut()
            .expect("the wire body")
            .transform = (shift != 0.0)
            .then(|| {
                cadmpeg_ir::transform::Transform::affine([
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, shift],
                ])
            })
            .flatten();
        let moved = |[x, y, z]: [f64; 3]| [x, y, z + shift];
        let mut expected = [[start, middle], [middle, end]].map(|segment| segment.map(moved));
        expected.sort_by(|left, right| left.partial_cmp(right).expect("finite positions"));
        for version in [IgesVersion::V5_0, IgesVersion::V5_3] {
            let plan = plan_at(version, &ir, None).unwrap();
            assert_charged(&plan, "iges/writer.wire-body-unjoined");
            assert_charged(&plan, "iges/writer.free-geometry-omitted");
            let mut bytes = Vec::new();
            plan.write_to(&mut bytes).expect("the file is written");
            let read = decode(bytes);
            assert_eq!(read.ir().geometry.faces.len(), 6);
            let segments = loose_segments(read.ir());
            assert_eq!(segments.len(), 2, "{version:?} {segments:?}");
            for (written, stated) in segments.iter().flatten().zip(expected.iter().flatten()) {
                for (written, stated) in written.iter().zip(stated) {
                    assert!((written - stated).abs() <= 1.0e-9, "{segments:?}");
                }
            }
            let corner = moved([7.0, 8.0, 9.0]);
            assert!(read.ir().geometry.points.iter().any(|point| {
                let point = point.position().get();
                [point.x, point.y, point.z] == corner
            }));
        }
    }
}

#[test]
fn synthesized_wire_reports_missing_edge_as_malformed() {
    let decoded = decode(line_file(0));
    let mut ir = decoded.ir().clone();
    ir.geometry.edges.clear();
    let error = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3)
        .err()
        .expect("missing edge must be refused");
    assert!(
        error.records.contains(ir.geometry.bodies[0].id.as_str()),
        "{:?}",
        error.records
    );
    let error = error.error;
    assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
    assert!(error.to_string().contains("missing edge"), "{error}");
}

#[test]
fn synthesized_free_geometry_reports_unowned_body_presentation() {
    let decoded = decode(line_file(0));
    let mut ir = decoded.ir().clone();
    ir.geometry.bodies[0].color = cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0);
    ir.geometry.bodies[0].visible = Some(false);
    let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).expect("synthesis");
    assert!(generated.losses.iter().any(|loss| {
        loss.code == IgesLossCode::WriterBodyColorNotRepresented.kind()
            && loss.message.contains("no owning Directory Entry")
    }));
    assert!(generated.losses.iter().any(|loss| {
        loss.code == IgesLossCode::WriterBodyVisibilityNotRepresented.kind()
            && loss.message.contains("no owning Directory Entry")
    }));
    let round_trip = decode(generated.bytes);
    assert_eq!(round_trip.ir().geometry.bodies[0].color, None);
    assert_eq!(round_trip.ir().geometry.bodies[0].visible, None);
}
