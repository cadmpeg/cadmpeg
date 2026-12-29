// SPDX-License-Identifier: Apache-2.0
//! Bodies of an omitted component that a kept or omitted feature can use.

use super::*;

fn drop_geometry(ir: &mut CadIr) {
    ir.geometry = CadIr::empty().geometry;
    for product in &mut ir.model.product_definitions {
        product.bodies.clear();
    }
    ir.design.scopes[0].current.clear();
}

fn fillet(pick: PickTarget) -> FeatureOperation {
    use cadmpeg_ir::design::ops::dressup::{BlendControls, Fillet, FilletSection, FilletSize};
    let Picks::Named(picks) = design::picked::<Ordered>(pick).picks else {
        panic!("named pick");
    };
    let mut picks = picks.into_vec();
    picks[0].witness = Some(witness_at([10.0, 10.0, 5.0]));
    FeatureOperation::Fillet(Box::new(Fillet {
        sets: vec![FilletSet::Edges {
            edges: Selection::new(Anchor::Input, Picks::Named(Members::new(picks).unwrap())),
            section: FilletSection {
                size: Some(FilletSize::Radius(Dimension::Literal(
                    cadmpeg_ir::scalar::PositiveLength::new(1.0).unwrap(),
                ))),
                ..FilletSection::new()
            },
            spine: None,
            hold: [None, None],
        }],
        ..Fillet::new(BlendControls::new())
    }))
}

#[test]
fn a_cut_with_an_unread_target_after_an_omitted_body_is_refused_beside_two_kept_bodies() {
    let unread = || Some(Targets::unread(Anchor::Input));
    let named = || Some(Targets::Selected(design::picked(body_pick("RootExtrude"))));
    for (targets, part_first, native) in [
        (None, true, false),
        (unread(), true, false),
        (named(), true, true),
        (unread(), false, true),
    ] {
        let (mut ir, part) = assembly_cube(false);
        if part_first {
            add_cube_features(&mut ir, Some(part.clone()), 10.0);
        }
        add_root_features(&mut ir);
        for (key, boolean) in [
            ("SecondExtrude", Boolean::NewBody),
            (
                "Change",
                Boolean::Apply {
                    op: BooleanOp::Cut,
                    targets,
                },
            ),
        ] {
            design::push_extrusion(&mut ir, key, "RootSketch", boolean, 1.0);
        }
        if !part_first {
            add_cube_features(&mut ir, Some(part), 10.0);
        }
        suppress_all(&mut ir);
        drop_geometry(&mut ir);
        let result = document(&ir, Encoding::Json, None);
        if native {
            assert_eq!(
                names_of(&result.unwrap().0),
                ["RootSketch", "RootExtrude", "SecondExtrude", "Change"]
            );
        } else {
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains("an omitted component has a body that it can be"),
                "{error}"
            );
        }
    }
}

#[test]
fn a_blend_without_a_body_after_an_omitted_body_is_refused_beside_two_kept_bodies() {
    for part_first in [true, false] {
        let (mut ir, part) = assembly_cube(false);
        if part_first {
            add_cube_features(&mut ir, Some(part.clone()), 10.0);
        }
        add_root_features(&mut ir);
        design::push_extrusion(
            &mut ir,
            "SecondExtrude",
            "RootSketch",
            Boolean::NewBody,
            3.0,
        );
        design::push_feature(
            &mut ir,
            "Blend",
            fillet(PickTarget::Native { within: None }),
        );
        if !part_first {
            add_cube_features(&mut ir, Some(part), 10.0);
        }
        suppress_all(&mut ir);
        drop_geometry(&mut ir);
        let result = document(&ir, Encoding::Json, None);
        if part_first {
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains("an omitted component has a body that it can be"),
                "{error}"
            );
        } else {
            let (output, _, _, _, _) = result.unwrap();
            assert_eq!(
                names_of(&output),
                ["RootSketch", "RootExtrude", "SecondExtrude", "Blend"]
            );
        }
    }
}

#[test]
fn an_omitted_cut_is_judged_without_decoded_geometry() {
    for (targets, accepted) in [
        (Some(Targets::All), false),
        (
            Some(Targets::Selected(design::picked(body_pick("Extrude")))),
            true,
        ),
    ] {
        let (mut ir, part) = assembly_cube(false);
        add_cube_features(&mut ir, Some(part.clone()), 10.0);
        add_root_features(&mut ir);
        design::push_feature(&mut ir, "Change", cut(targets));
        design::feature(&mut ir, "Change").component = Some(part);
        suppress_all(&mut ir);
        drop_geometry(&mut ir);
        let result = document(&ir, Encoding::Json, None);
        if accepted {
            let (output, _, _, _, _) = result.unwrap();
            assert_eq!(names_of(&output), ["RootSketch", "RootExtrude"]);
        } else {
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains("can change a body of another component"),
                "{error}"
            );
        }
    }
}

#[test]
fn an_omitted_cut_changes_nothing_when_no_kept_component_has_a_body() {
    let (mut ir, part) = assembly_cube(false);
    add_cube_features(&mut ir, Some(part.clone()), 10.0);
    design::push_sketch(
        &mut ir,
        "RootSketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]),
    );
    design::push_feature(&mut ir, "Change", cut(Some(Targets::All)));
    design::feature(&mut ir, "Change").component = Some(part);
    suppress_all(&mut ir);
    let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
    assert_eq!(names_of(&output), ["RootSketch"]);
}
