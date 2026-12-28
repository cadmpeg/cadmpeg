// SPDX-License-Identifier: Apache-2.0
//! STEP B-rep, shell, face, and wire tests.

#![allow(clippy::default_trait_access)]

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_test_support::appearance::shown_color;

use crate::test_support::exchange::{decode_sheet, decode_source, written_step};
use crate::test_support::{assert_valid, reports_loss};
use crate::StepSchema;

#[test]
pub(crate) fn decode_and_write_singular_vertex_loops() {
    let bytes = include_bytes!("../../../../tests/fixtures/ap242_vertex_loop.p21");
    let result = decode_source(bytes);
    assert_eq!(result.ir().geometry.loops.len(), 2);
    assert!(result
        .ir()
        .geometry
        .loops
        .iter()
        .all(|loop_| loop_.singular_vertex().is_some()));
    assert_valid(result.ir());
    let encoded = written_step(result.ir(), StepSchema::Ap214).0;
    assert_eq!(encoded.matches("VERTEX_LOOP").count(), 2);
}

#[test]
pub(crate) fn decode_builds_a_valid_connected_sheet_brep() {
    use cadmpeg_ir::topology::{BodyKind, Sense};

    let bytes = include_bytes!("../../../../tests/fixtures/ap214_sheet.p21");
    let result = decode_source(bytes);

    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(result.ir().geometry.regions.len(), 1);
    assert_eq!(result.ir().geometry.shells.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 3);
    assert_eq!(result.ir().geometry.edges.len(), 3);
    assert!(result
        .ir()
        .geometry
        .edges
        .iter()
        .all(|edge| { edge.param_range().is_some_and(|range| range[0] < range[1]) }));
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    assert_eq!(result.ir().geometry.pcurves.len(), 1);
    assert_eq!(
        result
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| !coedge.pcurves.is_empty())
            .count(),
        1
    );
    assert!(
        matches!(result.ir().geometry.pcurves[0].geometry, cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line_pcurve)
                if {
                    let origin = line_pcurve.origin().as_raw();
        let direction = line_pcurve.direction().as_raw();
                    *origin == cadmpeg_ir::math::Point2::new(0.0, 0.0)
                        && *direction == cadmpeg_ir::math::Point2::new(1.0, 0.0)
                })
    );
    assert!(result
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.sense == Sense::Reversed));
    assert_eq!(result.ir().geometry.faces[0].sense, Sense::Reversed);
    assert!(result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .any(|binding| matches!(
            &binding.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Edge(_)
        )));
    assert_eq!(
        shown_color(result.ir(), &result.ir().geometry.faces[0].id),
        cadmpeg_ir::topology::Color::new(0.9, 0.1, 0.1, 1.0)
    );
    assert_eq!(result.ir().model.presentation_layers.len(), 1);
    assert_eq!(
        result.ir().model.presentation_layers[0].name,
        "machined faces"
    );
    assert!(matches!(
        result.ir().model.presentation_layers[0]
            .items
            .iter()
            .map(|item| &item.entity)
            .collect::<Vec<_>>()
            .as_slice(),
        [cadmpeg_ir::PresentationItem::Face { .. }]
    ));
    assert_valid(result.ir());

    let (output, report) = written_step(result.ir(), StepSchema::Ap214);
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.message.contains("coedge pcurve(s) use unsupported")));
    let roundtrip = decode_source(output);
    assert_eq!(roundtrip.ir().geometry.pcurves.len(), 1);
    assert_eq!(roundtrip.ir().geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(roundtrip.ir().model.presentation_layers.len(), 1);
    assert_eq!(
        roundtrip.ir().model.presentation_layers[0].name,
        "machined faces"
    );
    assert!(roundtrip
        .ir()
        .model
        .appearance_bindings
        .iter()
        .any(|binding| matches!(
            &binding.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Edge(_)
        )));
    assert_eq!(
        roundtrip
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| !coedge.pcurves.is_empty())
            .count(),
        1
    );
}

#[test]
pub(crate) fn decode_builds_a_valid_ap203_sheet_brep() {
    use cadmpeg_ir::topology::BodyKind;

    let bytes = include_bytes!("../../../../tests/fixtures/ap203_sheet.p21");
    let result = decode_source(bytes);

    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["schema"],
        "CONFIG_CONTROL_DESIGN"
    );
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.edges.len(), 3);
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    let composite = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "step:data:curve#34")
        .expect("outer composite curve");
    assert!(matches!(
        &composite.geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Composite {
            segments,
            self_intersect: Some(false)
        }) if segments.len() == 1
            && segments[0].curve.as_str() == "step:data:curve#36"
            && segments[0].same_sense
            && segments[0].transition
                == cadmpeg_ir::geometry::CompositeCurveTransition::ContSameGradient
    ));
    assert!(result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .any(|surface| matches!(
            surface.definition(),
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::CurveBounded {
                support,
                boundaries,
                implicit_outer: false,
                ..
            } if support.as_str() == "step:data:surface#28"
                && boundaries.as_slice() == [cadmpeg_ir::ids::CurveId::mint("step:data:curve#34").expect("identity grammar")]
        )));
    assert_valid(result.ir());

    let encoded = written_step(result.ir(), StepSchema::Ap214).0;
    let roundtrip = decode_source(encoded);
    assert!(roundtrip.ir().geometry.curves.iter().any(|curve| matches!(
        curve.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
    )));
}

#[test]
fn decode_builds_a_face_based_surface_model() {
    use cadmpeg_ir::topology::BodyKind;

    let result = decode_sheet(&[
        (
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=FACE_BASED_SURFACE_MODEL('',(#30));",
        ),
        (
            "#30=OPEN_SHELL('',(#29));",
            "#30=CONNECTED_FACE_SET('',(#29));",
        ),
    ]);

    assert_eq!(
        result.ir().geometry.bodies.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    assert_eq!(result.ir().geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !loss.message.contains("does not resolve to a complete")));
    assert_valid(result.ir());
}

#[test]
fn decode_builds_faceted_brep_polygon_loops() {
    use cadmpeg_ir::topology::BodyKind;

    let result = decode_sheet(&[
        (
            "#25=EDGE_LOOP('',(#22,#23,#24));",
            "#25=POLY_LOOP('',(#3,#4,#5,#3));",
        ),
        ("#30=OPEN_SHELL('',(#29));", "#30=CLOSED_SHELL('',(#29));"),
        (
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=FACETED_BREP('',#30);",
        ),
    ]);

    assert_eq!(
        result.ir().geometry.bodies.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    assert_eq!(result.ir().geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 3);
    let model = &result.ir().geometry;
    for edge in &model.edges {
        let curve = edge
            .curve()
            .expect("a poly loop segment has a line carrier");
        let curve = model
            .curves
            .iter()
            .find(|candidate| &candidate.id == curve)
            .expect("the carrier is in the model");
        assert!(matches!(
            curve.geometry.solved(),
            Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Line(_))
        ));
    }
    assert_valid(result.ir());
}

#[test]
fn sheet_root_salvages_independent_shells() {
    let decoded = decode_sheet(&[
        (
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33,#34));",
        ),
        (
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);\n#34=ORIENTED_OPEN_SHELL('',*,#99,.T.);\n#99=UNSUPPORTED_SHELL('',());",
        ),
    ]);

    assert_eq!(
        decoded.ir().geometry.bodies.len(),
        1,
        "{:#?}",
        decoded.report().losses
    );
    let shells = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.message.contains("does not resolve: shell carrier #34"))
        .collect::<Vec<_>>();
    let [shell] = shells.as_slice() else {
        panic!("one give-up names the shell: {shells:#?}");
    };
    assert_eq!(
        shell.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    assert_valid(decoded.ir());
}

#[test]
fn decode_builds_a_sheet_from_a_geometric_surface_set() {
    use cadmpeg_ir::topology::BodyKind;

    let bytes = include_bytes!("../../../../tests/fixtures/ap242_geometric_set.p21");
    let result = decode_source(bytes);

    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(matches!(
        result.ir().geometry.faces[0].loops,
        cadmpeg_ir::topology::FaceLoops::Classified { .. }
    ));
    assert_eq!(result.ir().geometry.coedges.len(), 1);
    assert_eq!(
        result.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        Some([0.0, std::f64::consts::TAU])
    );
    assert_eq!(
        result.ir().geometry.faces[0].surface.as_str(),
        "step:data:surface#11"
    );
    assert_valid(result.ir());
}

#[test]
fn curve_bounded_surface_boundaries_take_the_winding_of_their_role() {
    use cadmpeg_ir::topology::Sense;

    let mut source = include_str!("../../../../tests/fixtures/ap242_geometric_set.p21")
        .replace(
            "#9=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#7);",
            "#9=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.F.,#7);",
        )
        .replace(
            "#10=(BOUNDARY_CURVE() ",
            "#10=(BOUNDARY_CURVE() OUTER_BOUNDARY_CURVE() ",
        )
        .replace(
            "#11=CURVE_BOUNDED_SURFACE('disc',#8,(#10),.F.);",
            "#11=CURVE_BOUNDED_SURFACE('ring',#8,(#10,#16),.F.);",
        );
    let end = source.rfind("ENDSEC;").expect("STEP data section end");
    source.insert_str(
        end,
        "#14=CIRCLE('',#6,2.);\n#15=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#14);\n#16=BOUNDARY_CURVE('hole',(#15),.F.);\n",
    );
    let result = decode_source(source);
    let model = &result.ir().geometry;
    let face = &model.faces[0];
    let cadmpeg_ir::topology::FaceLoops::Classified { outer, .. } = &face.loops else {
        panic!("the outer boundary curve is the outer loop");
    };
    assert_eq!(face.loops.stated().count(), 2);
    for coedge in &model.coedges {
        let expected = if &coedge.owner_loop == outer {
            Sense::Forward
        } else {
            Sense::Reversed
        };
        assert_eq!(coedge.sense, expected, "{}", coedge.id);
    }
    assert_valid(result.ir());
}

fn unflagged_ring(support: &str, extra: &str) -> cadmpeg_ir::codec::DecodeResult {
    let mut source = include_str!("../../../../tests/fixtures/ap242_geometric_set.p21").replace(
        "#11=CURVE_BOUNDED_SURFACE('disc',#8,(#10),.F.);",
        &format!("#11=CURVE_BOUNDED_SURFACE('ring',{support},(#16,#10),.F.);"),
    );
    let end = source.rfind("ENDSEC;").expect("STEP data section end");
    source.insert_str(
        end,
        &format!(
            "#14=CIRCLE('',#6,2.);\n#15=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#14);\n#16=BOUNDARY_CURVE('hole',(#15),.F.);\n{extra}"
        ),
    );
    decode_source(source)
}

#[test]
fn a_curve_bounded_surface_whose_boundary_does_not_close_is_a_partial_face() {
    let mut source = include_str!("../../../../tests/fixtures/ap242_geometric_set.p21").replace(
        "#11=CURVE_BOUNDED_SURFACE('disc',#8,(#10),.F.);",
        "#11=CURVE_BOUNDED_SURFACE('ring',#21,(#10,#16),.F.);",
    );
    let end = source.rfind("ENDSEC;").expect("STEP data section end");
    source.insert_str(
        end,
        "#14=CIRCLE('',#6,2.);
#22=TRIMMED_CURVE('',#14,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);
         #15=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#22);
#16=BOUNDARY_CURVE('open',(#15),.F.);
         #17=CARTESIAN_POINT('',(-10.,-10.,0.));
#18=CARTESIAN_POINT('',(10.,-10.,0.));
         #19=CARTESIAN_POINT('',(-10.,10.,0.));
#20=CARTESIAN_POINT('',(10.,10.,0.));
         #21=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#17,#19),(#18,#20)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);
",
    );
    let result = decode_source(source);
    let faces = &result.ir().geometry.faces;
    assert_eq!(faces.len(), 1);
    assert_eq!(
        faces[0].loops,
        cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops: Vec::new() }
    );
    assert!(result.ir().geometry.loops.is_empty());
    let face_id = faces[0].id.as_str();
    let unresolved = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::StepLossCode::TopologyFaceBoundaryUnstated.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        unresolved,
        [format!(
            "CURVE_BOUNDED_SURFACE #11 boundary #16 does not resolve to a closed loop: face {face_id} is stated partial"
        )]
    );
}

#[test]
fn an_unflagged_boundary_enclosing_the_largest_area_is_the_outer_loop() {
    let result = unflagged_ring("#8", "");
    let model = &result.ir().geometry;
    let cadmpeg_ir::topology::FaceLoops::Classified { outer, .. } = &model.faces[0].loops else {
        panic!("the largest boundary is the outer loop");
    };
    let outer_edge = model
        .coedges
        .iter()
        .find(|coedge| &coedge.owner_loop == outer)
        .map(|coedge| &coedge.edge)
        .expect("outer coedge");
    let curve = model
        .edges
        .iter()
        .find(|edge| &edge.id == outer_edge)
        .and_then(|edge| edge.curve())
        .expect("outer edge curve");
    assert_eq!(curve.as_str(), "step:data:curve#7");
}

#[test]
fn unmeasured_unflagged_boundaries_stay_unclassified() {
    let result = unflagged_ring(
        "#21",
        "#17=CARTESIAN_POINT('',(-10.,-10.,0.));\n#18=CARTESIAN_POINT('',(10.,-10.,0.));\n\
         #19=CARTESIAN_POINT('',(-10.,10.,0.));\n#20=CARTESIAN_POINT('',(10.,10.,0.));\n\
         #21=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#17,#19),(#18,#20)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);\n",
    );
    let face = &result.ir().geometry.faces[0];
    assert!(matches!(
        face.loops,
        cadmpeg_ir::topology::FaceLoops::Unspecified { .. }
    ));
    assert_eq!(face.loops.stated().count(), 2);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code.local_code() == "decode.warning"
            && loss.message.contains("left its 2 boundaries unclassified")
    }));
}

#[test]
fn a_sole_unflagged_boundary_is_the_outer_boundary() {
    let square = |min: f64, max: f64| {
        vec![
            cadmpeg_ir::math::Point2::new(min, min),
            cadmpeg_ir::math::Point2::new(max, min),
            cadmpeg_ir::math::Point2::new(max, max),
            cadmpeg_ir::math::Point2::new(min, max),
        ]
    };
    assert_eq!(
        crate::reader::topology::outer_boundary_by_containment(
            &[(1, Vec::new(), false, None, None)],
            [None, None],
        ),
        Some(0)
    );
    assert_eq!(
        crate::reader::topology::outer_boundary_by_containment(
            &[
                (1, Vec::new(), false, Some(1.0), Some(square(1.0, 2.0))),
                (2, Vec::new(), false, Some(-4.0), Some(square(0.0, 4.0))),
            ],
            [None, None],
        ),
        Some(1)
    );
    assert_eq!(
        crate::reader::topology::outer_boundary_by_containment(
            &[
                (1, Vec::new(), false, Some(4.0), Some(square(0.0, 4.0))),
                (2, Vec::new(), false, None, None),
            ],
            [None, None],
        ),
        None
    );
}

#[test]
fn complex_geometric_set_representation_uses_its_named_items() {
    use cadmpeg_ir::topology::BodyKind;

    let mut source = include_str!("../../../../tests/fixtures/ap242_geometric_set.p21")
    .replace(
        "#12=GEOMETRIC_SET('',(#11));",
        "#12=GEOMETRIC_SET('',(#11,#14,#15));",
    )
    .replace(
        "#13=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#12),#2);",
        "#13=(GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION() REPRESENTATION('',(#12),#2) SHAPE_REPRESENTATION());",
    );
    let end = source.rfind("ENDSEC;").expect("STEP data section end");
    source.insert_str(
        end,
        "#14=(CIRCLE('',#6,5.) CURVE() GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('free circle'));\n#15=UNSUPPORTED_ITEM('');\n",
    );
    let result = decode_source(source);

    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    let free_circle = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "step:data:curve#14")
        .expect("free complex representation member");
    assert_eq!(
        crate::test_support::carrier_name(result.ir(), free_circle.id.as_str()),
        Some("free circle")
    );
    assert!(reports_loss(result.report(), "GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION #13 omitted unsupported or unresolved member(s): #15"));
    assert_valid(result.ir());
}

#[test]
pub(crate) fn reader_recovers_a_valid_solid_from_writer_output() {
    use cadmpeg_ir::topology::BodyKind;

    let source = unit_cube().expect("unit cube fixture is admitted");
    let bytes = written_step(&source, StepSchema::Ap214).0;
    let result = decode_source(bytes);

    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(result.ir().geometry.faces.len(), 6);
    assert_eq!(result.ir().geometry.edges.len(), 12);
    assert_eq!(result.ir().geometry.vertices.len(), 8);
    assert_valid(result.ir());
}

#[test]
fn geometrically_bounded_surface_representation_skips_placement_without_warning() {
    let source = include_str!("../../../../tests/fixtures/ap242_geometric_set.p21").replace(
        "#13=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#12),#2);",
        "#13=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#6,#12),#2);",
    );
    let result = decode_source(source);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(
        !reports_loss(result.report(), "skipped non-set member"),
        "placement member #6 should not warn: {:#?}",
        result.report().losses
    );
    assert_valid(result.ir());
}

#[test]
fn curve_bounded_surface_on_trimmed_revolved_support_classifies_outer_loop() {
    let source = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('trimmed revolved curve-bounded'),'2;1');\nFILE_NAME('trimmed-rev','2026-08-18T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n#2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n#3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('model','3D'));\n#10=CARTESIAN_POINT('',(10.,0.,0.));\n#11=CARTESIAN_POINT('',(10.,0.,10.));\n#12=B_SPLINE_CURVE_WITH_KNOTS('',1,(#10,#11),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#13=CARTESIAN_POINT('',(0.,0.,0.));\n#14=DIRECTION('',(0.,0.,1.));\n#15=AXIS1_PLACEMENT('',#13,#14);\n#16=SURFACE_OF_REVOLUTION('',#12,#15);\n#17=RECTANGULAR_TRIMMED_SURFACE('',#16,0.,3.141592653589793,0.,1.,.T.,.T.);\n#20=CARTESIAN_POINT('',(10.,0.,0.));\n#21=CARTESIAN_POINT('',(0.,10.,0.));\n#22=CARTESIAN_POINT('',(-10.,0.,0.));\n#23=CARTESIAN_POINT('',(-10.,0.,10.));\n#24=CARTESIAN_POINT('',(0.,10.,10.));\n#25=CARTESIAN_POINT('',(10.,0.,10.));\n#26=DIRECTION('',(1.,0.,0.));\n#27=AXIS2_PLACEMENT_3D('',#13,#14,#26);\n#28=CIRCLE('',#27,10.);\n#29=TRIMMED_CURVE('',#28,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(3.141592653589793)),.T.,.PARAMETER.);\n#30=CARTESIAN_POINT('',(0.,0.,10.));\n#31=AXIS2_PLACEMENT_3D('',#30,#14,#26);\n#32=CIRCLE('',#31,10.);\n#33=TRIMMED_CURVE('',#32,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(3.141592653589793)),.T.,.PARAMETER.);\n#34=B_SPLINE_CURVE_WITH_KNOTS('',1,(#22,#23),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#35=B_SPLINE_CURVE_WITH_KNOTS('',1,(#25,#20),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#36=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#29);\n#37=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#34);\n#38=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.F.,#33);\n#39=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#35);\n#40=BOUNDARY_CURVE('outer',(#36,#37,#38,#39),.F.);\n#41=CARTESIAN_POINT('',(0.,0.,4.));\n#42=AXIS2_PLACEMENT_3D('',#41,#14,#26);\n#43=CIRCLE('',#42,10.);\n#44=TRIMMED_CURVE('',#43,(PARAMETER_VALUE(1.)),(PARAMETER_VALUE(2.)),.T.,.PARAMETER.);\n#45=CARTESIAN_POINT('',(0.,0.,6.));\n#46=AXIS2_PLACEMENT_3D('',#45,#14,#26);\n#47=CIRCLE('',#46,10.);\n#48=TRIMMED_CURVE('',#47,(PARAMETER_VALUE(1.)),(PARAMETER_VALUE(2.)),.T.,.PARAMETER.);\n#49=CARTESIAN_POINT('',(5.403023058681398,8.414709848078965,4.));\n#50=CARTESIAN_POINT('',(-4.161468365471424,9.092974268256818,4.));\n#51=CARTESIAN_POINT('',(-4.161468365471424,9.092974268256818,6.));\n#52=CARTESIAN_POINT('',(5.403023058681398,8.414709848078965,6.));\n#53=B_SPLINE_CURVE_WITH_KNOTS('',1,(#50,#51),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#54=B_SPLINE_CURVE_WITH_KNOTS('',1,(#52,#49),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#55=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#44);\n#56=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#53);\n#57=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.F.,#48);\n#58=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#54);\n#59=BOUNDARY_CURVE('inner',(#55,#56,#57,#58),.F.);\n#60=CURVE_BOUNDED_SURFACE('patch',#17,(#59,#40),.F.);\n#61=GEOMETRIC_SET('',(#60));\n#62=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#61),#3);\nENDSEC;\nEND-ISO-10303-21;\n";
    let result = decode_source(source);
    let face = &result.ir().geometry.faces[0];
    assert!(
        matches!(
            face.loops,
            cadmpeg_ir::topology::FaceLoops::Classified { .. }
        ),
        "expected classified loops, got {:?}; losses={:#?}",
        face.loops,
        result.report().losses
    );
    assert!(!reports_loss(
        result.report(),
        "left its 2 boundaries unclassified"
    ));
    assert_valid(result.ir());
}

/// A patch of `support`, a cylinder of radius 10 about the z axis whose seam is
/// the line above the x axis. The patch and the hole in it cross the seam.
fn patch_across_a_seam(support: &str) -> String {
    let corner = |angle: f64, z: f64| {
        let (sine, cosine) = angle.sin_cos();
        format!(
            "CARTESIAN_POINT('',({:?},{:?},{z:?}))",
            10.0 * cosine,
            10.0 * sine
        )
    };
    let boundary = |id: usize, half: f64, [low, high]: [f64; 2]| {
        let quarter = std::f64::consts::FRAC_PI_2;
        let range = [quarter - half, quarter + half];
        let arc = |id: usize, z: f64| {
            format!(
                "#{id}=CARTESIAN_POINT('',(0.,0.,{z:?}));\n\
                 #{}=AXIS2_PLACEMENT_3D('',#{id},#5,#7);\n\
                 #{}=CIRCLE('',#{},10.);\n\
                 #{}=TRIMMED_CURVE('',#{},(PARAMETER_VALUE({:?})),(PARAMETER_VALUE({:?})),.T.,.PARAMETER.);\n",
                id + 1, id + 2, id + 1, id + 3, id + 2, range[0], range[1]
            )
        };
        let side = |id: usize, angle: f64, from: f64, to: f64| {
            format!(
                "#{id}={};\n#{}={};\n\
                 #{}=B_SPLINE_CURVE_WITH_KNOTS('',1,(#{id},#{}),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n",
                corner(angle, from), id + 1, corner(angle, to), id + 2, id + 1
            )
        };
        let segment = |at: usize, sense: &str, curve: usize| {
            format!("#{at}=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.{sense}.,#{curve});\n")
        };
        [
            arc(id, low),
            arc(id + 4, high),
            side(id + 8, half, low, high),
            side(id + 11, -half, high, low),
            segment(id + 14, "T", id + 3),
            segment(id + 15, "T", id + 10),
            segment(id + 16, "F", id + 7),
            segment(id + 17, "T", id + 13),
            format!(
                "#{}=BOUNDARY_CURVE('',(#{},#{},#{},#{}),.F.);\n",
                id + 18,
                id + 14,
                id + 15,
                id + 16,
                id + 17
            ),
        ]
        .concat()
    };
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\n\
         FILE_NAME('','2026-08-18T00:00:00',(''),(''),'','','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\nENDSEC;\nDATA;\n\
         #1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('','3D'));\n\
         #4=CARTESIAN_POINT('',(0.,0.,0.));\n#5=DIRECTION('',(0.,0.,1.));\n\
         #6=DIRECTION('',(1.,0.,0.));\n#7=DIRECTION('',(0.,-1.,0.));\n\
         #8=AXIS2_PLACEMENT_3D('',#4,#5,#6);\n{support}{}{}\
         #80=CURVE_BOUNDED_SURFACE('',#19,(#68,#38),.F.);\n#81=GEOMETRIC_SET('',(#80));\n\
         #82=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#81),#3);\n\
         ENDSEC;\nEND-ISO-10303-21;\n",
        boundary(20, 1.0, [0.0, 10.0]),
        boundary(50, 0.5, [4.0, 6.0]),
    )
}

#[test]
fn a_curve_bounded_surface_across_a_seam_classifies_its_outer_loop() {
    for support in [
        "#10=CIRCLE('',#8,10.);\n#11=VECTOR('',#5,1.);\n\
         #19=SURFACE_OF_LINEAR_EXTRUSION('',#10,#11);\n",
        "#10=CIRCLE('',#8,9.);\n#11=VECTOR('',#5,1.);\n\
         #12=SURFACE_OF_LINEAR_EXTRUSION('',#10,#11);\n\
         #19=OFFSET_SURFACE('',#12,1.,.F.);\n",
    ] {
        let result = decode_source(patch_across_a_seam(support).as_bytes());
        let ir = result.ir();
        let cadmpeg_ir::topology::FaceLoops::Classified { outer, inner } =
            &ir.geometry.faces[0].loops
        else {
            panic!("{support}: {:#?}", result.report().losses);
        };
        assert!(outer.as_str().contains("#38"), "{outer:?}");
        assert_eq!(inner.len(), 1);
        assert_valid(ir);
    }
}

#[test]
fn curve_bounded_surface_disjoint_boundaries_stay_unspecified() {
    let source = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('disjoint curve-bounded'),'2;1');\nFILE_NAME('disjoint-cb','2026-08-18T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n#2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n#3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('model','3D'));\n#4=CARTESIAN_POINT('',(0.,0.,0.));\n#5=DIRECTION('',(0.,0.,1.));\n#6=DIRECTION('',(1.,0.,0.));\n#7=AXIS2_PLACEMENT_3D('',#4,#5,#6);\n#8=PLANE('',#7);\n#10=CARTESIAN_POINT('',(0.,0.,0.));\n#11=CARTESIAN_POINT('',(10.,0.,0.));\n#12=CARTESIAN_POINT('',(10.,10.,0.));\n#13=CARTESIAN_POINT('',(0.,10.,0.));\n#14=B_SPLINE_CURVE_WITH_KNOTS('',1,(#10,#11),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#15=B_SPLINE_CURVE_WITH_KNOTS('',1,(#11,#12),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#16=B_SPLINE_CURVE_WITH_KNOTS('',1,(#12,#13),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#17=B_SPLINE_CURVE_WITH_KNOTS('',1,(#13,#10),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#18=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#14);\n#19=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#15);\n#20=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#16);\n#21=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#17);\n#22=BOUNDARY_CURVE('a',(#18,#19,#20,#21),.F.);\n#30=CARTESIAN_POINT('',(20.,0.,0.));\n#31=CARTESIAN_POINT('',(22.,0.,0.));\n#32=CARTESIAN_POINT('',(22.,2.,0.));\n#33=CARTESIAN_POINT('',(20.,2.,0.));\n#34=B_SPLINE_CURVE_WITH_KNOTS('',1,(#30,#31),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#35=B_SPLINE_CURVE_WITH_KNOTS('',1,(#31,#32),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#36=B_SPLINE_CURVE_WITH_KNOTS('',1,(#32,#33),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#37=B_SPLINE_CURVE_WITH_KNOTS('',1,(#33,#30),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n#38=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#34);\n#39=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#35);\n#40=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#36);\n#41=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#37);\n#42=BOUNDARY_CURVE('b',(#38,#39,#40,#41),.F.);\n#50=CURVE_BOUNDED_SURFACE('patch',#8,(#22,#42),.F.);\n#51=GEOMETRIC_SET('',(#50));\n#52=GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION('',(#51),#3);\nENDSEC;\nEND-ISO-10303-21;\n";
    let result = decode_source(source);
    let face = &result.ir().geometry.faces[0];
    assert!(
        matches!(
            face.loops,
            cadmpeg_ir::topology::FaceLoops::Unspecified { .. }
        ),
        "expected unspecified loops for disjoint boundaries, got {:?}",
        face.loops
    );
    assert!(reports_loss(
        result.report(),
        "left its 2 boundaries unclassified"
    ));
}
