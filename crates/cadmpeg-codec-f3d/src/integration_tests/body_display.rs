// SPDX-License-Identifier: Apache-2.0
//! The visibility and the opacity that a body-presentation record states.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::export::WritePath;
use cadmpeg_test_support::appearance::{shown_color, stated_color};
use cadmpeg_test_support::EditableDecodeResult;

use super::decode;
use crate::loss::F3dLossCode;
use crate::records::presentation::BODY_PRESENTATION_TYPE_VERSION;
use crate::test_support::body_display_fixture::{f3d_with_body_display, Display};
use crate::test_support::native_fixture::f3d_native;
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
    let ir = result.ir();
    let bodies = ir.geometry.bodies.iter();
    let bodies = bodies.filter_map(|body| shown_color(ir, &body.id));
    let faces = ir.geometry.faces.iter();
    let faces = faces.filter_map(|face| stated_color(ir, &face.id));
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
    for (version, shown) in [(12, true), (13, false), (18, false), (20, false)] {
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

/// Decode the design of `display`, set the visibility of its body to `edited`,
/// and write it. Returns the decoded written file and the number of charged
/// assumptions on the display flag.
fn write_visibility(display: Display, edited: bool) -> (EditableDecodeResult, usize) {
    let bytes = f3d_with_body_display(&synthetic_geometry_smbh(), display);
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the generated design");
    let (mut ir, _, fidelity) = result.into_parts();
    ir.geometry.bodies[0].visible = Some(edited);
    let mut written = Vec::new();
    let report = F3dCodec
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .and_then(|plan| plan.write_to(&mut written))
        .expect("write the edited visibility");
    assert!(matches!(report.write_path(), WritePath::Patched { .. }));
    let code = F3dLossCode::WriterBodyDisplayAssumed.kind();
    let assumed = report
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .count();
    (decode(written), assumed)
}

/// The visibility of the browser node and the display flag of the one body.
fn stored_flags(result: &EditableDecodeResult) -> (bool, Option<bool>) {
    let native = f3d_native(result.ir());
    let [visibility] = native.body_visibilities.as_slice() else {
        panic!("one body visibility")
    };
    let shown = visibility.display.map(|display| display.shown);
    (visibility.visible, shown)
}

/// An edit that hides a body clears its display flag and leaves its browser
/// node, and an edit that shows it sets the flag again.
#[test]
fn a_visibility_edit_writes_the_display_flag() {
    for (flag, edited) in [(1, false), (0, true)] {
        let (written, assumed) = write_visibility(Display { flag, ..SHOWN }, edited);
        assert_eq!(visible(&written), Some(edited));
        assert_eq!(stored_flags(&written), (true, Some(edited)));
        assert_eq!(assumed, 0);
    }
}

/// The meaning of the display flag of another record version is assumed, so an
/// edit writes the browser node with it and charges the assumption.
#[test]
fn a_visibility_edit_of_another_record_version_writes_the_browser_node_and_charges() {
    for version in [13, 18, 20] {
        for (flag, edited) in [(1, false), (0, true)] {
            let display = Display {
                version,
                flag,
                ..SHOWN
            };
            let (written, assumed) = write_visibility(display, edited);
            assert_eq!(visible(&written), Some(edited), "version {version}");
            assert_eq!(
                stored_flags(&written),
                (edited, Some(edited)),
                "version {version}"
            );
            assert_eq!(assumed, 1, "version {version}");
        }
    }
}
