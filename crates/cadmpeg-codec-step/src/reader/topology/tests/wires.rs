// SPDX-License-Identifier: Apache-2.0
//! STEP B-rep, shell, face, and wire tests.

#![allow(clippy::default_trait_access)]

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_source;
use crate::test_support::exchange::equivalent_seam_source;
use crate::test_support::has_loss;
use crate::test_support::{assert_valid, reports_loss, retains_record};

#[test]
fn base_edges_without_curve_carriers_remain_topological_edges() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#19=EDGE_CURVE('',#6,#7,#57,.T.);", "#19=EDGE('',#6,#7);")
        .replace("#20=EDGE_CURVE('',#7,#8,#17,.T.);", "#20=EDGE('',#7,#8);")
        .replace("#21=EDGE_CURVE('',#8,#6,#18,.T.);", "#21=EDGE('',#8,#6);")
        .replace("#16=LINE('',#3,#13);", "#16=UNSUPPORTED_CURVE('',());")
        .replace("#17=LINE('',#4,#14);", "#17=UNSUPPORTED_CURVE('',());")
        .replace("#18=LINE('',#5,#15);", "#18=UNSUPPORTED_CURVE('',());")
        .replace(
            "#57=SURFACE_CURVE('',#16,(#56),.PCURVE_S1.);",
            "#57=UNSUPPORTED_CURVE('',());",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    assert!(decoded
        .ir()
        .geometry
        .edges
        .iter()
        .all(|edge| edge.curve().is_none()));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::EdgeNoSurfaceOrCurveForPcurve.kind(),
        &["edge #19 has no decoded surface or curve carrier"]
    ));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["STEP edge #19 has no 3D curve carrier"]
    ));
    assert_valid(decoded.ir());
}

#[test]
fn unresolved_vertex_point_does_not_enter_a_topology_draft() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21").replace(
        "#3=CARTESIAN_POINT('',(0.,0.,0.));",
        "#3=UNSUPPORTED_POINT('',());",
    );
    let decoded = decode_source(source);

    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded.ir().geometry.vertices.is_empty());
    assert!(reports_loss(
        decoded.report(),
        "VERTEX_POINT #6 has unresolved point carrier #3"
    ));
    assert_valid(decoded.ir());
}

#[test]
fn shell_wire_edge_applies_edge_and_occurrence_sense() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=SHELL_BASED_WIREFRAME_MODEL('',(#33));",
        )
        .replace(
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            "#33=WIRE_SHELL('',(#25));",
        )
        .replace(
            "#19=EDGE_CURVE('',#6,#7,#57,.T.);",
            "#19=EDGE_CURVE('',#6,#7,#57,.F.);",
        );
    let decoded = decode_source(source);

    let first = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str().contains("19-wire-31-33-22-0"))
        .expect("first wire edge");
    assert_eq!(
        first.ends.as_ref().unwrap().start.as_str(),
        "step:data:vertex#7-wire-31-shell-33"
    );
    assert_eq!(
        first.ends.as_ref().unwrap().end.as_str(),
        "step:data:vertex#6-wire-31-shell-33"
    );
}

/// A wire edge has no sense of its own: its ends follow its curve, so a use
/// against the curve does not name the other part of a circle.
#[test]
fn a_reversed_use_in_a_wire_shell_keeps_the_arc_of_the_edge() {
    let mut source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#17=LINE('',#4,#14);", "#17=CIRCLE('',#27,10.);")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=SHELL_BASED_WIREFRAME_MODEL('',(#33));",
        )
        .replace(
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            "#33=WIRE_SHELL('',(#25));",
        )
        .replace("(#22,#23,#24)", "(#24,#23,#22)");
    for (use_, edge) in [(22, 19), (23, 20), (24, 21)] {
        source = source.replace(
            &format!("#{use_}=ORIENTED_EDGE('',*,*,#{edge},.T.);"),
            &format!("#{use_}=ORIENTED_EDGE('',*,*,#{edge},.F.);"),
        );
    }
    let decoded = decode_source(source);

    let arc = (decoded.ir().geometry.edges.iter())
        .find(|edge| edge.id.as_str().contains("#20-wire"))
        .expect("the arc");
    let ends = arc.ends.as_ref().expect("two ends");
    assert!(ends.start.as_str().contains("#7-"), "{ends:?}");
    assert!(ends.end.as_str().contains("#8-"), "{ends:?}");
    let [start, end] = arc.param_range().expect("a range").get();
    assert!((end - start - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    assert_valid(decoded.ir());
}

/// An oriented edge that an edge set lists, also one of an oriented edge, turns
/// the direction of the edge and not that of its curve.
#[test]
fn a_reversed_use_in_an_edge_set_keeps_the_arc_of_the_edge() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#17=LINE('',#4,#14);", "#17=CIRCLE('',#27,10.);")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=EDGE_BASED_WIREFRAME_MODEL('',(#70));",
        );
    for (members, listed) in [
        ("#71=ORIENTED_EDGE('',*,*,#20,.F.);", 71),
        (
            "#71=ORIENTED_EDGE('',*,*,#20,.F.);\n#72=ORIENTED_EDGE('',*,*,#71,.T.);",
            72,
        ),
        (
            "#71=ORIENTED_EDGE('',*,*,#20,.F.);\n#72=ORIENTED_EDGE('',*,*,#71,.F.);",
            72,
        ),
    ] {
        let decoded = decode_source(source.replace(
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            &format!("#70=CONNECTED_EDGE_SET('',(#{listed}));\n{members}"),
        ));

        let [arc] = &decoded.ir().geometry.edges[..] else {
            panic!("one edge: {:?}", decoded.ir().geometry.edges);
        };
        let ends = arc.ends.as_ref().expect("two ends");
        assert!(ends.start.as_str().contains("#7-"), "{members}: {ends:?}");
        assert!(ends.end.as_str().contains("#8-"), "{members}: {ends:?}");
        let [start, end] = arc.param_range().expect("a range").get();
        assert!((end - start - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
        assert_valid(decoded.ir());
    }
}

#[test]
fn disconnected_edge_loop_is_not_committed() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21").replace(
        "#19=EDGE_CURVE('',#6,#7,#57,.T.);",
        "#19=EDGE_CURVE('',#6,#8,#57,.T.);",
    );
    let decoded = decode_source(source);

    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(retains_record(
        decoded.ir(),
        "step:data:shell_based_surface_model#31"
    ));
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !loss.message.contains("conflicts with decoded topology")));
}

#[test]
fn single_edge_loop_must_close_at_its_endpoint() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21").replace(
        "#25=EDGE_LOOP('',(#22,#23,#24));",
        "#25=EDGE_LOOP('',(#22));",
    );
    let decoded = decode_source(source);

    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(reports_loss(
        decoded.report(),
        "STEP topology root #31 rejected: edge loop continuity #25"
    ));
}

#[test]
fn seam_edge_preserves_its_explicit_pcurve_reference() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#22=ORIENTED_EDGE('',*,*,#19,.T.);",
            "#22=SEAM_EDGE('',*,*,#19,.T.,#56);",
        )
        .replace(
            "#57=SURFACE_CURVE('',#16,(#56),.PCURVE_S1.);",
            "#57=SEAM_CURVE('',#16,(#56),.PCURVE_S1.);",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded.ir().geometry.coedges.iter().any(|coedge| {
        coedge
            .pcurves
            .iter()
            .any(|use_| use_.pcurve.as_str() == "step:data:pcurve#56")
    }));
    assert_valid(decoded.ir());
}

#[test]
fn seam_edge_does_not_guess_an_unlisted_pcurve_reference() {
    let source = equivalent_seam_source()
        .replace(
            "#22=ORIENTED_EDGE('',*,*,#19,.T.);",
            "#22=SEAM_EDGE('',*,*,#19,.T.,#75);",
        )
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#72=CARTESIAN_POINT('',(0.,0.));\n#73=LINE('',#72,#53);\n#74=DEFINITIONAL_REPRESENTATION('',(#73),#50);\n#75=PCURVE('',#28,#74);\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = decode_source(source);

    assert!(decoded.ir().geometry.coedges.iter().all(|coedge| {
        coedge
            .pcurves
            .iter()
            .all(|use_| use_.pcurve.as_str() != "step:data:pcurve#75")
    }));
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == StepLossCode::SeamEdgePcurveUnresolved.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Warning
    }));
    assert_valid(decoded.ir());
}

#[test]
fn seam_edge_rejects_an_explicit_pcurve_outside_its_curve() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#22=ORIENTED_EDGE('',*,*,#19,.T.);",
            "#22=SEAM_EDGE('',*,*,#19,.T.,#75);",
        )
        .replace(
            "#57=SURFACE_CURVE('',#16,(#56),.PCURVE_S1.);",
            "#57=SEAM_CURVE('',#16,(#56),.PCURVE_S1.);",
        )
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#72=CARTESIAN_POINT('',(0.,0.));\n#73=LINE('',#72,#53);\n#74=DEFINITIONAL_REPRESENTATION('',(#73),#50);\n#75=PCURVE('',#28,#74);\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = decode_source(source);

    assert!(decoded.ir().geometry.coedges.iter().all(|coedge| {
        coedge
            .pcurves
            .iter()
            .all(|use_| use_.pcurve.as_str() != "step:data:pcurve#75")
    }));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::SeamEdgePcurveUnresolved.kind(),
        &["SEAM_EDGE #22", "belongs to its edge curve"]
    ));
    assert_valid(decoded.ir());
}

#[test]
fn surface_curve_without_a_basis_keeps_a_curve_less_edge_and_reports_loss() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#16=LINE('',#3,#13);", "#16=UNSUPPORTED_CURVE('',());")
        .replace(
            "#57=SURFACE_CURVE('',#16,(#56),.PCURVE_S1.);",
            "#57=SURFACE_CURVE('',*,(#56),.PCURVE_S1.);",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == "step:data:edge#19")
        .is_some_and(|edge| edge.curve().is_none()));
    assert!(reports_loss(
        decoded.report(),
        "STEP edge curve #19: surface-curve #57 has no resolvable basis"
    ));
    assert_valid(decoded.ir());
}

#[test]
fn subedge_inherits_parent_edge_geometry_without_losing_topology() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#19=EDGE_CURVE('',#6,#7,#57,.T.);",
            "#19=(EDGE('',#6,#7) SUBEDGE('',#58));",
        )
        .replace(
            "#57=SURFACE_CURVE('',#16,(#56),.PCURVE_S1.);",
            "#57=SURFACE_CURVE('',#18,(#56),.PCURVE_S1.);\n#58=EDGE_CURVE('',#6,#7,#18,.F.);",
        )
        .replace(
            "#20=EDGE_CURVE('',#7,#8,#17,.T.);",
            "#20=EDGE_CURVE('',#7,#8,#16,.T.);",
        )
        .replace(
            "#21=EDGE_CURVE('',#8,#6,#18,.T.);",
            "#21=EDGE_CURVE('',#8,#6,#17,.T.);",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded.ir().geometry.edges.iter().any(|edge| {
        edge.id.as_str() == "step:data:edge#19"
            && edge
                .curve()
                .is_some_and(|curve| curve.as_str() == "step:data:curve#18")
    }));
    assert!(decoded
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown arena")
        .iter()
        .all(|record| record.id.as_str() != "step:data:subedge#19"));
    assert_valid(decoded.ir());
}

#[test]
fn shell_based_wireframe_model_owns_wire_shell_edges() {
    use cadmpeg_ir::topology::BodyKind;

    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=SHELL_BASED_WIREFRAME_MODEL('',(#33));",
        )
        .replace(
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            "#33=WIRE_SHELL('',(#25));",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::Wire);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    assert_valid(decoded.ir());
}

#[test]
fn a_wireframe_model_whose_shells_all_fail_drops_them_with_it() {
    let model = "#31=SHELL_BASED_WIREFRAME_MODEL('',(#33));";
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#31=SHELL_BASED_SURFACE_MODEL('',(#33));", model)
        .replace(
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            "#33=WIRE_SHELL('',(#26));",
        );
    let head = format!(
        "part data_record stream=\"\" offset={} length={} record=",
        source.find(model).expect("the model"),
        model.len()
    );
    let decoded = decode_source(source);

    assert!(decoded.ir().geometry.bodies.is_empty());
    let charges = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .collect::<Vec<_>>();
    let [charge] = charges.as_slice() else {
        panic!("one charge: {charges:#?}");
    };
    assert_eq!(
        charge.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    // The wire shell drops with the model and has no charge of its own. The
    // charge names it by the shell id that the model mints for it.
    assert!(charge.message.starts_with(&head), "{}", charge.message);
    assert!(
        charge.message.ends_with("; dropped=[step:data:shell#33]"),
        "{}",
        charge.message
    );
}

#[test]
fn shell_based_wireframe_model_retains_vertex_shells() {
    use cadmpeg_ir::topology::BodyKind;

    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=SHELL_BASED_WIREFRAME_MODEL('',(#33));",
        )
        .replace(
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            "#33=VERTEX_SHELL('',#34);\n#34=VERTEX_LOOP('',#6);",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::Wire);
    assert_eq!(decoded.ir().geometry.shells[0].free_vertices().count(), 1);
    assert_valid(decoded.ir());
}

#[test]
fn connected_edge_sub_set_is_accepted_as_a_wire_boundary() {
    use cadmpeg_ir::topology::BodyKind;

    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=EDGE_BASED_WIREFRAME_MODEL('',(#33));",
        )
        .replace(
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            "#33=CONNECTED_EDGE_SUB_SET('',(#19,#20,#21),#34);\n#34=CONNECTED_EDGE_SET('',(#19,#20,#21));",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::Wire);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    assert!(!reports_loss(decoded.report(), "has no resolvable parent"));
    assert!(retains_record(
        decoded.ir(),
        "step:data:connected_edge_set#34"
    ));
    assert_valid(decoded.ir());
}

#[test]
fn connected_edge_sub_set_keeps_topology_when_parent_is_invalid() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=EDGE_BASED_WIREFRAME_MODEL('',(#33));",
        )
        .replace(
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            "#33=CONNECTED_EDGE_SUB_SET('',(#19,#20,#21),#34);\n#34=UNSUPPORTED_SET('',());",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(reports_loss(
        decoded.report(),
        "parent #34 does not resolve"
    ));
    assert!(retains_record(
        decoded.ir(),
        "step:data:connected_edge_sub_set#33"
    ));
    assert_valid(decoded.ir());
}

#[test]
fn connected_edge_set_resolves_direct_oriented_and_seam_members() {
    use cadmpeg_ir::topology::BodyKind;

    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=EDGE_BASED_WIREFRAME_MODEL('',(#70));",
        )
        .replace(
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            "#70=CONNECTED_EDGE_SET('',(#71,#72,#73));\n#71=ORIENTED_EDGE('',*,*,#19,.F.);\n#72=SEAM_EDGE('',*,*,#20,.T.,#56);\n#73=ORIENTED_EDGE('',*,*,#21,.T.);",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::Wire);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    let reversed = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str().starts_with("step:data:edge#71-"))
        .expect("oriented edge carrier");
    assert!(reversed
        .ends
        .as_ref()
        .unwrap()
        .start
        .as_str()
        .contains("vertex#6"));
    assert!(reversed
        .ends
        .as_ref()
        .unwrap()
        .end
        .as_str()
        .contains("vertex#7"));
    assert_valid(decoded.ir());
}

#[test]
fn complex_edge_and_oriented_edge_instances_use_named_attributes() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#19=EDGE_CURVE('',#6,#7,#57,.T.);",
            "#19=(EDGE('',#6,#7) EDGE_CURVE('',#57,.T.));",
        )
        .replace(
            "#22=ORIENTED_EDGE('',*,*,#19,.T.);",
            "#22=(EDGE('',*,*) ORIENTED_EDGE('',#19,.T.));",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    assert_valid(decoded.ir());
}

#[test]
fn complex_vertex_point_instances_retain_their_point_carriers() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#6=VERTEX_POINT('',#3);",
            "#6=(VERTEX('',*) VERTEX_POINT('',#3));",
        )
        .replace(
            "#7=VERTEX_POINT('',#4);",
            "#7=(VERTEX('',*) VERTEX_POINT('',#4));",
        )
        .replace(
            "#8=VERTEX_POINT('',#5);",
            "#8=(VERTEX('',*) VERTEX_POINT('',#5));",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.vertices.len(), 3);
    assert_valid(decoded.ir());
}

#[test]
fn shared_edge_wire_model_marks_every_representation_typed() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=EDGE_BASED_WIREFRAME_MODEL('',(#70));\n#70=CONNECTED_EDGE_SET('',(#19,#20,#21));\n#71=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#31),#2);",
        )
        .replace("#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);", "#33=OPEN_SHELL('',(#29));");
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(!retains_record(
        decoded.ir(),
        "step:data:manifold_surface_shape_representation#71"
    ));
    assert_valid(decoded.ir());
}

#[test]
fn complex_representation_items_reach_edge_based_wire_models() {
    use cadmpeg_ir::topology::BodyKind;

    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace(
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=EDGE_BASED_WIREFRAME_MODEL('',(#70));\n#70=CONNECTED_EDGE_SET('',(#19,#20,#21));\n#71=(MANIFOLD_SURFACE_SHAPE_REPRESENTATION() REPRESENTATION('',(#31),#2) SHAPE_REPRESENTATION());",
        )
        .replace("#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);", "#33=OPEN_SHELL('',(#29));");
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::Wire);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    assert_valid(decoded.ir());
}
