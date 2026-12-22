// SPDX-License-Identifier: Apache-2.0
//! The visibility and the opacity that a body-presentation record states.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::EditableDecodeResult;

use super::decode;
use crate::loss::F3dLossCode;
use crate::records::presentation::BODY_PRESENTATION_TYPE_VERSION;
use crate::test_support::body_display_fixture::{f3d_with_body_display, Display};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::plan_inherited_write;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

const SHOWN: Display = Display {
    version: BODY_PRESENTATION_TYPE_VERSION,
    flag: 1,
    opacity: 1.0,
    appearance: true,
};

fn design(display: Display) -> EditableDecodeResult {
    decode(f3d_with_body_display(&synthetic_geometry_smbh(), display))
}

fn visible(result: &EditableDecodeResult) -> Option<bool> {
    let [body] = result.ir().geometry.bodies.as_slice() else {
        panic!("one body")
    };
    body.visible
}

/// The colours of the body and of its coloured faces.
fn colors(result: &EditableDecodeResult) -> Vec<cadmpeg_ir::topology::Color> {
    let geometry = &result.ir().geometry;
    let bodies = geometry.bodies.iter().filter_map(|body| body.color);
    let faces = geometry.faces.iter().filter_map(|face| face.color);
    bodies.chain(faces).collect()
}

fn count_losses(result: &EditableDecodeResult, code: F3dLossCode) -> usize {
    let losses = &result.report().losses;
    losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

fn opacity_losses(result: &EditableDecodeResult) -> usize {
    count_losses(result, F3dLossCode::BodyOpacityNative)
}

#[test]
fn the_display_flag_hides_a_body() {
    assert_eq!(visible(&design(SHOWN)), Some(true));
    let hidden = Display { flag: 0, ..SHOWN };
    let hidden = design(hidden);
    assert_eq!(visible(&hidden), Some(false));
    assert_eq!(count_losses(&hidden, F3dLossCode::BodyDisplayAssumed), 0);
}

#[test]
fn a_body_presentation_record_stores_the_display_flag_from_version_13() {
    for (version, shown) in [(12, true), (13, false), (18, false)] {
        let display = Display {
            version,
            flag: 0,
            ..SHOWN
        };
        let result = design(display);
        assert_eq!(visible(&result), Some(shown), "version {version}");
        assert_eq!(
            count_losses(&result, F3dLossCode::BodyDisplayAssumed),
            usize::from(!shown),
            "version {version}"
        );
    }
}

#[test]
fn the_opacity_of_a_body_multiplies_its_display_colours() {
    let opaque = design(SHOWN);
    let translucent = design(Display {
        opacity: 0.5,
        ..SHOWN
    });
    assert_eq!(visible(&translucent), Some(true));
    assert!(!colors(&opaque).is_empty());
    let expected = colors(&opaque)
        .iter()
        .map(|color| color.with_alpha(color.a() * 0.5).expect("a halved opacity"))
        .collect::<Vec<_>>();
    assert_eq!(colors(&translucent), expected);
    assert_eq!(opacity_losses(&translucent), 0);
}

#[test]
fn the_opacity_of_a_body_without_a_colour_charges_a_loss() {
    let colorless = Display {
        appearance: false,
        ..SHOWN
    };
    let opaque = design(colorless);
    assert!(colors(&opaque).is_empty());
    assert_eq!(opacity_losses(&opaque), 0);
    let translucent = design(Display {
        opacity: 0.5,
        ..colorless
    });
    assert!(colors(&translucent).is_empty());
    assert_eq!(opacity_losses(&translucent), 1);
}

/// An edit that hides a body clears its display flag and leaves its browser
/// node, and an edit that shows it sets the flag again.
#[test]
fn a_visibility_edit_writes_the_display_flag() {
    for (flag, edited) in [(1, false), (0, true)] {
        let bytes = f3d_with_body_display(&synthetic_geometry_smbh(), Display { flag, ..SHOWN });
        let result = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode the generated design");
        let (mut ir, _, fidelity) = result.into_parts();
        ir.geometry.bodies[0].visible = Some(edited);
        let mut written = Vec::new();
        plan_inherited_write(&ir, &fidelity, &mut written).expect("write the edited visibility");
        let written = decode(written);
        assert_eq!(visible(&written), Some(edited));
        let native = f3d_native(written.ir());
        let [visibility] = native.body_visibilities.as_slice() else {
            panic!("one body visibility")
        };
        assert!(visibility.visible);
        assert_eq!(
            visibility.display.map(|display| display.shown),
            Some(edited)
        );
    }
}
