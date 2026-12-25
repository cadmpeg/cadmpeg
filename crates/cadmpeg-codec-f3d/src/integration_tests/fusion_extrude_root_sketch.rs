// SPDX-License-Identifier: Apache-2.0
//! Cuts in a component from a Sketch of the root component, where the component
//! moved after the cut.

use std::io::Cursor;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickContext, Picks};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::F3dCodec;

/// Where the one stored placement of a profile in `bytes` puts the corners
/// `corners` of the root Sketch in the component of the cut.
fn placed(bytes: &[u8], corners: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = result.ir();
    let validation = cadmpeg_ir::validate_neutral(ir).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");

    let mut held = Vec::new();
    for feature in &ir.design.features {
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            continue;
        };
        let placement = extrude
            .native_options
            .iter()
            .find(|(name, _)| name.as_str() == "f3d:ProfilePlacement");
        let Picks::Named(picks) = &extrude.profile.picks else {
            panic!("a read profile: {feature:?}");
        };
        let Some((_, NativeOption::Frame(frame))) = placement else {
            assert!(picks.as_slice().iter().all(|pick| pick.context.is_none()));
            continue;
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
            assert_eq!(own.0.len(), 2, "{own:?}");
        }
        held.push((feature.id.as_str(), frame));
    }
    let [(cut, frame)] = held.as_slice() else {
        panic!("one moved cut: {held:?}");
    };
    let omitted = F3dLossCode::FeatureDesignOperandOmitted.kind();
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == omitted
            && loss.message.contains(cut)
            && loss.message.contains("f3d:ProfilePlacement")
    }));

    let (origin, x, y) = (
        frame.origin.get(),
        *frame.x_axis.as_raw(),
        *frame.y_axis.as_raw(),
    );
    corners.map(|[u, v]| {
        assert!((origin.z + u * x.z + v * y.z).abs() < 1e-9);
        [origin.x + u * x.x + v * y.x, origin.y + u * x.y + v * y.y]
    })
}

fn assert_corners(found: [[f64; 2]; 2], expected: [[f64; 2]; 2]) {
    for (found, expected) in found.iter().flatten().zip(expected.iter().flatten()) {
        assert!((found - expected).abs() < 1e-9, "{found} for {expected}");
    }
}

#[test]
fn a_nested_component_keeps_its_place_in_the_root_component_at_the_cut() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_root_sketch_nested_moved.f3d");
    // The pocket spans x 2 to 6 and y 1 to 4 in its component.
    assert_corners(
        placed(bytes, [[-7.0, 47.0], [-4.0, 51.0]]),
        [[2.0, 4.0], [6.0, 1.0]],
    );
}

#[test]
fn a_component_pasted_into_a_component_that_moves_keeps_its_place_at_the_cut() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_root_sketch_pasted_moved.f3d");
    // The pocket spans x 2 to 6 and y 2 to 6 in its component.
    assert_corners(
        placed(bytes, [[52.0, 2.0], [56.0, 6.0]]),
        [[2.0, 2.0], [6.0, 6.0]],
    );
}
