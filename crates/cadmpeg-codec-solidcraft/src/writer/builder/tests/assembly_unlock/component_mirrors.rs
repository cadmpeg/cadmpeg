// SPDX-License-Identifier: Apache-2.0
//! Component mirrors whose copies the assembly records place.

use super::*;
use cadmpeg_ir::design::ops::assembly::{MirrorComponents, MirrorResult};

/// Two placements of a cube component, the second a mirror result, and the
/// features of the cube.
fn mirrored_cube() -> CadIr {
    let (mut ir, part) = assembly_cube(false);
    add_cube_features(&mut ir, Some(part), 10.0);
    let occurrence = ir.model.occurrences[1].id.clone();
    design::push_feature(
        &mut ir,
        "Mirror",
        FeatureOperation::MirrorComponents(Box::new(MirrorComponents {
            seeds: design::picked(PickTarget::Component),
            plane: Construction::new(Vec::new(), None),
            results: vec![MirrorResult {
                occurrence,
                orientation: None,
            }],
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
    );
    ir
}

#[test]
fn a_component_mirror_leaves_the_history_live_and_places_its_copy() {
    let mut ir = mirrored_cube();
    design::feature(&mut ir, "Mirror").unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    assert_eq!(names_of(&output), ["Sketch", "Extrude"]);
    let placed = output["occurrences"].as_array().unwrap();
    assert_eq!(placed.len(), 2);
    assert_eq!(
        placed[1]["transform"][3],
        cadmpeg_core::json!([30.0, 0.0, 0.0, 1.0])
    );
    let omitted = messages(&losses, SolidcraftLossCode::WriterAssemblyMarkerOmitted);
    assert_eq!(omitted.len(), 1);
    assert!(omitted[0].contains(design::feature_id("Mirror").as_str()));
}

#[test]
fn a_component_mirror_of_an_omitted_copy_is_left_out() {
    let mut ir = mirrored_cube();
    ir.model.occurrences[1].suppressed = Some(true);
    let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
    assert!(!imported);
    assert_eq!(names_of(&output), ["Sketch", "Extrude"]);
    assert_eq!(output["occurrences"].as_array().unwrap().len(), 1);
    let omitted = messages(
        &losses,
        SolidcraftLossCode::WriterSuppressedOccurrenceFeatureOmitted,
    );
    assert_eq!(omitted.len(), 1);
    assert!(omitted[0].contains(design::feature_id("Mirror").as_str()));
}

#[test]
fn a_component_mirror_with_unread_options_is_no_represented_step() {
    let mut ir = mirrored_cube();
    let FeatureOperation::MirrorComponents(mirror) =
        &mut design::feature(&mut ir, "Mirror").definition.operation
    else {
        panic!("component mirror")
    };
    mirror.native_options.insert(
        cadmpeg_ir::codec_name!("f3d:unread"),
        NativeOption::Bool(Dimension::Literal(true)),
    );
    assert!(document(&ir, Encoding::Json, None).is_err());
}

#[test]
fn a_component_mirror_whose_copy_has_no_right_handed_placement_is_no_represented_step() {
    let left_handed = Transform::affine([
        [-1.0, 0.0, 0.0, 30.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    assert!(left_handed.is_some());
    for transform in [None, left_handed] {
        let mut ir = mirrored_cube();
        ir.model.occurrences[1].transform = transform;
        assert!(document(&ir, Encoding::Json, None).is_err());
    }
}
