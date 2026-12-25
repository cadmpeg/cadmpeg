// SPDX-License-Identifier: Apache-2.0
//! A Revolve cut in a component about a side of a Sketch of the root component,
//! where the component moved from x = 50 mm to x = 60 mm after the cut.

use std::io::Cursor;

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickContext, Picks};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::f3d_native;
use crate::F3dCodec;

#[test]
fn a_revolve_places_its_profile_and_its_axis_as_at_the_cut() {
    let bytes = include_bytes!("../../../../corpus/f3d/revolve_root_sketch_moved.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = result.ir();
    let validation = cadmpeg_ir::validate_neutral(ir).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");

    let revolves = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Revolve(revolve) => Some((feature.id.as_str(), revolve)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(cut, revolve)] = revolves.as_slice() else {
        panic!("one Revolve: {revolves:?}");
    };
    let axis = revolve.axis.as_ref().expect("an axis");
    let Some(InputReference::Picks(line)) = &axis.inputs[0].reference else {
        panic!("the picks of the axis: {axis:?}");
    };
    for selection in [&revolve.profile, line] {
        let Picks::Named(picks) = &selection.picks else {
            panic!("a read selection: {selection:?}");
        };
        for pick in picks.as_slice() {
            let Some(PickContext::InContext {
                own: Some(own),
                target: None,
                ..
            }) = &pick.context
            else {
                panic!("the root component: {pick:?}");
            };
            assert_eq!(own.0.len(), 1, "{own:?}");
        }
    }

    let placement = revolve
        .native_options
        .iter()
        .find(|(name, _)| name.as_str() == "f3d:ProfilePlacement");
    let Some((_, NativeOption::Frame(frame))) = placement else {
        panic!("the placement at the cut: {placement:?}");
    };
    let apart = frame.origin.get().vector_from(Point3::new(-50.0, 0.0, 0.0));
    assert!(apart.norm() < 1e-9, "{frame:?}");
    assert_eq!(frame.x_axis, UnitVector3::X_AXIS);
    assert_eq!(frame.y_axis, UnitVector3::Y_AXIS);

    // The axis is the side y = 2 mm of the rectangle in the root component.
    let value = axis.resolved.as_ref().expect("the line of the axis");
    let (origin, direction) = (value.origin.get(), *value.direction.as_raw());
    assert!((origin.y - 2.0).abs() < 1e-9 && origin.z.abs() < 1e-9);
    assert!((direction.x.abs() - 1.0).abs() < 1e-9, "{direction:?}");

    let omitted = F3dLossCode::FeatureDesignOperandOmitted.kind();
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == omitted
            && loss.message.contains(cut)
            && loss.message.contains("f3d:ProfilePlacement")
    }));
    let held = f3d_native(ir)
        .design_parameter_scopes
        .iter()
        .map(|scope| scope.operand_places.len())
        .sum::<usize>();
    assert_eq!(held, 2);
}
