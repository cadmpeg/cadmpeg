// SPDX-License-Identifier: Apache-2.0
//! The operands of a flex.

use cadmpeg_ir::design::ops::body::{Flex, FlexKind};
use cadmpeg_ir::design::options::NativeOption;

use super::*;
use crate::carchive::flex::WalkedFlex;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

/// A bend of half a turn about z over 60 mm along y, whose first trim plane lies 30 mm outside
/// the bodies.
fn bend() -> WalkedFlex {
    WalkedFlex {
        at: 0,
        origin_m: [0.0, -0.09, 0.0],
        axes: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
        angle: std::f64::consts::PI,
        length_m: 0.06,
        kind: 20200,
        trims_m: Some([-0.03, 0.012]),
    }
}

fn flexed(flex: &WalkedFlex) -> (Flex, String, std::collections::HashMap<String, ParameterId>) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Flex1" id="9"><Dimension Name="D0">180deg</Dimension><Dimension Name="D1">30mm</Dimension><Dimension Name="D2">12mm</Dimension></Feature></Keywords>"#,
        &[("moBending_c", "Flex1", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Flex1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).flexes = vec![WalkedFlex { at, ..flex.clone() }];
    let mut objects = super::super::objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, entries, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Flex1");
    let Operation::Flex(operation) = &feature.definition.operation else {
        panic!("a flex")
    };
    let sizes = ["D0", "D1", "D2"].map(|name| {
        let parameter = entries.owned(&feature.id, name).unwrap();
        (name.to_owned(), parameter.clone())
    });
    let notes = typed.operations.iter().map(|note| note.message.as_str());
    ((**operation).clone(), notes.collect(), sizes.into())
}

const DEFORMATION: &str = "the deformation and the trim planes of a flex";
const FRAME: &str = "the frame of a flex";

/// `docs/formats/sldprt.md` §2: the first axis is that of the bend, the second one the normal of
/// the trim planes, and the radius is the length divided by the angle.
#[test]
fn a_bend_states_its_frame_its_angle_and_its_trims() {
    let (flex, notes, sizes) = flexed(&bend());
    let FlexKind::Bend {
        angle,
        radius: Some(Dimension::Literal(radius)),
    } = &flex.kind
    else {
        panic!("a bend")
    };
    assert_eq!(*angle, Some(Dimension::Parameter(sizes["D0"].clone())));
    assert!((radius.get() - 60.0 / std::f64::consts::PI).abs() <= 1.0e-9);
    let frame = flex.frame.resolved.as_ref().unwrap();
    let axes = [frame.x_axis, frame.y_axis, frame.z_axis].map(|axis| *axis.as_raw());
    let unit = |x, y, z| cadmpeg_ir::math::Vector3::new(x, y, z);
    assert_eq!(
        axes,
        [
            unit(0.0, 0.0, 1.0),
            unit(1.0, 0.0, 0.0),
            unit(0.0, 1.0, 0.0)
        ]
    );
    assert_eq!(
        frame.origin.get(),
        cadmpeg_ir::math::Point3::new(0.0, -90.0, 0.0)
    );
    let inward = Dimension::Parameter(sizes["D2"].clone());
    assert_eq!(flex.trims, [None, Some(inward)]);
    let options = flex.native_options.iter();
    let options = options.map(|(name, value)| (name.to_string(), value.clone()));
    let outside = Dimension::Negated(sizes["D1"].clone());
    assert_eq!(
        options.collect::<Vec<_>>(),
        [("sldprt:trim_1".to_owned(), NativeOption::Length(outside))]
    );
    assert!(notes.contains("a trim plane outside their bodies"));
    for read in [DEFORMATION, FRAME, "a dimension that no operand holds"] {
        assert!(!notes.contains(read), "{read}");
    }
}

/// The history shows the angle to two decimals of a degree.
#[test]
fn a_bend_takes_the_angle_of_a_dimension_that_shows_it_rounded() {
    for (degrees, held) in [(180.0049, true), (179.996, true), (180.006, false)] {
        let (flex, _, sizes) = flexed(&WalkedFlex {
            angle: f64::to_radians(degrees),
            ..bend()
        });
        let FlexKind::Bend { angle, .. } = flex.kind else {
            panic!("a bend")
        };
        let parameter = Some(Dimension::Parameter(sizes["D0"].clone()));
        assert_eq!(angle == parameter, held, "{degrees}");
    }
}

/// A dimension that shows another value does not give that of the block.
#[test]
fn a_flex_whose_dimensions_differ_keeps_its_stored_values() {
    let (flex, _, _) = flexed(&WalkedFlex {
        angle: 1.0,
        trims_m: Some([0.001, 0.002]),
        ..bend()
    });
    assert!(matches!(
        flex.kind,
        FlexKind::Bend {
            angle: Some(Dimension::Literal(_)),
            ..
        }
    ));
    assert!(flex
        .trims
        .iter()
        .all(|trim| matches!(trim, Some(Dimension::Literal(_)))));
    assert!(flex.native_options.is_empty());
}

#[test]
fn a_flex_with_values_of_no_known_meaning_leaves_them_unread() {
    let turned = {
        let (sine, cosine) = 0.5_f64.sin_cos();
        // The rows and the columns give two frames.
        [[0.0, 0.0, 1.0], [-sine, cosine, 0.0], [cosine, sine, 0.0]]
    };
    let left_handed = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for (axes, kind, trims_m, deformation, frame) in [
        (bend().axes, 20201, bend().trims_m, true, true),
        (bend().axes, 20200, None, true, false),
        (turned, 20200, bend().trims_m, false, true),
        (left_handed, 20200, bend().trims_m, false, true),
    ] {
        let (flex, notes, _) = flexed(&WalkedFlex {
            axes,
            kind,
            trims_m,
            ..bend()
        });
        assert_eq!(notes.contains(DEFORMATION), deformation, "{kind}");
        assert_eq!(notes.contains(FRAME), frame, "{axes:?}");
        assert_eq!(matches!(flex.kind, FlexKind::Native(_)), kind != 20200);
    }
}
