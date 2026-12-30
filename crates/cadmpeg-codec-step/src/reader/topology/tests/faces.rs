// SPDX-License-Identifier: Apache-2.0
//! STEP B-rep, shell, face, and wire tests.

#![allow(clippy::default_trait_access)]

use crate::ids::kind;
use crate::test_support::has_loss;

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};

use crate::ids;
use crate::loss::StepLossCode;
use crate::test_support::exchange::{decode_sheet, decode_source, export, written_step};
use crate::test_support::{assert_valid, assert_valid_case, reports_loss};
use crate::StepSchema;

#[track_caller]
fn surface_of<'a>(ir: &'a cadmpeg_ir::CadIr, id: &str) -> &'a cadmpeg_ir::geometry::Surface {
    ir.geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == id)
        .unwrap_or_else(|| panic!("no surface {id}"))
}

#[track_caller]
fn plane_of<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    id: &str,
) -> &'a cadmpeg_ir::geometry::analytic::PlaneSurface {
    let surface = surface_of(ir, id);
    let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry.solved() else {
        panic!("{id} is not a plane: {:?}", surface.geometry);
    };
    plane
}

#[test]
fn implicit_face_plane_uses_poly_loop_orientation_and_rejects_non_planar_points() {
    let source = include_str!("data/tp06_implicit_face_plane.p21").to_owned();
    let base = decode_source(source.clone());
    let plane_surface = plane_of(base.ir(), "step:data:surface#implicit-face-8");
    let origin = plane_surface.origin().get();
    let normal = *plane_surface.frame().axis().as_raw();
    assert_eq!(normal, Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(origin, Point3::new(2.0, 1.5, 0.0));

    let rotated = source.replace(
        "#6=POLY_LOOP('outer',(#3,#4,#5,#11));",
        "#6=POLY_LOOP('outer',(#4,#5,#11,#3));",
    );
    let rotated = decode_source(rotated);
    let rotated_surface = surface_of(rotated.ir(), "step:data:surface#implicit-face-8");
    assert_eq!(
        rotated_surface.geometry,
        surface_of(base.ir(), "step:data:surface#implicit-face-8").geometry
    );

    let reversed = source.replace(
        "#7=FACE_OUTER_BOUND('outer',#6,.T.);",
        "#7=FACE_OUTER_BOUND('outer',#6,.F.);",
    );
    let reversed = decode_source(reversed);
    let reversed_surface = surface_of(reversed.ir(), "step:data:surface#implicit-face-8");
    let Some(SolvedSurfaceGeometry::Plane(plane_surface)) = reversed_surface.geometry.solved()
    else {
        panic!("reversed face did not produce a plane");
    };
    let normal = *plane_surface.frame().axis().as_raw();
    assert_eq!(normal, Vector3::new(0.0, 0.0, -1.0));

    let non_planar = source.replace(
        "#5=CARTESIAN_POINT('c',(4.,3.,0.));",
        "#5=CARTESIAN_POINT('c',(4.,3.,1.));",
    );
    let non_planar = decode_source(non_planar);
    assert!(non_planar.ir().geometry.bodies.is_empty());
    assert!(!non_planar
        .ir()
        .geometry
        .surfaces
        .iter()
        .any(|surface| surface.id.as_str() == "step:data:surface#implicit-face-8"));
    assert!(has_loss(
        &non_planar.report().losses,
        cadmpeg_ir::unknown::part::record_undecoded_kind(),
        &[" rejected: ", "implicit face plane"]
    ));
}

#[test]
fn complex_face_bound_partials_keep_attributes_when_reordered() {
    let source = include_str!("data/tp08_face_bound_partial.p21").to_owned();
    let decoded = decode_source(source.clone());
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().geometry.loops.len(), 1);
    assert_eq!(
        decoded
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.id == decoded.ir().geometry.loops[0].face)
            .map(|face| face.loop_role(&decoded.ir().geometry.loops[0].id))
            .unwrap_or_default(),
        cadmpeg_ir::topology::LoopBoundaryRole::Outer
    );
    assert!(decoded.ir().geometry.surfaces.iter().any(|surface| {
        surface.id.as_str() == "step:data:surface#implicit-face-8"
            && matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
            )
    }));

    let reordered = source.replace(
        "#7=(FACE_BOUND('outer',#6,.T.) FACE_OUTER_BOUND());",
        "#7=(FACE_OUTER_BOUND() FACE_BOUND('outer',#6,.T.));",
    );
    let reordered = decode_source(reordered);
    assert!(reordered
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::ParseNoncanonicalSyntax.kind()));
    assert_eq!(reordered.ir().geometry.bodies.len(), 1);
    assert_eq!(reordered.ir().geometry.loops.len(), 1);
    assert_eq!(
        reordered
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.id == reordered.ir().geometry.loops[0].face)
            .map(|face| face.loop_role(&reordered.ir().geometry.loops[0].id))
            .unwrap_or_default(),
        cadmpeg_ir::topology::LoopBoundaryRole::Outer
    );
    assert!(reordered.ir().geometry.surfaces.iter().any(|surface| {
        surface.id.as_str() == "step:data:surface#implicit-face-8"
            && matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
            )
    }));
    assert_valid(reordered.ir());
}

#[test]
fn edge_loop_without_explicit_surface_rejects_implicit_plane() {
    let source = include_str!("data/tp06_edge_loop_base_face.p21").to_owned();
    let decoded = decode_source(source);

    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .all(|surface| surface.id.as_str() != "step:data:surface#implicit-face-26"));
    assert!(has_loss(
        &decoded.report().losses,
        cadmpeg_ir::unknown::part::record_undecoded_kind(),
        &[" rejected: ", "implicit face plane"]
    ));
}

#[test]
fn complex_outer_face_bound_uses_inherited_attributes() {
    let decoded = decode_sheet(&[(
        "#26=FACE_OUTER_BOUND('',#25,.T.);",
        "#26=(FACE_BOUND('',#25,.T.) FACE_OUTER_BOUND());",
    )]);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    let surface = surface_of(decoded.ir(), "step:data:surface#28");
    assert!(matches!(
        surface.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    ));
    assert_valid(decoded.ir());
}

#[test]
fn implicit_face_plane_is_independent_of_coplanar_bound_set_order() {
    let first = decode_source(include_bytes!("data/tp06_coplanar_bounds_first.p21"));
    let reordered = decode_source(include_bytes!("data/tp06_coplanar_bounds_reordered.p21"));

    let first_surface = surface_of(first.ir(), "step:data:surface#implicit-face-14");
    let reordered_surface = surface_of(reordered.ir(), "step:data:surface#implicit-face-14");
    assert_eq!(first_surface.geometry, reordered_surface.geometry);
    assert_eq!(first.ir().geometry.bodies.len(), 1);
    assert_eq!(reordered.ir().geometry.bodies.len(), 1);
    assert!(cadmpeg_check::validate::validate_neutral(first.ir())
        .expect("validate the neutral model")
        .is_ok());
    assert!(cadmpeg_check::validate::validate_neutral(reordered.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn implicit_face_plane_rejects_non_coplanar_poly_loop_bounds_in_any_order() {
    use std::collections::BTreeSet;

    for input in [
        include_bytes!("data/tp06_non_coplanar_bounds_first.p21").as_slice(),
        include_bytes!("data/tp06_non_coplanar_bounds_reordered.p21").as_slice(),
    ] {
        let decoded = decode_source(input);
        assert!(decoded.ir().geometry.bodies.is_empty());
        assert!(decoded.ir().geometry.faces.is_empty());
        assert!(decoded.ir().geometry.surfaces.is_empty());
        assert!(has_loss(
            &decoded.report().losses,
            cadmpeg_ir::unknown::part::record_undecoded_kind(),
            &[" rejected: ", "implicit face plane"]
        ));
        let (stubs, unknown_ids): (BTreeSet<_>, BTreeSet<_>) = decoded
            .ir()
            .native_unknowns("step")
            .expect("STEP native namespace")
            .iter()
            .map(|record| record.id.as_str().to_owned())
            .partition(|id| id.starts_with("step:source:part#"));
        assert_eq!(stubs.len(), 1);
        assert_eq!(
            unknown_ids,
            BTreeSet::from([
                "step:data:face#14".to_string(),
                "step:data:face_bound#8".to_string(),
                "step:data:face_bound#13".to_string(),
                "step:data:open_shell#15".to_string(),
                "step:data:poly_loop#7".to_string(),
                "step:data:poly_loop#12".to_string(),
                "step:data:shell_based_surface_model#16".to_string(),
            ])
        );
    }
}

#[test]
fn nearly_collinear_implicit_face_is_rejected_without_a_fabricated_plane() {
    let decoded = decode_sheet(&[
        (
            "#5=CARTESIAN_POINT('',(0.,10.,0.));",
            "#5=CARTESIAN_POINT('',(20.,0.0000000000002,0.));",
        ),
        (
            "#29=ADVANCED_FACE('',(#26),#28,.T.);",
            "#29=FACE('',(#26));",
        ),
    ]);

    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded.ir().geometry.surfaces.is_empty());
    assert!(has_loss(
        &decoded.report().losses,
        cadmpeg_ir::unknown::part::record_undecoded_kind(),
        &[" rejected: ", "implicit face plane"]
    ));
}

#[test]
fn implicit_face_plane_keeps_base_orientation_across_oriented_face() {
    let decoded = decode_sheet(&[
        (
            "#25=EDGE_LOOP('',(#22,#23,#24));",
            "#25=POLY_LOOP('',(#3,#4,#5));",
        ),
        (
            "#29=ADVANCED_FACE('',(#26),#28,.T.);",
            "#29=FACE('',(#26));",
        ),
        ("#30=OPEN_SHELL('',(#29));", "#30=OPEN_SHELL('',(#34));"),
        (
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));\n#34=ORIENTED_FACE('',#29,.F.);",
        ),
    ]);

    let plane_surface = plane_of(decoded.ir(), "step:data:surface#implicit-face-34");
    let normal = *plane_surface.frame().axis().as_raw();
    assert_eq!(normal, Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(
        decoded.ir().geometry.faces[0].sense,
        cadmpeg_ir::topology::Sense::Forward
    );
    assert_valid(decoded.ir());
}

#[test]
fn oriented_face_subtypes_compose_orientation() {
    use cadmpeg_ir::topology::Sense;

    for (case, shell_face, oriented_faces, expected_sense) in [
        (
            "oriented_face_subtype_composes_face_orientation",
            "#30=OPEN_SHELL('',(#34));",
            "#34=ORIENTED_FACE('',#29,.F.);",
            Sense::Forward,
        ),
        (
            "nested_oriented_faces_compose_back_to_the_base_orientation",
            "#30=OPEN_SHELL('',(#35));",
            "#34=ORIENTED_FACE('',#29,.F.);\n#35=ORIENTED_FACE('',#34,.F.);",
            Sense::Reversed,
        ),
    ] {
        let decoded = decode_sheet(&[
            ("#30=OPEN_SHELL('',(#29));", shell_face),
            (
                "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
                &format!("#31=SHELL_BASED_SURFACE_MODEL('',(#33));\n{oriented_faces}"),
            ),
        ]);

        assert_eq!(decoded.ir().geometry.bodies.len(), 1, "{case}");
        assert_eq!(decoded.ir().geometry.faces.len(), 1, "{case}");
        assert_eq!(
            decoded.ir().geometry.faces[0].sense,
            expected_sense,
            "{case}"
        );
        assert!(
            decoded
                .ir()
                .geometry
                .coedges
                .iter()
                .all(|coedge| coedge.sense == expected_sense),
            "{case}"
        );
        assert_valid_case(case, decoded.ir());
    }
}

#[test]
fn subface_subtype_reuses_parent_surface_and_own_bounds() {
    let decoded = decode_sheet(&[
        ("#30=OPEN_SHELL('',(#29));", "#30=OPEN_SHELL('',(#34));"),
        (
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));\n#34=SUBFACE('',(#26),#29);",
        ),
    ]);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_valid(decoded.ir());
}

#[test]
fn complex_advanced_face_uses_its_explicit_surface_carrier() {
    let decoded = decode_sheet(&[
        ("#28=PLANE('',#27);", "#28=CYLINDRICAL_SURFACE('',#27,5.);"),
        (
            "#29=ADVANCED_FACE('',(#26),#28,.T.);",
            "#29=(FACE('',(#26)) FACE_SURFACE('',#28,.T.) ADVANCED_FACE());",
        ),
    ]);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded.ir().geometry.surfaces.iter().any(|surface| {
        surface.id.as_str() == "step:data:surface#28"
            && matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
            )
    }));
    assert_valid(decoded.ir());
}

#[test]
fn connected_face_sub_set_validates_and_uses_its_own_members() {
    let decoded = decode_sheet(&[
        (
            "#31=SHELL_BASED_SURFACE_MODEL('',(#33));",
            "#31=FACE_BASED_SURFACE_MODEL('',(#34));",
        ),
        (
            "#30=OPEN_SHELL('',(#29));",
            "#30=CONNECTED_FACE_SET('',(#29));",
        ),
        (
            "#33=ORIENTED_OPEN_SHELL('',*,#30,.F.);",
            "#34=CONNECTED_FACE_SUB_SET('',(#29),#30);",
        ),
    ]);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert!(!reports_loss(
        decoded.report(),
        "CONNECTED_FACE_SUB_SET #34"
    ));
    assert_valid(decoded.ir());
}

#[test]
pub(crate) fn face_outer_bound_is_canonicalized_ahead_of_inner_bounds() {
    use cadmpeg_ir::ids::LoopId;
    use cadmpeg_ir::topology::Loop;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let face = ir.geometry.faces[0].id.clone();
    let vertex = ir.geometry.vertices[0].id.clone();
    let inner = LoopId::mint("zzzz:test:loop#inner").expect("identity grammar");
    ir.geometry.loops.push(Loop {
        id: inner.clone(),
        face: face.clone(),
        boundary: cadmpeg_ir::topology::LoopBoundary::Vertex {
            vertex,
            pcurves: Vec::new(),
        },
    });
    let outer = ir.geometry.faces[0].loops.stated().next().unwrap().clone();
    ir.geometry.faces[0].loops = cadmpeg_ir::topology::FaceLoops::classified(outer, vec![inner]);
    let output = export(&ir);
    let (exchange, diagnostics) =
        crate::test_support::with_service_context(output.as_bytes(), crate::parse::parse_inner)
            .unwrap();
    assert!(diagnostics.is_empty());
    let (face_step, outer_bound, inner_bound, outer_loop) = exchange
        .records()
        .iter()
        .find_map(|(&face_step, record)| {
            let partial = record.partials.first();
            if partial.name != "ADVANCED_FACE" {
                return None;
            }
            let crate::parse::Value::List(bounds) = partial.parameters.get(1)? else {
                return None;
            };
            if bounds.len() != 2 {
                return None;
            }
            let crate::parse::Value::Reference(first) = bounds[0] else {
                return None;
            };
            let crate::parse::Value::Reference(second) = bounds[1] else {
                return None;
            };
            let first_record = exchange.records().get(first)?.partials.first();
            let second_record = exchange.records().get(second)?.partials.first();
            let (outer, inner) = if first_record.name == "FACE_OUTER_BOUND" {
                (first, second)
            } else if second_record.name == "FACE_OUTER_BOUND" {
                (second, first)
            } else {
                return None;
            };
            let crate::parse::Value::Reference(outer_loop) =
                exchange.records().get(outer)?.partials[0]
                    .parameters
                    .get(1)?
            else {
                return None;
            };
            Some((face_step, outer, inner, outer_loop))
        })
        .expect("face with outer and inner bounds");
    let ordered = format!("(#{outer_bound},#{inner_bound})");
    let reversed = format!("(#{inner_bound},#{outer_bound})");
    let reordered = output.replacen(&ordered, &reversed, 1);
    assert_ne!(reordered, output);
    let decoded = decode_source(reordered);
    let face = decoded
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == ids::data(kind!("face"), face_step).as_str())
        .expect("decoded face");
    assert_eq!(
        face.loops
            .stated()
            .next()
            .expect("a decoded face states a loop")
            .as_str(),
        ids::data(
            kind!("loop"),
            cadmpeg_ir::ids::IdentityKey::from(outer_loop)
                .dash(crate::ids::key_word!("face"))
                .dash(face_step),
        )
        .as_str()
    );
}

#[test]
fn duplicate_face_outer_bound_witnesses_recover_unspecified_loops_in_any_order() {
    for (input, first_loop, second_loop) in [
        (
            include_bytes!("data/tp10_duplicate_outer_first.p21").as_slice(),
            6,
            8,
        ),
        (
            include_bytes!("data/tp10_duplicate_outer_reordered.p21").as_slice(),
            8,
            6,
        ),
    ] {
        let decoded = decode_source(input);
        assert!(has_loss(
            &decoded.report().losses,
            StepLossCode::FaceMultipleOuterBounds.kind(),
            &["face #10", "without outer/inner classification"]
        ));
        assert!(!has_loss(
            &decoded.report().losses,
            cadmpeg_ir::unknown::part::record_undecoded_kind(),
            &[" rejected: "]
        ));
        assert_eq!(decoded.ir().geometry.faces.len(), 1);
        assert_eq!(decoded.ir().geometry.loops.len(), 2);
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .unwrap()
            .findings
            .iter()
            .all(|finding| finding.severity < cadmpeg_ir::report::Severity::Error));
        let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
        let unknowns = decoded
            .ir()
            .native
            .namespace_any("step")
            .unwrap()
            .arena_as::<cadmpeg_ir::NativeUnknownRecord>("unknowns")
            .unwrap();
        for step in [7, 9, 10] {
            let source = std::str::from_utf8(input).unwrap();
            let start = source.find(&format!("#{step}=")).unwrap();
            let end = start + source[start..].find(';').unwrap() + 1;
            let (id, retained) = decoded
                .source_fidelity()
                .retained_records()
                .iter()
                .find(|(_, record)| record.data() == Some(&input[start..end]))
                .expect("noncanonical topology source survives");
            assert_eq!(
                retained.offset(),
                cadmpeg_core::decode::u64_from_index(start)
            );
            assert!(!unknowns
                .iter()
                .find(|record| record.id == *id)
                .unwrap()
                .links
                .is_empty());
        }
        let face = decoded.ir().geometry.faces.first().expect("one face");
        let cadmpeg_ir::topology::FaceLoops::Unspecified { loops } = &face.loops else {
            panic!(
                "several outer bounds state no classification: {:?}",
                face.loops
            );
        };
        assert_eq!(
            loops
                .iter()
                .map(cadmpeg_ir::ids::LoopId::as_str)
                .collect::<Vec<_>>(),
            [
                ids::data(
                    kind!("loop"),
                    cadmpeg_ir::ids::IdentityKey::from(first_loop)
                        .dash(crate::ids::key_word!("face"))
                        .dash(10),
                )
                .as_str(),
                ids::data(
                    kind!("loop"),
                    cadmpeg_ir::ids::IdentityKey::from(second_loop)
                        .dash(crate::ids::key_word!("face"))
                        .dash(10),
                )
                .as_str(),
            ]
        );
    }
}

#[test]
fn failed_face_bounds_do_not_duplicate_the_shared_surface() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.faces[0].surface = ir.geometry.faces[1].surface.clone();
    ir.geometry.faces[0].loops = cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new());
    let output = export(&ir);
    assert_eq!(output.matches("= PLANE(").count(), 6);
}

#[test]
fn advanced_face_name_transfers_through_inherited_representation_item() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21").replace(
        "#29=ADVANCED_FACE('',(#26),#28,.T.);",
        "#29=ADVANCED_FACE('named face',(#26),#28,.T.);",
    );
    let decoded = decode_source(source);
    assert_eq!(
        decoded.ir().geometry.faces[0].name.as_deref(),
        Some("named face")
    );

    let output = written_step(decoded.ir(), StepSchema::Ap214).0;
    let roundtrip = decode_source(output);
    assert_eq!(
        roundtrip.ir().geometry.faces[0].name.as_deref(),
        Some("named face")
    );
}

#[test]
fn unsupported_mandatory_carriers_preserve_topology_as_unknown() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#16=LINE('',#3,#13);", "#16=UNSUPPORTED_CURVE('',#3);")
        .replace("#28=PLANE('',#27);", "#28=UNSUPPORTED_SURFACE('',#27);");
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    assert!(matches!(
        decoded
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == "step:data:curve#16")
            .map(|curve| &curve.geometry),
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: Some(record) }))
            if record.as_str() == "step:data:unsupported_curve#16"
    ));
    assert!(matches!(
        decoded
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "step:data:surface#28")
            .map(|surface| &surface.geometry),
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: Some(record) }))
            if record.as_str() == "step:data:unsupported_surface#28"
    ));
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !loss.message.contains("conflicts with decoded topology")));
    assert_valid(decoded.ir());
}

fn stored_carrier_records(source: String) -> Vec<(String, String)> {
    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);
    let stored = ir.native_unknowns("step").expect("opaque records");
    let curves = ir.geometry.curves.iter().filter_map(|curve| {
        let CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record }) = &curve.geometry else {
            return None;
        };
        Some((curve.id.as_str(), record.as_ref()?))
    });
    let surfaces = ir.geometry.surfaces.iter().filter_map(|surface| {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record }) = &surface.geometry
        else {
            return None;
        };
        Some((surface.id.as_str(), record.as_ref()?))
    });
    curves
        .chain(surfaces)
        .map(|(carrier, record)| {
            assert_eq!(stored.iter().filter(|stub| stub.id == *record).count(), 1);
            (carrier.to_owned(), record.as_str().to_owned())
        })
        .collect()
}

#[test]
fn an_unread_carrier_stores_a_record_that_another_stage_claims() {
    let source =
        String::from_utf8(include_bytes!("../../../../tests/fixtures/ap214_sheet.p21").to_vec())
            .expect("fixture is UTF-8")
            .replace(
                "#19=EDGE_CURVE('',#6,#7,#57,.T.);",
                "#19=EDGE_CURVE('',#6,#7,#16,.T.);",
            )
            .replace(
                "#29=ADVANCED_FACE('',(#26),#28,.T.);",
                "#29=ADVANCED_FACE('',(#26),#3,.T.);",
            );
    assert_eq!(
        stored_carrier_records(source),
        [(
            "step:data:surface#3".to_owned(),
            "step:data:cartesian_point#3".to_owned()
        )]
    );
}

#[test]
fn an_unread_carrier_and_its_record_have_two_identities() {
    let source =
        String::from_utf8(include_bytes!("../../../../tests/fixtures/ap214_sheet.p21").to_vec())
            .expect("fixture is UTF-8")
            .replace("#16=LINE('',#3,#13);", "#16=CURVE('');");
    assert_eq!(
        stored_carrier_records(source),
        [(
            "step:data:curve#16".to_owned(),
            "step:file:retained-data#16".to_owned()
        )]
    );
}

#[test]
fn unsupported_surface_carrier_on_face_surface_preserves_topology_as_unknown() {
    let source = include_str!("../../../../tests/fixtures/ap214_sheet.p21")
        .replace("#28=PLANE('',#27);", "#28=UNSUPPORTED_SURFACE('',#27);")
        .replace(
            "#29=ADVANCED_FACE('',(#26),#28,.T.);",
            "#29=FACE_SURFACE('',(#26),#28,.T.);",
        );
    let decoded = decode_source(source);

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(matches!(
        decoded
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "step:data:surface#28")
            .map(|surface| &surface.geometry),
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: Some(record) }))
            if record.as_str() == "step:data:unsupported_surface#28"
    ));
    assert_valid(decoded.ir());
}

#[test]
fn the_loop_that_encloses_the_others_is_outer_among_several_outer_bounds() {
    for input in [
        include_str!("data/tp10_duplicate_outer_first.p21"),
        include_str!("data/tp10_duplicate_outer_reordered.p21"),
    ] {
        for (inner, enclosed) in [
            ("(1.,1.,0.);(3.,1.,0.);(1.,3.,0.)", true),
            ("(1.,1.,0.);(13.,1.,0.);(1.,3.,0.)", false),
            ("(21.,1.,0.);(23.,1.,0.);(21.,3.,0.)", false),
        ] {
            let points = inner.split(';').zip(20..);
            let points = points.fold(String::new(), |records, (point, id)| {
                records + &format!("#{id}=CARTESIAN_POINT('',{point});\n")
            });
            let source = input.replace(
                "#8=POLY_LOOP('outer loop two',(#3,#4,#5));",
                &format!("{points}#8=POLY_LOOP('outer loop two',(#20,#21,#22));"),
            );
            let decoded = decode_source(source);
            let [face] = decoded.ir().geometry.faces.as_slice() else {
                panic!("one face")
            };
            let loops = &face.loops;
            match loops {
                cadmpeg_ir::topology::FaceLoops::Classified { outer, .. } => {
                    assert!(enclosed, "{inner}: {loops:?}");
                    assert!(outer.as_str().contains("loop#6"), "{outer}");
                }
                _ => assert!(!enclosed, "{inner}: {loops:?}"),
            }
            assert_eq!(loops.stated().count(), 2);
            let losses = decoded.report().losses.iter();
            let code = StepLossCode::FaceMultipleOuterBounds.kind();
            assert_eq!(losses.filter(|loss| loss.code == code).count(), 1);
            assert_valid(decoded.ir());
        }
    }
}

#[test]
fn inner_vertices_inside_a_concave_loop_do_not_prove_enclosure() {
    let source = include_str!("data/tp10_duplicate_outer_first.p21")
        .replace(
            "#6=POLY_LOOP('outer loop one',(#3,#4,#5));",
            "#20=CARTESIAN_POINT('',(10.,10.,0.));
#21=CARTESIAN_POINT('',(6.,10.,0.));
#22=CARTESIAN_POINT('',(6.,4.,0.));
#23=CARTESIAN_POINT('',(4.,4.,0.));
#24=CARTESIAN_POINT('',(4.,10.,0.));
#6=POLY_LOOP('outer loop one',(#3,#4,#20,#21,#22,#23,#24,#5));",
        )
        .replace(
            "#8=POLY_LOOP('outer loop two',(#3,#4,#5));",
            "#30=CARTESIAN_POINT('',(2.,8.,0.));
#31=CARTESIAN_POINT('',(8.,8.,0.));
#32=CARTESIAN_POINT('',(5.,2.,0.));
#8=POLY_LOOP('outer loop two',(#30,#32,#31));",
        );
    let decoded = decode_source(source);
    let [face] = decoded.ir().geometry.faces.as_slice() else {
        panic!("one face")
    };
    assert!(matches!(
        face.loops,
        cadmpeg_ir::topology::FaceLoops::Unspecified { .. }
    ));
    assert_eq!(face.loops.stated().count(), 2);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::FaceMultipleOuterBounds.kind()));
    assert_valid(decoded.ir());
}

#[test]
fn nested_hole_and_island_among_multiple_outer_bounds_stay_unspecified() {
    let source = include_str!("data/tp10_duplicate_outer_first.p21")
        .replace(
            "#3=CARTESIAN_POINT('first',(0.,0.,0.));\n#4=CARTESIAN_POINT('second',(10.,0.,0.));\n#5=CARTESIAN_POINT('third',(0.,10.,0.));",
            "#3=CARTESIAN_POINT('first',(0.,0.,0.));\n#4=CARTESIAN_POINT('second',(20.,0.,0.));\n#5=CARTESIAN_POINT('third',(0.,20.,0.));",
        )
        .replace(
            "#8=POLY_LOOP('outer loop two',(#3,#4,#5));",
            "#20=CARTESIAN_POINT('',(1.,1.,0.));\n#21=CARTESIAN_POINT('',(10.,1.,0.));\n#22=CARTESIAN_POINT('',(1.,10.,0.));\n#8=POLY_LOOP('outer loop two',(#20,#21,#22));\n#30=CARTESIAN_POINT('',(2.,2.,0.));\n#31=CARTESIAN_POINT('',(4.,2.,0.));\n#32=CARTESIAN_POINT('',(2.,4.,0.));\n#33=POLY_LOOP('outer loop three',(#30,#31,#32));\n#34=FACE_OUTER_BOUND('outer three',#33,.T.);",
        )
        .replace(
            "#10=FACE('duplicate outer',(#7,#9));",
            "#10=FACE('duplicate outer',(#7,#9,#34));",
        );
    let decoded = decode_source(source);
    let [face] = decoded.ir().geometry.faces.as_slice() else {
        panic!("one face")
    };
    assert!(
        matches!(
            face.loops,
            cadmpeg_ir::topology::FaceLoops::Unspecified { .. }
        ),
        "expected Unspecified for nested hole+island, got {:?}",
        face.loops
    );
    assert_eq!(face.loops.stated().count(), 3);
}

#[test]
fn duplicate_consecutive_vertex_keeps_multiple_outer_bounds_unspecified() {
    // POLY_LOOP deduplicates consecutive repeated point references before
    // outer_bounds sees the loop (docs/formats/step.md, topology.rs); a planar
    // FACE_SURFACE with two distinct VERTEX_POINTs at the same coordinates
    // connected by a zero-length LINE edge exercises outer_bounds.rs directly.
    let source = include_str!("data/tp06_edge_loop_base_face.p21")
        .replace(
            "#18=EDGE_CURVE('',#6,#7,#15,.T.);",
            "#30=VERTEX_POINT('',#3);\n#31=EDGE_CURVE('',#6,#30,#15,.T.);\n#32=ORIENTED_EDGE('',*,*,#31,.T.);\n#18=EDGE_CURVE('',#30,#7,#15,.T.);",
        )
        .replace(
            "#24=EDGE_LOOP('',(#21,#22,#23));",
            "#24=EDGE_LOOP('',(#32,#21,#22,#23));",
        )
        .replace(
            "#26=FACE('base face',(#25));",
            "#33=CARTESIAN_POINT('',(1.,1.,0.));\n#34=CARTESIAN_POINT('',(3.,1.,0.));\n#35=CARTESIAN_POINT('',(1.,3.,0.));\n#36=VERTEX_POINT('',#33);\n#37=VERTEX_POINT('',#34);\n#38=VERTEX_POINT('',#35);\n#39=LINE('',#33,#12);\n#40=LINE('',#34,#13);\n#41=LINE('',#35,#14);\n#42=EDGE_CURVE('',#36,#37,#39,.T.);\n#43=EDGE_CURVE('',#37,#38,#40,.T.);\n#44=EDGE_CURVE('',#38,#36,#41,.T.);\n#45=ORIENTED_EDGE('',*,*,#42,.T.);\n#46=ORIENTED_EDGE('',*,*,#43,.T.);\n#47=ORIENTED_EDGE('',*,*,#44,.T.);\n#48=EDGE_LOOP('',(#45,#46,#47));\n#49=FACE_OUTER_BOUND('',#48,.T.);\n#50=DIRECTION('',(0.,0.,1.));\n#51=AXIS2_PLACEMENT_3D('',#3,#50,#9);\n#52=PLANE('',#51);\n#26=FACE_SURFACE('duplicate outer',(#25,#49),#52,.T.);",
        );
    let decoded = decode_source(source);
    let [face] = decoded.ir().geometry.faces.as_slice() else {
        panic!("one face")
    };
    assert!(
        matches!(
            face.loops,
            cadmpeg_ir::topology::FaceLoops::Unspecified { .. }
        ),
        "zero-length edge should prevent classification, got {:?}",
        face.loops
    );
    assert_eq!(face.loops.stated().count(), 2);
}
