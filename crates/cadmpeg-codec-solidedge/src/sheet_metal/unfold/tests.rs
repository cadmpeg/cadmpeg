// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;

use super::bends::bend_faces;
use crate::test_support::{
    bends_proxy, face_record, kind_document, topology_proxy, BendSpec, Operand,
};

const EPS_VALUE: f64 = 1e-9;
/// Bytes after the function name of the bends proxy of an unfold (§15.6).
const UNFOLD_BENDS: usize = 96;

fn decode(function: &str) -> DecodeResult {
    crate::test_support::decode(kind_document(function, &Operand::None, &[], &[]))
}

fn decode_bends(function: &str, proxy: &[u8], after: usize) -> DecodeResult {
    crate::test_support::decode(kind_document(
        function,
        &Operand::Proxy(proxy, after),
        &[],
        &[],
    ))
}

fn option_value<'a>(result: &'a DecodeResult, name: &str) -> Option<&'a NativeOption> {
    let FeatureOperation::SheetMetal(sheet) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected a sheet-metal operation");
    };
    sheet
        .native_options
        .iter()
        .find_map(|(key, value)| (key.as_str() == format!("solidedge:{name}")).then_some(value))
}

fn option_mm(result: &DecodeResult, name: &str) -> Option<f64> {
    match option_value(result, name)? {
        NativeOption::Length(Dimension::Literal(length)) => Some(length.get()),
        _ => None,
    }
}

fn option_angle(result: &DecodeResult, name: &str) -> Option<f64> {
    match option_value(result, name)? {
        NativeOption::Angle(Dimension::Literal(angle)) => Some(angle.get()),
        _ => None,
    }
}

fn kind(result: &DecodeResult) -> &SheetMetalKind {
    let FeatureOperation::SheetMetal(sheet) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected a sheet-metal operation");
    };
    &sheet.kind
}

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .filter(|code| code.starts_with("sheet-metal."))
        .collect()
}

#[test]
fn an_unfold_is_stated_without_operands() {
    let result = decode("JMUnfoldFunction");
    assert!(matches!(
        kind(&result),
        SheetMetalKind::Unfold {
            fixed: None,
            bends: None
        }
    ));
    assert_eq!(codes(&result), ["sheet-metal.bend-operand-unread"]);
}

#[test]
fn a_refold_is_stated_without_operands() {
    let result = decode("JMRefoldFunction");
    assert!(matches!(
        kind(&result),
        SheetMetalKind::Refold { bends: None }
    ));
    assert_eq!(codes(&result), ["sheet-metal.bend-operand-unread"]);
}

/// §15.6: the proxy at 68 bytes of an unfold selects the stationary face and
/// the one at 96 bytes the bends; the proxy of a refold selects the bends.
#[test]
fn the_topology_proxies_state_the_stationary_face_and_the_bends() {
    use cadmpeg_ir::design::ops::sheet_metal::BendSet;
    use cadmpeg_ir::design::selection::Picks;
    let record = face_record(23, [0.0, 0.0, 0.0], 0.003);
    let proxy = &topology_proxy(6, 7, 1, &record)[8..];
    for (function, after) in [
        ("JMUnfoldFunction", 68),
        ("JMUnfoldFunction", UNFOLD_BENDS),
        ("JMRefoldFunction", 68),
    ] {
        let result = decode_bends(function, proxy, after);
        let (fixed, bends) = match kind(&result) {
            SheetMetalKind::Unfold { fixed, bends } => (fixed.as_ref(), bends.as_ref()),
            SheetMetalKind::Refold { bends } => (None, bends.as_ref()),
            other => panic!("expected an unfold or a refold, found {other:?}"),
        };
        let bends = bends.map(|bends| match bends {
            BendSet::Selected(selection) => selection,
            BendSet::All => panic!("expected selected bends"),
        });
        let is_fixed = function == "JMUnfoldFunction" && after == 68;
        let (stated, other) = if is_fixed {
            (fixed, bends)
        } else {
            (bends, fixed)
        };
        let Some(Picks::Named(members)) = stated.map(|selection| &selection.picks) else {
            panic!("expected a selection of {function} at {after}, found {stated:?}");
        };
        assert_eq!(members.as_slice().len(), 1);
        assert!(other.is_none());
        let unread = codes(&result).contains(&"sheet-metal.bend-operand-unread".to_owned());
        assert_eq!(unread, function == "JMUnfoldFunction");
        assert_eq!(
            crate::test_support::design_errors(&result),
            Vec::<String>::new()
        );
    }
}

#[test]
fn the_bends_proxy_of_an_unfold_states_the_bend_width_and_radii() {
    let proxy = bends_proxy(&BendSpec {
        radii: [0.003, 0.001],
        widths: [0.04, 0.04],
        ..BendSpec::default()
    });
    let result = decode_bends("JMUnfoldFunction", &proxy, UNFOLD_BENDS);
    assert!((option_mm(&result, "bend_width").unwrap() - 40.0).abs() <= EPS_VALUE);
    assert!((option_mm(&result, "bend_inside_radius").unwrap() - 1.0).abs() <= EPS_VALUE);
    assert!((option_mm(&result, "bend_outside_radius").unwrap() - 3.0).abs() <= EPS_VALUE);
}

#[test]
fn the_bends_proxy_of_an_unfold_states_the_bend_angle_of_any_span() {
    for angle in [
        std::f64::consts::FRAC_PI_4,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::FRAC_PI_3,
        3.0 * std::f64::consts::FRAC_PI_4,
    ] {
        let proxy = bends_proxy(&BendSpec {
            angle,
            ..BendSpec::default()
        });
        let faces = bend_faces(&proxy_with_frame(&proxy)).unwrap();
        assert!((faces.angle - angle).abs() <= EPS_VALUE);
        let result = decode_bends("JMUnfoldFunction", &proxy, UNFOLD_BENDS);
        assert!((option_angle(&result, "bend_angle").unwrap() - angle).abs() <= EPS_VALUE);
    }
}

#[test]
fn a_bends_proxy_with_a_zero_or_full_turn_angle_states_no_bend() {
    for angle in [0.0, std::f64::consts::TAU] {
        let proxy = bends_proxy(&BendSpec {
            angle,
            ..BendSpec::default()
        });
        assert!(bend_faces(&proxy_with_frame(&proxy)).is_none());
    }
}

#[test]
fn the_radii_of_the_two_groups_may_come_in_either_order() {
    let proxy = bends_proxy(&BendSpec {
        radii: [0.001, 0.003],
        widths: [0.03, 0.03],
        ..BendSpec::default()
    });
    let faces = bend_faces(&proxy_with_frame(&proxy)).unwrap();
    assert!((faces.inside_radius - 0.001).abs() <= EPS_VALUE);
    assert!((faces.outside_radius - 0.003).abs() <= EPS_VALUE);
    assert!((faces.width - 0.03).abs() <= EPS_VALUE);
}

#[test]
fn an_unfold_with_an_unreadable_bends_proxy_adds_no_bend_options() {
    let result = decode_bends("JMUnfoldFunction", &[0_u8; 100], UNFOLD_BENDS);
    assert!(option_mm(&result, "bend_width").is_none());
    assert_eq!(codes(&result), ["sheet-metal.bend-operand-unread"]);
}

fn proxy_with_frame(body: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0_u8; 8];
    bytes.extend_from_slice(body);
    bytes
}
