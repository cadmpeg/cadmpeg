// SPDX-License-Identifier: Apache-2.0

use crate::loss::StepLossCode;
use crate::test_support::assert_retains;
use crate::test_support::assert_valid;
use crate::test_support::exchange::decode_inline;
use crate::test_support::has_loss;

#[test]
fn invalid_surface_side_is_opaque_and_does_not_transfer_color() {
    let result = decode_inline(
        "#1=COLOUR_RGB('invalid side',1.,0.,0.);
#2=SURFACE_STYLE_RENDERING(#1,$,$,$,$,$);
#3=SURFACE_SIDE_STYLE('',(#2));
#4=SURFACE_STYLE_USAGE(.SIDE_NOT_IN_SCHEMA.,#3);
#5=PRESENTATION_STYLE_ASSIGNMENT((#4));
#6=STYLED_ITEM('',(#5),#7);
#7=(ADVANCED_FACE() FACE_SURFACE());",
    );

    assert!(result.ir().model.appearances.is_empty());
    assert!(result.ir().model.appearance_bindings.is_empty());
    assert!(result
        .ir()
        .geometry
        .faces
        .iter()
        .all(|face| face.color.is_none()));
    assert_retains(
        result.ir(),
        &[
            "step:data:colour_rgb#1",
            "step:data:surface_style_rendering#2",
            "step:data:surface_side_style#3",
            "step:data:surface_style_usage#4",
            "step:data:presentation_style_assignment#5",
            "step:data:styled_item#6",
        ],
    );
    assert!(has_loss(
        &result.report().losses,
        StepLossCode::SurfaceSideInvalid.kind(),
        &[
            "SURFACE_STYLE_USAGE #4",
            ".SIDE_NOT_IN_SCHEMA.",
            "style omitted"
        ]
    ));
}

#[test]
fn invalid_surface_side_does_not_block_a_valid_sibling_style() {
    let result = decode_inline(
        "#1=COLOUR_RGB('invalid side',1.,0.,0.);
#2=SURFACE_STYLE_RENDERING(#1,$,$,$,$,$);
#3=SURFACE_SIDE_STYLE('',(#2));
#4=SURFACE_STYLE_USAGE(.SIDE_NOT_IN_SCHEMA.,#3);
#5=COLOUR_RGB('valid side',0.,1.,0.);
#6=SURFACE_STYLE_RENDERING(#5,$,$,$,$,$);
#7=SURFACE_SIDE_STYLE('',(#6));
#8=SURFACE_STYLE_USAGE(.POSITIVE.,#7);
#9=PRESENTATION_STYLE_ASSIGNMENT((#4,#8));
#10=STYLED_ITEM('',(#9),#11);
#11=(ADVANCED_FACE() FACE_SURFACE());",
    );

    assert_eq!(result.ir().model.appearances.len(), 1);
    assert_eq!(
        result.ir().model.appearances[0].base_color,
        Some(cadmpeg_ir::topology::Color::new(0.0, 1.0, 0.0, 1.0).expect("valid color"))
    );
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
    assert_retains(
        result.ir(),
        &[
            "step:data:colour_rgb#1",
            "step:data:surface_style_rendering#2",
            "step:data:surface_side_style#3",
            "step:data:surface_style_usage#4",
        ],
    );
    assert!(has_loss(
        &result.report().losses,
        StepLossCode::SurfaceSideInvalid.kind(),
        &["SURFACE_STYLE_USAGE #4"]
    ));
}

/// Decode a red plane whose rendering lists the transparency of each of
/// `values`, and return its alpha and the losses.
fn transparent_plane(values: &[&str]) -> (f64, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let first = 20;
    let records = values
        .iter()
        .zip(first..)
        .fold(String::new(), |records, (value, id)| {
            records + &format!("#{id}=SURFACE_STYLE_TRANSPARENT({value});\n")
        });
    let references = (first..)
        .take(values.len())
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(",");
    let result = decode_inline(&format!(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=PLANE('',#4);
#6=COLOUR_RGB('red',1.,0.,0.);
#8=SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.CONSTANT_SHADING.,#6,({references}));
#9=SURFACE_SIDE_STYLE('',(#8));
#10=SURFACE_STYLE_USAGE(.BOTH.,#9);
#11=PRESENTATION_STYLE_ASSIGNMENT((#10));
#12=STYLED_ITEM('',(#11),#5);
{records}"
    ));
    assert_valid(result.ir());
    let [appearance] = result.ir().model.appearances.as_slice() else {
        panic!("one appearance");
    };
    (
        appearance.base_color.expect("appearance color").a(),
        result.report().losses.clone(),
    )
}

/// The neutral alpha is one minus the transparency, and a value outside
/// `0.0..=1.0` is the nearer end of that range.
#[test]
fn a_transparency_outside_the_range_is_the_nearer_end() {
    for (value, expected_alpha) in [(-0.5_f64, 1.0), (1.5, 0.0)] {
        let (alpha, losses) = transparent_plane(&[&format!("{value:?}")]);
        assert_eq!(alpha, expected_alpha);
        assert!(has_loss(
            &losses,
            StepLossCode::SurfaceTransparencyOutOfRange.kind(),
            &[]
        ));
    }
}

#[test]
fn a_transparency_inside_the_range_is_read_beside_one_outside_it() {
    for values in [["0.25", "1.5"], ["1.5", "0.25"]] {
        let (alpha, losses) = transparent_plane(&values);
        assert_eq!(alpha, 1.0 - 0.25);
        assert!(has_loss(
            &losses,
            StepLossCode::SurfaceTransparencyOutOfRange.kind(),
            &[]
        ));
        assert!(!has_loss(
            &losses,
            StepLossCode::SurfaceTransparencyConflict.kind(),
            &[]
        ));
    }
}

#[test]
fn two_transparencies_outside_the_range_conflict() {
    let (alpha, losses) = transparent_plane(&["-1.", "2."]);
    assert_eq!(alpha, 1.0);
    assert!(has_loss(
        &losses,
        StepLossCode::SurfaceTransparencyConflict.kind(),
        &[]
    ));
}
