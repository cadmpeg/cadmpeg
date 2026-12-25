// SPDX-License-Identifier: Apache-2.0
//! STEP geometry, pcurve, NURBS, unit, replica, and trim tests.

#![allow(clippy::default_trait_access)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::geometry::{pcurve::PcurveGeometry, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::Sense;

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_source;
use crate::test_support::exchange::{decode_inline, equivalent_seam_source};
use crate::test_support::has_loss;
use crate::test_support::{assert_carrier_reachable, assert_valid, reports_loss, retains_record};

const EPS_PCURVE_PARAMETERS: f64 = 1.0e-12;

#[test]
fn invalid_single_pcurve_is_omitted_instead_of_invalidating_topology() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#52=DIRECTION('',(1.,0.));", "#52=DIRECTION('',(0.,1.));");
    let decoded = decode_source(source);
    assert!(decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.is_empty()));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::PcurveEndpointsDiscontinuous.kind(),
        &["one optional pcurve", "not continuous"]
    ));
    assert_valid(decoded.ir());
}

#[test]
fn pcurve_requires_one_two_dimensional_definition_and_rejects_replica_cycles() {
    let source = include_bytes!("data/tp07_pcurve_recursion.p21");
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.pcurves.len(), 1);
    let pcurve = decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == "step:data:pcurve#31")
        .expect("valid pcurve");
    assert_eq!(
        pcurve.geometry,
        PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(2.0, 3.0),
                Point2::new(2.0, 0.0)
            )
            .unwrap()
        )
    );
    assert!(reports_loss(
        decoded.report(),
        "CURVE_REPLICA #34 has invalid or unresolved parent/operator"
    ));
    assert!(reports_loss(
        decoded.report(),
        "PCURVE #36 has no decoded surface or 2D curve"
    ));
    assert!(retains_record(decoded.ir(), "step:data:pcurve#33"));
    assert!(retains_record(decoded.ir(), "step:data:pcurve#36"));
    assert_valid(decoded.ir());
}

#[test]
fn surface_curve_retains_direct_surface_support() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21").replace(
        "#57=SURFACE_CURVE('',#16,(#56),.PCURVE_S1.);",
        "#57=SURFACE_CURVE('',#16,(#70),.CURVE_3D.);\n#70=PLANE('',#27);",
    );
    let decoded = decode_source(source);

    let support = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "step:data:surface#70")
        .expect("direct surface support carrier");
    assert_eq!(
        support
            .source_object
            .as_ref()
            .map(|source| source.object_id.as_str()),
        Some("#57")
    );
    assert_valid(decoded.ir());
}

#[test]
fn pcurve_trimmed_carrier_is_not_promoted_to_a_3d_curve() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#69=PCURVE('',#28,#70);\n#70=DEFINITIONAL_REPRESENTATION('',(#72),#50);\n#71=LINE('',#51,#53);\n#72=TRIMMED_CURVE('',#71,(0.),(1.),.T.,.PARAMETER.);\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = decode_source(source);

    assert!(decoded.ir().geometry.curves.iter().all(|curve| {
        curve.id.as_str() != "step:data:curve#71" && curve.id.as_str() != "step:data:curve#72"
    }));
    assert!(decoded.report().losses.iter().all(|loss| {
        !loss
            .message
            .contains("TRIMMED_CURVE #72 has invalid or unresolved basis/trim selectors")
    }));
}

#[test]
fn trimmed_curve_resolves_a_surface_curve_basis_carrier() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#70=TRIMMED_CURVE('',#57,(0.),(1.),.T.,.PARAMETER.);\n#71=GEOMETRIC_SET('',(#70));\n#72=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#71),#2);\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = decode_source(source);

    assert!(decoded.ir().geometry.curves.iter().any(|curve| {
        curve.id.as_str() == "step:data:curve#70"
            && matches!(curve.geometry.solved(), Some(SolvedCurveGeometry::Line(_)))
    }));
    assert!(decoded.ir().geometry.procedural_curves.iter().any(|curve| {
        decoded
            .ir()
            .geometry
            .procedural_curve_owner(&curve.id)
            .map(CurveId::as_str)
            == Some("step:data:curve#70")
            && match curve.definition() { cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(matched_payload) => matches!((matched_payload.source(),), (source,) if source.as_str() == "step:data:curve#16"), _ => false }
    }));
    assert!(decoded.report().losses.iter().all(|loss| {
        !loss
            .message
            .contains("TRIMMED_CURVE #70 has invalid or unresolved basis/trim selectors")
    }));
}

#[test]
fn pcurve_trimmed_opposed_sense_has_an_ordered_parameter_range() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#53=VECTOR('',#52,1.);",
            "#53=VECTOR('',#52,10.);",
        )
        .replace(
            "#54=LINE('',#51,#53);",
            "#54=TRIMMED_CURVE('',#71,(PARAMETER_VALUE(1.)),(PARAMETER_VALUE(0.)),.F.,.PARAMETER.);\n#71=LINE('',#51,#53);",
        );
    let decoded = decode_source(source);
    let pcurve = decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == "step:data:pcurve#56")
        .expect("trimmed pcurve");
    assert!(
        matches!(&pcurve.geometry, cadmpeg_ir::geometry::pcurve::PcurveGeometry::Trimmed(trimmed_pcurve)
        if {
            let [start, end] = &trimmed_pcurve.parameter_range().endpoints();
            *start == 0.0 && *end == 1.0 && !trimmed_pcurve.same_sense()
        })
    );
    assert_valid(decoded.ir());
}

/// The trim runs from the end of its line to the start, so the left side of the
/// offset is the right side of the line.
#[test]
fn an_offset_pcurve_follows_the_direction_of_its_trimmed_basis() {
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;

    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#51=CARTESIAN_POINT('',(0.,0.));", "#51=CARTESIAN_POINT('',(0.,0.5));")
        .replace("#53=VECTOR('',#52,1.);", "#53=VECTOR('',#52,10.);")
        .replace(
            "#54=LINE('',#51,#53);",
            "#54=OFFSET_CURVE_2D('',#72,0.5,.F.);\n#72=TRIMMED_CURVE('',#71,(PARAMETER_VALUE(1.)),(PARAMETER_VALUE(0.)),.F.,.PARAMETER.);\n#71=LINE('',#51,#53);",
        );
    let decoded = decode_source(source);
    let pcurve = decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == "step:data:pcurve#56")
        .expect("the offset lies on the edge");
    let PcurveGeometry::Offset(offset) = &pcurve.geometry else {
        panic!("the pcurve is an offset");
    };
    assert_eq!(offset.distance().get(), -0.5);
    assert_valid(decoded.ir());
}

#[test]
fn pcurve_trimmed_stale_range_recovers_the_edge_use_interval() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#53=VECTOR('',#52,1.);", "#53=VECTOR('',#52,10.);")
        .replace(
            "#54=LINE('',#51,#53);",
            "#54=TRIMMED_CURVE('',#71,(PARAMETER_VALUE(-1.)),(PARAMETER_VALUE(2.)),.T.,.PARAMETER.);\n#71=LINE('',#51,#53);",
        );
    let decoded = decode_source(source);
    assert_interval_of_the_first_edge(&decoded, Some([1.0, 0.0]));
    assert_valid(decoded.ir());
}

/// Fail unless the first pcurve of the sheet states `expected` as its interval.
/// The shell of the sheet is reversed, so its loop runs against the edges.
#[track_caller]
fn assert_interval_of_the_first_edge(decoded: &DecodeResult, expected: Option<[f64; 2]>) {
    let use_ = decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .flat_map(|coedge| &coedge.pcurves)
        .find(|use_| use_.pcurve.as_str() == "step:data:pcurve#56")
        .expect("spline pcurve use");
    let range = use_
        .parameter_range
        .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints);
    match (range, expected) {
        (Some(range), Some(expected)) => {
            for (actual, expected) in range.into_iter().zip(expected) {
                assert!(
                    (actual - expected).abs() < EPS_PCURVE_PARAMETERS,
                    "{range:?}"
                );
            }
        }
        (range, expected) => assert_eq!(range, expected),
    }
}

/// Fail unless `uses` uses of the pcurve `id` in the plane z = 0 state an
/// interval, and each interval runs from the start of its use to its end.
#[track_caller]
fn assert_intervals_run_with_their_uses(decoded: &DecodeResult, id: &str, uses: usize) {
    let topology = &decoded.ir().geometry;
    let position = |vertex: &cadmpeg_ir::ids::VertexId| {
        let vertex = topology
            .vertices
            .iter()
            .find(|candidate| candidate.id == *vertex)
            .expect("edge vertex");
        topology
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("vertex point")
            .position()
            .get()
    };
    let pcurve = topology
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == id)
        .expect("pcurve of the edge");
    let mut stated = 0;
    for coedge in &topology.coedges {
        let Some(range) = coedge
            .pcurves
            .iter()
            .find(|use_| use_.pcurve == pcurve.id)
            .and_then(|use_| use_.parameter_range)
        else {
            continue;
        };
        stated += 1;
        let ends = topology
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .and_then(|edge| edge.ends.as_ref())
            .expect("edge with vertices");
        let traversed = match coedge.sense {
            Sense::Forward => [&ends.start, &ends.end],
            Sense::Reversed => [&ends.end, &ends.start],
        };
        for (parameter, vertex) in range.endpoints().into_iter().zip(traversed) {
            let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &pcurve.geometry,
                parameter,
            )
            .expect("pcurve point")
            .get();
            let vertex = position(vertex);
            assert!(
                (uv.u - vertex.x).hypot(uv.v - vertex.y) < 1.0e-9,
                "{:?} use over {range:?} is at {uv:?}, not at {vertex:?}",
                coedge.sense
            );
        }
    }
    assert_eq!(stated, uses);
}

/// An edge can run against its curve, a loop against its edge and a face bound
/// against its loop. The pcurve is a spline past the edge, or a line with a
/// trim that is not the edge.
#[test]
fn a_stated_pcurve_interval_runs_in_the_direction_of_its_use() {
    let sheet = include_str!("../../../../tests/fixtures/ap214_sheet.p21");
    let carriers = [
        "#54=B_SPLINE_CURVE_WITH_KNOTS('',1,(#71,#72),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,3.),.UNSPECIFIED.);\n#71=CARTESIAN_POINT('',(-10.,0.));\n#72=CARTESIAN_POINT('',(20.,0.));",
        "#54=TRIMMED_CURVE('',#71,(PARAMETER_VALUE(-1.)),(PARAMETER_VALUE(2.)),.T.,.PARAMETER.);\n#71=LINE('',#51,#53);",
    ];
    let bounds = [
        "#26=FACE_OUTER_BOUND('',#25,.T.);",
        "#26=FACE_OUTER_BOUND('',#25,.F.);",
    ];
    let edges = [
        "#19=EDGE_CURVE('',#6,#7,#57,.T.);",
        "#19=EDGE_CURVE('',#7,#6,#57,.F.);",
    ];
    for carrier in carriers {
        for bound in bounds {
            for (edge, oriented) in edges.into_iter().zip([
                "#22=ORIENTED_EDGE('',*,*,#19,.T.);",
                "#22=ORIENTED_EDGE('',*,*,#19,.F.);",
            ]) {
                let decoded = decode_source(
                    sheet
                        .replace("#53=VECTOR('',#52,1.);", "#53=VECTOR('',#52,10.);")
                        .replace("#54=LINE('',#51,#53);", carrier)
                        .replace(bounds[0], bound)
                        .replace(edges[0], edge)
                        .replace("#22=ORIENTED_EDGE('',*,*,#19,.T.);", oriented),
                );
                assert_intervals_run_with_their_uses(&decoded, "step:data:pcurve#56", 1);
                assert_valid(decoded.ir());
            }
        }
    }
}

/// The curve and its pcurve run from the end of the edge to its start.
#[test]
fn a_pcurve_interval_on_an_edge_against_its_curve_runs_in_the_direction_of_its_use() {
    for bound in [".T.", ".F."] {
        let decoded = decode_source(
            include_str!("../../../../tests/fixtures/ap214_sheet.p21")
                .replace(
                    "#16=LINE('',#3,#13);",
                    "#16=LINE('',#4,#73);\n#73=VECTOR('',#74,10.);\n#74=DIRECTION('',(-1.,0.,0.));",
                )
                .replace(
                    "#54=LINE('',#51,#53);",
                    "#54=B_SPLINE_CURVE_WITH_KNOTS('',1,(#71,#72),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,3.),.UNSPECIFIED.);\n#71=CARTESIAN_POINT('',(20.,0.));\n#72=CARTESIAN_POINT('',(-10.,0.));",
                )
                .replace(
                    "#19=EDGE_CURVE('',#6,#7,#57,.T.);",
                    "#19=EDGE_CURVE('',#6,#7,#57,.F.);",
                )
                .replace(
                    "#26=FACE_OUTER_BOUND('',#25,.T.);",
                    &format!("#26=FACE_OUTER_BOUND('',#25,{bound});"),
                ),
        );
        assert_intervals_run_with_their_uses(&decoded, "step:data:pcurve#56", 1);
        assert_valid(decoded.ir());
    }
}

/// The boundary of the sheet runs along the seam to a point inside the sheet
/// and back.
#[test]
fn both_uses_of_a_seam_state_the_interval_in_their_own_direction() {
    let decoded = decode_source(
        include_str!("../../../../tests/fixtures/ap214_sheet.p21")
            .replace(
                "#25=EDGE_LOOP('',(#22,#23,#24));",
                "#25=EDGE_LOOP('',(#22,#23,#24,#92,#93));",
            )
            .replace(
                "ENDSEC;\nEND-ISO-10303-21;",
                "#80=CARTESIAN_POINT('',(2.,2.,0.));\n#81=VERTEX_POINT('',#80);\n#82=DIRECTION('',(1.,1.,0.));\n#83=VECTOR('',#82,2.);\n#84=LINE('',#3,#83);\n#85=EDGE_CURVE('',#6,#81,#86,.T.);\n#86=SURFACE_CURVE('',#84,(#87),.PCURVE_S1.);\n#87=PCURVE('',#28,#88);\n#88=DEFINITIONAL_REPRESENTATION('',(#89),#50);\n#89=B_SPLINE_CURVE_WITH_KNOTS('',1,(#90,#91),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,3.),.UNSPECIFIED.);\n#90=CARTESIAN_POINT('',(-2.,-2.));\n#91=CARTESIAN_POINT('',(4.,4.));\n#92=ORIENTED_EDGE('',*,*,#85,.T.);\n#93=ORIENTED_EDGE('',*,*,#85,.F.);\nENDSEC;\nEND-ISO-10303-21;",
            ),
    );
    assert_intervals_run_with_their_uses(&decoded, "step:data:pcurve#87", 2);
    assert_valid(decoded.ir());
}

/// The knot domain of an untrimmed carrier is no edge trim: the vertices give
/// the interval, and the coedge use states it.
#[test]
fn a_spline_pcurve_past_its_edge_states_the_interval_of_the_edge() {
    let sheet = include_str!("../../../../tests/fixtures/ap214_sheet.p21");
    for (poles, expected) in [
        (
            "#71=CARTESIAN_POINT('',(-10.,0.));\n#72=CARTESIAN_POINT('',(20.,0.));",
            Some([2.0, 1.0]),
        ),
        (
            "#71=CARTESIAN_POINT('',(0.,0.));\n#72=CARTESIAN_POINT('',(10.,0.));",
            None,
        ),
    ] {
        let decoded = decode_source(sheet.replace(
            "#54=LINE('',#51,#53);",
            &format!(
                "#54=B_SPLINE_CURVE_WITH_KNOTS('',1,(#71,#72),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,3.),.UNSPECIFIED.);\n{poles}"
            ),
        ));
        assert_interval_of_the_first_edge(&decoded, expected);
        assert_valid(decoded.ir());
    }
}

/// An edge that is one half of a circle, on a pcurve that states the whole
/// circle and closes at the start of the edge, at its end, inside it or outside
/// it.
#[test]
fn a_closed_spline_pcurve_states_the_half_that_the_edge_uses() {
    const AROUND: [[f64; 2]; 8] = [
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
        [-1.0, 1.0],
        [-1.0, 0.0],
        [-1.0, -1.0],
        [0.0, -1.0],
        [1.0, -1.0],
    ];
    for (first, step, expected) in [
        (0, 1, Some([4.0, 2.0])),
        (4, 1, Some([2.0, 0.0])),
        (2, 1, Some([3.0, 1.0])),
        (6, 1, None),
        (0, 7, Some([0.0, 2.0])),
        (4, 7, Some([2.0, 4.0])),
    ] {
        let poles = (0..9)
            .map(|pole| {
                let [x, y] = AROUND[(first + pole * step) % AROUND.len()];
                let id = 81 + pole;
                format!(
                    "#{id}=CARTESIAN_POINT('',({:?},{:?}));\n",
                    5.0 + 5.0 * x,
                    5.0 * y
                )
            })
            .collect::<Vec<_>>()
            .concat();
        let decoded = decode_source(
            include_str!("../../../../tests/fixtures/ap214_sheet.p21")
                .replace("#16=LINE('',#3,#13);", "#71=CARTESIAN_POINT('',(5.,0.,0.));\n#72=AXIS2_PLACEMENT_3D('',#71,#9,#10);\n#16=CIRCLE('',#72,5.);")
                .replace(
                    "#54=LINE('',#51,#53);",
                    &format!(
                        "{poles}#54=(BOUNDED_CURVE() B_SPLINE_CURVE(2,(#81,#82,#83,#84,#85,#86,#87,#88,#89),.UNSPECIFIED.,.F.,.F.) B_SPLINE_CURVE_WITH_KNOTS((3,2,2,2,3),(0.,1.,2.,3.,4.),.UNSPECIFIED.) CURVE() GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE((1.,{corner},1.,{corner},1.,{corner},1.,{corner},1.)) REPRESENTATION_ITEM(''));",
                        corner = std::f64::consts::FRAC_1_SQRT_2
                    ),
                ),
        );
        assert_interval_of_the_first_edge(&decoded, expected);
        assert_valid(decoded.ir());
    }
}

#[test]
fn cylindrical_pcurve_coordinates_follow_surface_parameter_units() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("SI_UNIT(.MILLI.,.METRE.)", "SI_UNIT(.CENTI.,.METRE.)")
        .replace(
            "#4=CARTESIAN_POINT('',(10.,0.,0.));",
            "#4=CARTESIAN_POINT('',(1.,0.,0.));",
        )
        .replace("#13=VECTOR('',#10,10.);", "#13=VECTOR('',#10,1.);")
        .replace(
            "#27=AXIS2_PLACEMENT_3D('',#3,#9,#10);",
            "#70=CARTESIAN_POINT('',(0.,-1.,0.));\n#71=DIRECTION('',(1.,0.,0.));\n#72=DIRECTION('',(0.,1.,0.));\n#27=AXIS2_PLACEMENT_3D('',#70,#71,#72);",
        )
        .replace("#28=PLANE('',#27);", "#28=CYLINDRICAL_SURFACE('',#27,1.);")
        .replace("#52=DIRECTION('',(1.,0.));", "#52=DIRECTION('',(0.,1.));");
    let decoded = decode_source(source);

    let pcurve = decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == "step:data:pcurve#56")
        .expect("cylindrical pcurve");
    assert!(
        matches!(&pcurve.geometry, cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line_pcurve)
        if {
            let direction = line_pcurve.direction().as_raw();
            direction.u.abs() < EPS_PCURVE_PARAMETERS && (direction.v - 10.0).abs() < EPS_PCURVE_PARAMETERS
        })
    );
}

#[test]
fn periodic_surface_pcurve_selection_seeds_line_parameter_branches() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#3=CARTESIAN_POINT('',(0.,0.,0.));",
            "#3=CARTESIAN_POINT('',(-1.,0.,0.));",
        )
        .replace(
            "#4=CARTESIAN_POINT('',(10.,0.,0.));",
            "#4=CARTESIAN_POINT('',(-0.5403023058681398,0.,0.8414709848078965));",
        )
        .replace("#16=LINE('',#3,#13);", "#16=CIRCLE('',#27,1.);")
        .replace(
            "#27=AXIS2_PLACEMENT_3D('',#3,#9,#10);",
            "#70=CARTESIAN_POINT('',(0.,0.,0.));\n#71=DIRECTION('',(0.,1.,0.));\n#72=DIRECTION('',(1.,0.,0.));\n#27=AXIS2_PLACEMENT_3D('',#70,#71,#72);",
        )
        .replace("#28=PLANE('',#27);", "#28=CYLINDRICAL_SURFACE('',#27,1.);");
    let decoded = decode_source(source);

    assert!(decoded.ir().geometry.coedges.iter().any(|coedge| {
        coedge
            .pcurves
            .iter()
            .any(|use_| use_.pcurve.as_str() == "step:data:pcurve#56")
    }));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::PcurveAssociationAmbiguous.kind(),
        &["curve #57", "no pcurve"]
    ));
}

#[test]
fn unsupported_optional_pcurve_does_not_discard_valid_topology() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#54=LINE('',#51,#53);", "#54=UNSUPPORTED_CURVE('',#51);");
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    assert!(decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.is_empty()));
    assert!(reports_loss(
        decoded.report(),
        "PCURVE #56 has no decoded surface or 2D curve"
    ));
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !loss.message.contains("conflicts with decoded topology")));
}

#[test]
fn linear_extrusion_pcurve_uses_directrix_and_dimensionless_sweep_parameters() {
    let source =
        include_str!("../../../../tests/fixtures/ap214_sheet.p21")
            .replace(
                "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));",
                "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.));",
            )
            .replace(
                "#28=PLANE('',#27);",
                "#28=SURFACE_OF_LINEAR_EXTRUSION('',#16,#70);",
            )
            .replace(
                "#4=CARTESIAN_POINT('',(10.,0.,0.));",
                "#4=CARTESIAN_POINT('',(10.,0.,2.));",
            )
            .replace(
                "#57=SURFACE_CURVE('',#16,(#56),.PCURVE_S1.);",
                "#57=SURFACE_CURVE('',#72,(#56),.PCURVE_S1.);",
            )
            .replace(
                "#52=DIRECTION('',(1.,0.));",
                "#52=DIRECTION('',(1.,1.));",
            )
            .replace(
                "#53=VECTOR('',#52,1.);",
                "#53=VECTOR('',#52,1.4142135623730951);",
            )
            .replace(
                "ENDSEC;\nEND-ISO-10303-21;",
                "#70=VECTOR('',#71,2.);\n#71=DIRECTION('',(0.,0.,1.));\n#72=LINE('',#3,#73);\n#73=VECTOR('',#74,10.198039027185569);\n#74=DIRECTION('',(5.,0.,1.));\nENDSEC;\nEND-ISO-10303-21;",
            );
    let decoded = decode_source(source);
    let pcurve = decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == "step:data:pcurve#56")
        .expect("linear extrusion pcurve");
    assert_eq!(
        pcurve.geometry,
        PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(10_000.0, 1.0)
            )
            .unwrap()
        )
    );
    assert!(decoded
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .any(|surface| {
            decoded
                .ir()
                .geometry
                .procedural_surface_owner(&surface.id)
                .map(SurfaceId::as_str)
                == Some("step:data:surface#28")
                && matches!(
                    surface.definition(),
                    cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::LinearSweep { .. }
                )
        }));
}

#[test]
fn decode_maps_a_two_dimensional_polyline_to_a_pcurve_nurbs() {
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::math::Point2;

    let source =
        include_str!("../../../../tests/fixtures/ap214_sheet.p21")
            .replace(
                "#52=DIRECTION('',(1.,0.));",
                "#52=CARTESIAN_POINT('',(1.,2.));",
            )
            .replace(
                "#4=CARTESIAN_POINT('',(10.,0.,0.));",
                "#4=CARTESIAN_POINT('',(3.,2.,0.));",
            )
            .replace(
                "#16=LINE('',#3,#13);",
                "#70=CARTESIAN_POINT('',(1.,2.,0.));\n#16=B_SPLINE_CURVE_WITH_KNOTS('',1,(#3,#70,#4),.UNSPECIFIED.,.F.,.F.,(2,1,2),(0.,1.,2.),.PIECEWISE_BEZIER_KNOTS.);",
            )
            .replace("#53=VECTOR('',#52,1.);", "#53=CARTESIAN_POINT('',(3.,2.));")
            .replace("#54=LINE('',#51,#53);", "#54=POLYLINE('',(#51,#52,#53));");
    let decoded = decode_source(source);

    assert!(matches!(
        &decoded.ir().geometry.pcurves[0].geometry,
        PcurveGeometry::Nurbs { nurbs }
            if nurbs.degree() == 1
                && nurbs.weights().is_none()
                && !nurbs.periodic()
                && nurbs.control_points() == [
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 2.0),
            Point2::new(3.0, 2.0),
        ]
    ));
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
}

#[test]
fn planar_pcurve_coordinates_follow_the_document_length_unit() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("SI_UNIT(.MILLI.,.METRE.)", "SI_UNIT(.CENTI.,.METRE.)");
    let decoded = decode_source(source);

    let pcurve = decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == "step:data:pcurve#56")
        .expect("planar pcurve");
    assert!(
        matches!(&pcurve.geometry, cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line_pcurve)
        if {
            let direction = line_pcurve.direction().as_raw();
            (direction.u - 10.0).abs() < EPS_PCURVE_PARAMETERS
        })
    );
    assert_valid(decoded.ir());
}

#[test]
fn degree_valued_cylindrical_pcurve_is_not_reinterpreted() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#3=CARTESIAN_POINT('',(0.,0.,0.));",
            "#3=CARTESIAN_POINT('',(-1.,0.,0.));",
        )
        .replace(
            "#4=CARTESIAN_POINT('',(10.,0.,0.));",
            "#4=CARTESIAN_POINT('',(-1.,10.,0.));",
        )
        .replace(
            "#10=DIRECTION('',(1.,0.,0.));",
            "#10=DIRECTION('',(0.,1.,0.));",
        )
        .replace(
            "#27=AXIS2_PLACEMENT_3D('',#3,#9,#10);",
            "#70=CARTESIAN_POINT('',(0.,0.,0.));\n#71=DIRECTION('',(0.,1.,0.));\n#72=DIRECTION('',(1.,0.,0.));\n#27=AXIS2_PLACEMENT_3D('',#70,#71,#72);",
        )
        .replace("#28=PLANE('',#27);", "#28=CYLINDRICAL_SURFACE('',#27,1.);")
        .replace(
            "#51=CARTESIAN_POINT('',(0.,0.));",
            "#51=CARTESIAN_POINT('',(180.,0.));",
        )
        .replace("#52=DIRECTION('',(1.,0.));", "#52=DIRECTION('',(0.,1.));")
        .replace("#53=VECTOR('',#52,1.);", "#53=VECTOR('',#52,10.);");
    let decoded = decode_source(source);

    assert!(decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.is_empty()));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::PcurveEndpointsDiscontinuous.kind(),
        &["curve #57", "pcurve is omitted"]
    ));
}

#[test]
fn cylindrical_pcurve_uses_surface_parameter_without_degree_repair() {
    let source = include_bytes!("data/pc01_surface_parameter.p21");
    let valid = decode_source(source);
    let pcurve = valid
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == "step:data:pcurve#34")
        .expect("surface-chart pcurve");
    assert!(
        matches!(&pcurve.geometry, cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line_pcurve)
                if {
                    let origin = line_pcurve.origin().as_raw();
        let direction = line_pcurve.direction().as_raw();
                    (origin.u - std::f64::consts::PI).abs() < EPS_PCURVE_PARAMETERS
                        && origin.v.abs() < EPS_PCURVE_PARAMETERS
                        && direction.u.abs() < EPS_PCURVE_PARAMETERS
                        && (direction.v - 10.0).abs() < EPS_PCURVE_PARAMETERS
                })
    );

    let invalid_source = String::from_utf8(source.to_vec())
        .expect("fixture is UTF-8")
        .replace("3.141592653589793", "180.");
    let invalid = decode_source(invalid_source.as_bytes());
    assert!(invalid.ir().geometry.pcurves.is_empty());
    assert!(has_loss(
        &invalid.report().losses,
        StepLossCode::PcurveEndpointsDiscontinuous.kind(),
        &["curve #33", "pcurve is omitted"]
    ));
}

#[test]
fn inconsistent_optional_pcurve_is_omitted_and_retained_as_source_data() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#51=CARTESIAN_POINT('',(0.,0.));",
            "#51=CARTESIAN_POINT('',(0.,1.));",
        )
        .replace(
            "#54=LINE('',#51,#53);",
            "#54=TRIMMED_CURVE('',#71,(0.),(10.),.T.,.PARAMETER.);",
        )
        .replace(
            "#68=STYLED_ITEM('',(#66),#19);",
            "#68=STYLED_ITEM('',(#66),#19);\n#71=LINE('',#51,#53);",
        );
    let decoded = decode_source(source);

    assert!(decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.is_empty()));
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == StepLossCode::PcurveEndpointsDiscontinuous.kind()
                && loss.severity == cadmpeg_ir::report::Severity::Error
                && loss.message.contains("optional pcurve")
        }),
        "{:#?}",
        decoded.report().losses
    );
    assert!(retains_record(decoded.ir(), "step:data:pcurve#56"));

    assert_valid(decoded.ir());
}

fn distinct_seam_source() -> String {
    equivalent_seam_source().replace(
        "#71=LINE('',#51,#53);",
        "#71=POLYLINE('',(#51,#72,#73));\n#72=CARTESIAN_POINT('',(5.,5.));\n#73=CARTESIAN_POINT('',(10.,0.));",
    )
}

fn seam_source_with_one_endpoint_continuous_candidate() -> String {
    equivalent_seam_source().replace(
        "#71=LINE('',#51,#53);",
        "#71=LINE('',#72,#53);\n#72=CARTESIAN_POINT('',(0.,5.));",
    )
}

/// Assert that no coedge has a pcurve and that two candidates are reported as
/// ambiguous.
#[track_caller]
fn assert_two_candidates_detached(decoded: &DecodeResult) {
    assert!(decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.is_empty()));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::PcurveAssociationAmbiguous.kind(),
        &["2 pcurves"]
    ));
}

#[test]
fn equivalent_same_surface_pcurve_candidates_remain_detached() {
    let decoded = decode_source(equivalent_seam_source());

    assert_two_candidates_detached(&decoded);

    assert_valid(decoded.ir());
}

#[test]
fn seam_edge_uses_its_explicit_pcurve_reference() {
    let source = include_bytes!("data/tp02_seam_edge_selection.p21");
    let decoded = decode_source(source);
    let coedge = decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.id.as_str().contains("#22"))
        .expect("SEAM_EDGE coedge");
    assert_eq!(coedge.pcurves.len(), 1);
    assert_eq!(coedge.pcurves[0].pcurve.as_str(), "step:data:pcurve#69");
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::SeamEdgePcurveUnresolved.kind() }));

    let reordered_source = String::from_utf8(source.to_vec())
        .expect("witness is UTF-8")
        .replace(
            "#57=SEAM_CURVE('',#16,(#56,#69),.PCURVE_S1.);",
            "#57=SEAM_CURVE('',#16,(#69,#56),.PCURVE_S1.);",
        );
    let reordered = decode_source(reordered_source);
    let reordered_coedge = reordered
        .ir()
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.id.as_str().contains("#22"))
        .expect("reordered SEAM_EDGE coedge");
    assert_eq!(
        reordered_coedge.pcurves[0].pcurve.as_str(),
        "step:data:pcurve#69"
    );
}

#[test]
fn invalid_seam_edge_reference_does_not_fall_back_to_another_pcurve() {
    let source = include_str!("data/tp02_seam_edge_selection.p21")
        .replace(
            "#22=SEAM_EDGE('',*,*,#19,.T.,#69);",
            "#22=SEAM_EDGE('',*,*,#19,.T.,#70);",
        )
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#70=PCURVE('',#28,#55);\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = decode_source(source);
    let coedge = decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.id.as_str().contains("#22"))
        .expect("invalid SEAM_EDGE coedge");
    assert!(coedge.pcurves.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::SeamEdgePcurveUnresolved.kind()));
}

#[test]
fn reordered_same_surface_pcurve_candidates_remain_detached() {
    let source = equivalent_seam_source().replace(
        "#57=SEAM_CURVE('',#16,(#56,#69),.PCURVE_S1.);",
        "#57=SEAM_CURVE('',#16,(#69,#56),.PCURVE_S1.);",
    );
    let decoded = decode_source(source);

    assert_two_candidates_detached(&decoded);
}

#[test]
fn distinct_tied_seam_pcurve_candidates_are_reported_not_guessed() {
    let decoded = decode_source(distinct_seam_source());

    assert!(decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.is_empty()));
    let losses: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::PcurveAssociationAmbiguous.kind())
        .collect();
    assert_eq!(
        losses.len(),
        1,
        "unexpected losses: {:#?}",
        decoded.report().losses
    );
    assert_eq!(losses[0].severity, cadmpeg_ir::report::Severity::Warning);
    assert_eq!(
        losses[0].message,
        "curve #57 associates 2 pcurves with surface #28; Part 42 provides no non-seam selector, so the coedge has no pcurve"
    );
}

#[test]
fn endpoint_continuity_does_not_break_a_multiple_candidate_tie() {
    let decoded = decode_source(seam_source_with_one_endpoint_continuous_candidate());

    assert_two_candidates_detached(&decoded);

    assert_valid(decoded.ir());
}

#[test]
fn an_unambiguous_pcurve_still_binds() {
    let decoded = decode_source(include_bytes!("../../../../tests/fixtures/ap214_sheet.p21"));

    assert!(decoded.ir().geometry.coedges.iter().any(|coedge| {
        coedge
            .pcurves
            .iter()
            .any(|use_| use_.pcurve.as_str() == "step:data:pcurve#56")
    }));
}

#[test]
fn ambiguous_pcurves_do_not_reject_the_body() {
    use cadmpeg_ir::topology::BodyKind;

    let source = distinct_seam_source()
        .replace("#30=OPEN_SHELL('',(#29));", "#30=CLOSED_SHELL('',(#29));")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=MANIFOLD_SOLID_BREP('',#30);",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::Solid);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::PcurveAssociationAmbiguous.kind()));
    assert_valid(decoded.ir());
}

#[test]
fn intersection_curve_binds_its_basis_curve_and_pcurves() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21").replace(
        "#57=SURFACE_CURVE('',#16,(#56),.PCURVE_S1.);",
        "#57=INTERSECTION_CURVE('',#16,(#56),.PCURVE_S1.);",
    );
    let decoded = decode_source(source);

    let edge = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == "step:data:edge#19")
        .expect("intersection-curve edge");
    assert_eq!(
        edge.curve().map(CurveId::as_str),
        Some("step:data:curve#16")
    );
    assert!(decoded.ir().geometry.coedges.iter().any(|coedge| {
        coedge
            .pcurves
            .iter()
            .any(|use_| use_.pcurve.as_str() == "step:data:pcurve#56")
    }));
    assert!(decoded.report().losses.iter().all(|loss| !loss
        .message
        .contains("surface-curve #57 has no resolvable basis")));
}

#[test]
fn quasi_uniform_pcurve_is_decoded_from_its_2d_representation() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#51=CARTESIAN_POINT('',(0.,0.));\n#52=DIRECTION('',(1.,0.));",
            "#51=CARTESIAN_POINT('',(0.,0.));\n#52=DIRECTION('',(1.,0.));\n#58=CARTESIAN_POINT('',(10.,0.));",
        )
        .replace(
            "#54=LINE('',#51,#53);",
            "#54=QUASI_UNIFORM_CURVE('',1,(#51,#58),.UNSPECIFIED.,.F.,.F.);",
        )
        .replace(
            "#55=DEFINITIONAL_REPRESENTATION('',(#54),#50);",
            "#55=(DEFINITIONAL_REPRESENTATION()REPRESENTATION('',(#54),#50)SHAPE_REPRESENTATION());",
        );
    let result = decode_source(source);

    assert!(result.ir().geometry.pcurves.iter().any(|pcurve| {
        matches!(
            &pcurve.geometry,
            cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs }
                if nurbs.degree() == 1
                    && nurbs.knots().as_slice() == [0.0, 0.0, 1.0, 1.0]
                    && nurbs.control_points().len() == 2
                    && nurbs.weights().is_none()
                    && !nurbs.periodic()
        )
    }));
    assert_valid(result.ir());
}

#[test]
fn direct_boundary_curve_builds_a_curve_bounded_surface() {
    for boundary_type in ["BOUNDARY_CURVE", "OUTER_BOUNDARY_CURVE"] {
        let source = format!(
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));\n\
#3=CARTESIAN_POINT('',(0.,0.,0.));\n\
#4=DIRECTION('',(0.,0.,1.));\n\
#5=DIRECTION('',(1.,0.,0.));\n\
#6=AXIS2_PLACEMENT_3D('',#3,#4,#5);\n\
#7=CIRCLE('',#6,5.);\n\
#8=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#7);\n\
#9={boundary_type}('',(#8),.F.);\n\
#10=PLANE('',#6);\n\
#11=CURVE_BOUNDED_SURFACE('bounded',#10,(#9),.F.);\n\
#12=GEOMETRIC_SET('',(#11));\n\
#13=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#12),#2);\n",
        );
        let result = decode_inline(&source);

        let boundary = result
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == "step:data:curve#9")
            .expect("boundary curve carrier");
        assert!(matches!(
            &boundary.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. })
                if segments.len() == 1 && segments[0].curve.as_str() == "step:data:curve#7"
        ));

        let bounded = result
            .ir()
            .geometry
            .procedural_surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "step:construction:curve_bounded_surface#11")
            .expect("curve-bounded surface");
        assert!(matches!(
            bounded.definition(),
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::CurveBounded { boundaries, .. }
                if boundaries == &[CurveId::mint("step:data:curve#9".to_owned()).expect("identity grammar")]
        ));
        assert!(!reports_loss(
            result.report(),
            "has invalid, cyclic, or unresolved segments"
        ));
        assert_valid(result.ir());
    }
}

#[test]
fn complex_surface_curve_pcurve_is_retained_by_curve_bounded_surface() {
    let source = include_str!("../../../../tests/fixtures/ap203_sheet.p21")
        .replace(
            "#36=COMPOSITE_CURVE('nested edge',(#33),.F.);",
            "#36=(BOUNDED_CURVE() CURVE() GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('nested edge') SURFACE_CURVE(#16,(#44),.PCURVE_S1.));",
        )
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#38=(GEOMETRIC_REPRESENTATION_CONTEXT(2) PARAMETRIC_REPRESENTATION_CONTEXT() REPRESENTATION_CONTEXT('uv','2D'));\n#39=CARTESIAN_POINT('',(0.,0.));\n#40=DIRECTION('',(1.,0.));\n#41=VECTOR('',#40,1.);\n#42=LINE('',#39,#41);\n#43=DEFINITIONAL_REPRESENTATION('',(#42),#38);\n#44=PCURVE('',#28,#43);\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = decode_source(source);

    let (boundaries, boundary_pcurves) = decoded
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find_map(|surface| {
            match surface.definition() {
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::CurveBounded {
                boundaries,
                boundary_pcurves,
                ..
            } => Some((boundaries, boundary_pcurves)),
            _ => None,
        }
        })
        .expect("curve-bounded surface");
    assert_eq!(
        boundaries,
        &[cadmpeg_ir::ids::CurveId::mint("step:data:curve#34").expect("identity grammar")]
    );
    assert!(
        decoded
            .ir()
            .geometry
            .pcurves
            .iter()
            .any(|pcurve| pcurve.id.as_str() == "step:data:pcurve#44"),
        "pcurves={:#?}, losses={:#?}",
        decoded.ir().geometry.pcurves,
        decoded.report().losses
    );
    assert_eq!(
        boundary_pcurves,
        &[cadmpeg_ir::ids::PcurveId::mint("step:data:pcurve#44").expect("identity grammar")]
    );
    assert_valid(decoded.ir());
}

#[test]
fn free_surface_curve_keeps_its_three_dimensional_basis_reachable() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#80=CARTESIAN_POINT('',(20.,0.,0.));\n#81=DIRECTION('',(1.,0.,0.));\n#82=VECTOR('',#81,1.);\n#83=LINE('',#80,#82);\n#84=SURFACE_CURVE('',#83,(#56),.PCURVE_S1.);\n#85=GEOMETRIC_SET('free surface curve',(#84));\nENDSEC;\nEND-ISO-10303-21;",
        );
    let result = decode_source(source.as_bytes());

    let basis = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "step:data:curve#83")
        .expect("surface-curve basis");
    assert_eq!(
        basis
            .source_object
            .as_ref()
            .map(|source| source.object_id.as_str()),
        Some("#84")
    );
    assert_carrier_reachable(result.ir(), "step:data:curve#83");
}

/// ISO 10303-42 gives the point `C + F(u²x + 2uy)` of a parabola at `u`, in the
/// plane and in space. The edge and its parameter curve share that `u`.
#[test]
fn a_parabola_pcurve_keeps_the_parameter_of_the_file() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#16=LINE('',#3,#13);", "#16=PARABOLA('',#70,2.5);")
        .replace("#54=LINE('',#51,#53);", "#54=PARABOLA('',#72,2.5);")
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#70=AXIS2_PLACEMENT_3D('',#71,#9,#12);\n#71=CARTESIAN_POINT('',(5.,2.5,0.));\n#72=AXIS2_PLACEMENT_2D('',#73,#74);\n#73=CARTESIAN_POINT('',(5.,2.5));\n#74=DIRECTION('',(0.,-1.));\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = decode_source(source);

    let pcurve = decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == "step:data:pcurve#56")
        .expect("the parabola");
    for (u, [x, y]) in [
        (-1.0, [0.0, 0.0]),
        (0.0, [5.0, 2.5]),
        (0.5, [7.5, 1.875]),
        (1.0, [10.0, 0.0]),
    ] {
        let point = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve.geometry,
            u,
        )
        .expect("a point of the parabola");
        assert!(
            (point.u - x).abs() < EPS_PCURVE_PARAMETERS
                && (point.v - y).abs() < EPS_PCURVE_PARAMETERS,
            "{point:?} at {u}, not {x}, {y}"
        );
    }
    assert_valid(decoded.ir());
}

/// The sheet in degrees with its first edge on the lower half of the circle of
/// radius 5 about (5, 0), and `carrier` as the parameter curve #54 of the edge.
/// The placement #72 of the plane has its origin at (5, 0).
fn half_circle_sheet_in_degrees(carrier: &str) -> DecodeResult {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "GLOBAL_UNIT_ASSIGNED_CONTEXT((#1))",
            "GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#83))",
        )
        .replace("#16=LINE('',#3,#13);", "#16=CIRCLE('',#70,5.);")
        .replace("#54=LINE('',#51,#53);", carrier)
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#70=AXIS2_PLACEMENT_3D('',#71,#9,#10);
#71=CARTESIAN_POINT('',(5.,0.,0.));
#72=AXIS2_PLACEMENT_2D('',#73,#52);
#73=CARTESIAN_POINT('',(5.,0.));
#80=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#81=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);
#82=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925199433),#80);
#83=(CONVERSION_BASED_UNIT('DEGREE',#82) NAMED_UNIT(#81) PLANE_ANGLE_UNIT());
ENDSEC;\nEND-ISO-10303-21;",
        );
    decode_source(source)
}

/// Fail unless #54 is a trim that keeps `range` of its basis in `same_sense`.
#[track_caller]
fn assert_kept_trim(decoded: &DecodeResult, range: [f64; 2], same_sense: bool) {
    let pcurve = decoded
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == "step:data:pcurve#56")
        .expect("the parameter curve of the edge");
    let PcurveGeometry::Trimmed(trimmed) = &pcurve.geometry else {
        panic!("the parameter curve is a trim");
    };
    for (kept, expected) in trimmed.parameter_range().endpoints().iter().zip(range) {
        assert!(
            (kept - expected).abs() < EPS_PCURVE_PARAMETERS,
            "{trimmed:?} keeps {kept}, not {expected}"
        );
    }
    assert_eq!(trimmed.same_sense(), same_sense, "{trimmed:?}");
}

/// A replica, a trim and an offset have the parameter of their basis, so a trim
/// of one on a circle states angles in the unit of the file.
#[test]
fn a_trim_of_a_curve_on_a_circle_reads_its_selects_as_angles() {
    use std::f64::consts::{PI, TAU};

    for basis in [
        "#75=CIRCLE('',#72,5.);",
        "#75=CURVE_REPLICA('',#76,#77);
#76=CIRCLE('',#78,5.);
#77=CARTESIAN_TRANSFORMATION_OPERATOR_2D('',#52,$,#73,1.);
#78=AXIS2_PLACEMENT_2D('',#51,#52);",
        "#75=TRIMMED_CURVE('',#76,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(360.)),.T.,.PARAMETER.);
#76=CIRCLE('',#72,5.);",
        "#75=OFFSET_CURVE_2D('',#76,1.,.F.);
#76=CIRCLE('',#72,6.);",
    ] {
        let decoded = half_circle_sheet_in_degrees(&format!(
            "#54=TRIMMED_CURVE('',#75,(PARAMETER_VALUE(180.)),(PARAMETER_VALUE(360.)),.T.,.PARAMETER.);
{basis}"
        ));
        assert_kept_trim(&decoded, [PI, TAU], true);
        assert_valid(decoded.ir());
    }
}

/// ISO 10303-42 measures the parameter of a trim from its first select, so the
/// outer trim of these names the lower half of the circle in each case.
#[test]
fn a_trim_of_a_trim_reads_its_selects_from_the_first_select_of_its_basis() {
    use std::f64::consts::{PI, TAU};

    for (inner, outer, same_sense) in [
        (
            "(90.)),(PARAMETER_VALUE(360.)),.T.",
            "(90.)),(PARAMETER_VALUE(270.)),.T.",
            true,
        ),
        (
            "(90.)),(PARAMETER_VALUE(360.)),.T.",
            "(270.)),(PARAMETER_VALUE(90.)),.F.",
            false,
        ),
        (
            "(400.)),(PARAMETER_VALUE(90.)),.F.",
            "(40.)),(PARAMETER_VALUE(220.)),.T.",
            false,
        ),
        (
            "(400.)),(PARAMETER_VALUE(90.)),.F.",
            "(220.)),(PARAMETER_VALUE(40.)),.F.",
            true,
        ),
    ] {
        let decoded = half_circle_sheet_in_degrees(&format!(
            "#54=TRIMMED_CURVE('',#75,(PARAMETER_VALUE{outer},.PARAMETER.);
#75=TRIMMED_CURVE('',#76,(PARAMETER_VALUE{inner},.PARAMETER.);
#76=CIRCLE('',#72,5.);"
        ));
        assert_kept_trim(&decoded, [PI, TAU], same_sense);
        assert_valid(decoded.ir());
    }
}
