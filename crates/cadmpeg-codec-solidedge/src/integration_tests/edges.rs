// SPDX-License-Identifier: Apache-2.0

use cadmpeg_parasolid::records::node_type;

use crate::test_support;

use super::{
    assert_geometry_valid, charged, decode_partition, first_field_range, EPS_RING_VERTEX_MM,
};

const EPS_ISOLINE_POLE_MM: f64 = 1.0e-9;

#[test]
fn a_loop_with_an_unresolved_edge_is_undecoded_after_an_early_stop() {
    let mut partition = test_support::cube_partition();
    let range = first_field_range(&partition, node_type::FIN, "edge");
    partition[range].copy_from_slice(&4000u16.to_be_bytes());
    let mut stopped = partition.clone();
    stopped.truncate(stopped.len() - 4);
    for (stream, expected) in [
        (
            partition,
            cadmpeg_ir::unknown::part::record_unreadable_kind(),
        ),
        (stopped, cadmpeg_ir::unknown::part::record_undecoded_kind()),
    ] {
        let result = decode_partition(stream);
        let loops: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.message
                    .contains("a loop does not read: unresolved edge")
            })
            .collect();
        assert!(!loops.is_empty(), "{:?}", result.report().losses);
        assert!(loops.iter().all(|loss| loss.code == expected), "{loops:?}");
    }
}

#[test]
fn carrier_reference_order_preserves_a_closed_cube() {
    let bytes = test_support::with_partitions(&[test_support::cube_partition()]);
    let result = test_support::decode(bytes);
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.vertices.len(), 8);
    assert_eq!(ir.geometry.coedges.len(), 24);
    assert_geometry_valid(ir);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code)));
}

#[test]
fn vertexless_ring_edge_is_bounded_by_one_vertex_on_its_carrier() {
    let bytes = test_support::with_partitions(&[test_support::disc_partition()]);
    let result = test_support::decode(bytes);
    let ir = result.ir();
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.edges.len(), 1);
    assert_eq!(ir.geometry.vertices.len(), 1);
    assert_eq!(ir.geometry.points.len(), 1);
    let ends = ir.geometry.edges[0].ends.as_ref().expect("bounded ring");
    assert_eq!(ends.start, ends.end);
    assert_eq!(ends.start, ir.geometry.vertices[0].id);
    let position = ir.geometry.points[0].position().get();
    let radius_mm = 5.0;
    let distance = (position.x * position.x + position.y * position.y).sqrt();
    assert!((distance - radius_mm).abs() < EPS_RING_VERTEX_MM);
    assert!(position.z.abs() < EPS_RING_VERTEX_MM);
    let range = ir.geometry.edges[0]
        .carrier
        .param_range()
        .expect("ring range")
        .get();
    assert!((range[1] - range[0] - std::f64::consts::TAU).abs() < EPS_RING_VERTEX_MM);
    assert_geometry_valid(ir);
}

fn loss_count(
    result: &cadmpeg_ir::codec::DecodeResult,
    code: crate::loss::SolidEdgeLossCode,
) -> usize {
    let code = code.note("").code;
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .count()
}

#[test]
fn a_support_isoline_that_misses_the_vertices_is_the_fallback_carrier() {
    use crate::loss::SolidEdgeLossCode as Code;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let result = decode_partition(test_support::nurbs_isoline_intersection_partition(true));
    let ir = result.ir();
    assert!(ir.geometry.curves.iter().all(|curve| !matches!(
        curve.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
    )));
    let nurbs: Vec<_> = ir
        .geometry
        .curves
        .iter()
        .filter_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) => Some(curve),
            _ => None,
        })
        .collect();
    let [carrier] = nurbs.as_slice() else {
        panic!("one NURBS carrier: {:?}", ir.geometry.curves);
    };
    let expected = [[1.0, 0.0, 0.0], [1.0, 1.0, 1.5], [1.0, 2.0, 0.0]];
    let poles = carrier.control_points();
    assert_eq!(poles.len(), expected.len());
    for (pole, [x, y, z]) in poles.iter().zip(expected) {
        let pole = pole.get();
        assert!(pole.distance(cadmpeg_ir::math::Point3::new(x, y, z)) < EPS_ISOLINE_POLE_MM);
    }
    assert_eq!(
        loss_count(&result, Code::IntersectionNurbsIsolineAssumed),
        1
    );
    for absent in [
        Code::IntersectionFrameFromSupportsAssumed,
        Code::IntersectionPlanarSupportAssumed,
        Code::IntersectionNurbsBoundaryAssumed,
        Code::CurveUnsupported,
    ] {
        assert_eq!(loss_count(&result, absent), 0);
    }

    let result = decode_partition(test_support::nurbs_isoline_intersection_partition(false));
    assert_eq!(
        loss_count(&result, Code::IntersectionNurbsIsolineAssumed),
        0
    );
    assert_eq!(loss_count(&result, Code::CurveUnsupported), 1);
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(result.ir().geometry.curves.iter().all(|curve| matches!(
        curve.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
    )));
}

#[test]
fn a_vertexless_edge_with_no_carrier_is_given_up_at_its_node() {
    let partition = test_support::uncarried_ring_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let edge = records
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::EDGE)
        .unwrap()
        .range();
    let header = b"**END_OF_HEADER\n".to_vec();
    for prefix in [Vec::new(), header] {
        let mut stream = prefix.clone();
        stream.extend_from_slice(&partition);
        let result = decode_partition(stream);
        let geometry = &result.ir().geometry;
        assert!(geometry.edges.is_empty());
        assert!(geometry.faces.is_empty());
        assert!(geometry.loops.is_empty());
        assert!(geometry.coedges.is_empty());
        let charges: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
            .collect();
        let [charge] = charges.as_slice() else {
            panic!("one record.undecoded: {charges:?}");
        };
        let offset = prefix.len() + edge.start;
        let span = format!(
            " stream=\"solidedge:PARASOLID/STREAM0.P_B\" offset={offset} length={} given up: \
             a vertexless edge has no carrier: ",
            edge.len()
        );
        assert!(
            charge.message.starts_with("record solidedge:brep:edge#"),
            "{charge:?}"
        );
        assert!(charge.message.contains(&span), "{charge:?}");
        assert_eq!(
            charge
                .provenance
                .as_ref()
                .map(|provenance| provenance.offset),
            Some(u64::try_from(offset).unwrap())
        );
        let dropped = charge
            .message
            .split_once("; dropped=[")
            .and_then(|(_, tail)| tail.split_once(']'))
            .map(|(list, _)| list.split(", ").collect::<Vec<_>>())
            .unwrap();
        for kind in [
            "solidedge:brep:coedge#",
            "solidedge:brep:face#",
            "solidedge:brep:loop#",
        ] {
            assert!(dropped.iter().any(|id| id.starts_with(kind)), "{charge:?}");
        }
    }
}

#[test]
fn tolerant_edges_sample_construction_supports_in_model_parameters() {
    for support in 0..3 {
        let result = decode_partition(test_support::construction_tolerant_partition(
            support, false,
        ));
        assert!(charged(
            &result,
            crate::loss::SolidEdgeLossCode::EdgeCarrierSampled
        ));
        let ir = result.ir();
        assert_geometry_valid(ir);
        let sampled = ir
            .geometry
            .curves
            .iter()
            .find(|curve| {
                matches!(
                    &curve.geometry,
                    cadmpeg_ir::geometry::CurveGeometry::Solved(
                        cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(_)
                    )
                )
            })
            .expect("sampled curve");
        let cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(curve),
        ) = &sampled.geometry
        else {
            panic!("unexpected branch")
        };
        let points = curve.control_points();
        let a = points.first().unwrap().get();
        let b = points.last().unwrap().get();
        let origin = cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0);
        let end = cadmpeg_ir::math::Point3::new(0.0, 2.0, 0.0);
        assert!(
            a.distance(origin).max(b.distance(end)) < 1e-9
                || b.distance(origin).max(a.distance(end)) < 1e-9
        );
        let uses: Vec<_> = ir
            .geometry
            .coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .collect();
        assert_eq!(uses.len(), 1);
        assert_eq!(uses[0].pcurve, ir.geometry.pcurves[0].id);
        assert!(!charged(
            &result,
            crate::loss::SolidEdgeLossCode::EdgePcurveUnattached
        ));
    }
}

/// `partition` with each `(node, field)` set to a node index, followed by `nodes`.
fn relinked(
    mut partition: Vec<u8>,
    fields: &[(u32, &str, u16)],
    nodes: &cadmpeg_parasolid::test_support::xt_nodes::XtNodes,
) -> Vec<u8> {
    let ranges: Vec<_> = {
        let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
            .unwrap()
            .unwrap();
        fields
            .iter()
            .map(|(index, field, value)| {
                let node = records.nodes().find(|node| node.index() == *index).unwrap();
                (node.field_range(field).unwrap(), *value)
            })
            .collect()
    };
    for (range, value) in ranges {
        partition[range].copy_from_slice(&value.to_be_bytes());
    }
    let terminator = 4;
    partition.truncate(partition.len() - terminator);
    partition.extend(nodes.plain_nodes());
    partition
}

#[test]
fn a_ring_edge_on_a_trimmed_circle_takes_its_vertex_at_the_low_limit() {
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    let trimmed = |limits| {
        let mut nodes = XtNodes::new();
        nodes.trimmed_curve(20, 9, [[0.0; 3]; 2], limits);
        decode_partition(relinked(
            test_support::disc_partition(),
            &[(8, "curve", 20)],
            &nodes,
        ))
    };
    let result = trimmed([1.0, 1.0 + std::f64::consts::TAU]);
    let ir = result.ir();
    assert_eq!(ir.geometry.edges.len(), 1);
    let position = ir.geometry.points[0].position().get();
    let expected = cadmpeg_ir::math::Point3::new(5.0 * 1.0_f64.cos(), 5.0 * 1.0_f64.sin(), 0.0);
    assert!(position.distance(expected) < EPS_RING_VERTEX_MM);
    assert_geometry_valid(ir);

    let half = trimmed([0.0, std::f64::consts::PI]);
    assert!(half.ir().geometry.edges.is_empty());
    assert!(half.report().losses.iter().any(|loss| loss.code
        == cadmpeg_ir::unknown::part::record_unreadable_kind()
        && loss.message.contains("traverse its closed curve once")));
}

#[test]
fn a_fin_curve_on_its_face_is_the_parameter_curve_of_the_coedge() {
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    for (shift, attached) in [(0.0, true), (0.001, false)] {
        let mut nodes = XtNodes::new();
        nodes
            .planar_nurbs_curve(
                101,
                110,
                1,
                &[[shift, 0.0], [shift, -0.004]],
                &[0.0, 1.0],
                &[2, 2],
            )
            .sp_curve(100, 10, 101)
            .trimmed_curve(103, 100, [[0.0; 3]; 2], [0.0, 0.5]);
        let result = decode_partition(relinked(
            test_support::cube_partition(),
            &[(62, "curve", 103)],
            &nodes,
        ));
        let ir = result.ir();
        assert_geometry_valid(ir);
        assert_eq!(
            charged(
                &result,
                crate::loss::SolidEdgeLossCode::EdgePcurveUnattached
            ),
            !attached
        );
        let uses: Vec<_> = ir
            .geometry
            .coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .collect();
        if !attached {
            assert!(uses.is_empty() && ir.geometry.pcurves.is_empty());
            continue;
        }
        let [use_] = uses.as_slice() else {
            panic!("one parameter curve: {uses:?}");
        };
        assert_eq!(
            use_.parameter_range
                .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints),
            Some([0.0, 0.5])
        );
        let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } =
            &ir.geometry.pcurves[0].geometry
        else {
            panic!("a NURBS parameter curve")
        };
        let poles: Vec<_> = nurbs
            .pole_rows()
            .points()
            .iter()
            .map(|pole| [pole.u, pole.v])
            .collect();
        assert_eq!(poles, [[0.0, 0.0], [0.0, -4.0]]);
    }
}

#[test]
fn a_body_that_states_no_kind_takes_the_kind_of_its_edge_uses() {
    let mut partition = test_support::cube_partition();
    let range = first_field_range(&partition, node_type::BODY, "body_type");
    partition[range].copy_from_slice(&[0]);
    let result = decode_partition(partition);
    assert_eq!(
        result.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Solid
    );
}

#[test]
fn a_tolerant_edge_on_a_chart_blend_takes_the_spine_parameters_of_its_vertices() {
    let mut first_supports = Vec::new();
    for support in [3, 4] {
        let result = decode_partition(test_support::construction_tolerant_partition(
            support, false,
        ));
        assert!(charged(
            &result,
            crate::loss::SolidEdgeLossCode::EdgeBlendParameterAssumed
        ));
        assert!(!result.report().losses.iter().any(|loss| loss
            .message
            .contains("does not sample to a model-space carrier")));
        let number = |id: &str| id.rsplit('#').next().map(str::to_owned);
        assert!(result.ir().geometry.edges.iter().any(|edge| {
            edge.curve()
                .is_some_and(|curve| number(curve.as_str()) == number(edge.id.as_str()))
        }));
        let blend = result
            .ir()
            .geometry
            .procedural_surfaces
            .iter()
            .find_map(|surface| match surface.definition() {
                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Blend(
                    blend,
                ) => Some(blend),
                _ => None,
            })
            .expect("blend construction");
        first_supports.push(format!("{:?}", blend.supports()[0]));
    }
    assert_eq!(first_supports[0], first_supports[1]);
}

#[test]
fn an_unused_procedural_support_stays_with_its_construction() {
    let bytes =
        test_support::with_partitions(&[test_support::intersection_swept_support_partition()]);
    let result = test_support::decode(bytes);
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 1);
    let support = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id != ir.geometry.faces[0].surface)
        .expect("the swept support stays");
    let construction = support
        .geometry
        .procedural_construction()
        .expect("the support keeps its construction");
    assert!(ir
        .geometry
        .procedural_surfaces
        .iter()
        .any(|procedural| &procedural.id == construction));
    let losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code())
        .collect();
    assert!(!losses.contains(&"curve.intersection-support-dropped"));
    assert!(!losses.contains(&"record.undecoded"));
    assert_geometry_valid(ir);
}
