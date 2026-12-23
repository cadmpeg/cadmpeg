// SPDX-License-Identifier: Apache-2.0
//! The form, the dimensions, the position and the side that a design states
//! for a hem.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::records::feature::scope::DesignFeatureKind;
use crate::test_support::design_facts::{rows, scalar, wire};
use crate::test_support::hem_fixture::{f3d_with_hem, Hem};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

const AT_EDGE: u32 = 3;
const TANGENT: u32 = 4;
const OPEN: u32 = 1;
const ROLLED: u32 = 2;
const DOUBLE: u32 = 3;
const TEARDROP: u32 = 4;
const UNNAMED: u32 = 5;
const FLAT: u32 = 6;

const EARLIER_FRAME: &str = "feature.hem-earlier-frame-assumed";
const PLAIN: Hem = Hem {
    version: 7,
    other_type: false,
    unclosed: false,
    position: AT_EDGE,
    flipped: false,
    form: OPEN,
    degrees: None,
    gap: Some(2.0),
    length: Some(8.0),
    radius: None,
    setback: None,
};

/// The design, the one sheet-metal operation that holds `hem`, and whether
/// its frame is charged as an earlier one.
fn decode(hem: Hem) -> (Value, Value, bool) {
    let bytes = f3d_with_hem(&synthetic_geometry_smbh(), hem);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let ir = wire(result.ir());
    let mut operations = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "sheet_metal");
    let operation = operations
        .next()
        .unwrap_or_else(|| {
            panic!(
                "a hem: {} {:#?}",
                ir["design"]["features"],
                result.report().losses
            )
        })
        .clone();
    assert!(operations.next().is_none(), "one hem");
    assert_eq!(operation["value"]["kind"]["kind"], "hem", "{operation}");
    let mut codes = result.report().losses.iter().map(|loss| &loss.code);
    let assumed = codes.any(|code| code.to_string().ends_with(EARLIER_FRAME));
    (ir, operation["value"].clone(), assumed)
}

/// `hem` has the form `kind` whose dimensions are `values`.
fn assert_form(hem: Hem, kind: &str, values: &[(&str, f64)]) -> Value {
    let (ir, operation, assumed) = decode(hem);
    assert_eq!(assumed, hem.version != 7);
    let form = &operation["kind"]["value"]["form"];
    assert_eq!(form["kind"], kind, "{form}");
    for (name, expected) in values {
        let actual = scalar(&ir, &form["value"][name]);
        assert!((actual - expected).abs() < 1e-9, "{name}: {actual}");
    }
    operation
}

#[test]
fn an_open_hem_states_its_own_gap() {
    let hem = assert_form(PLAIN, "open", &[("length", 8.0), ("gap", 2.0)]);
    let hem = &hem["kind"]["value"];
    assert_eq!(hem["form"]["value"]["length_basis"], "outer_apex");
    assert_eq!(hem["position"], "at_edge");
    assert_eq!(hem["side"], "selected_edge_face");
}

#[test]
fn a_hem_before_version_seven_states_its_form_under_a_loss() {
    for version in [4, 6] {
        let hem = Hem { version, ..PLAIN };
        assert_form(hem, "open", &[("length", 8.0), ("gap", 2.0)]);
    }
}

#[test]
fn an_earlier_hem_whose_frame_closes_in_no_grammar_keeps_its_values() {
    let open = Hem {
        version: 6,
        unclosed: true,
        ..PLAIN
    };
    assert_form(open, "open", &[("length", 8.0), ("gap", 2.0)]);
    let teardrop = Hem {
        form: TEARDROP,
        radius: Some(4.0),
        ..open
    };
    let values = [("radius", 4.0), ("length", 8.0), ("gap", 2.0)];
    assert_form(teardrop, "teardrop", &values);
}

#[test]
fn a_hem_of_another_registered_type_is_no_version_seven_hem() {
    let hem = Hem {
        other_type: true,
        ..PLAIN
    };
    let bytes = f3d_with_hem(&synthetic_geometry_smbh(), hem);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let native = f3d_native(result.ir());
    let mut hems = native
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.kind() == DesignFeatureKind::Hem);
    assert!(hems.next().expect("a Hem scope").hem_operation().is_none());
}

#[test]
fn a_flipped_tangent_flat_hem_states_its_position_and_side() {
    let hem = Hem {
        form: FLAT,
        flipped: true,
        position: TANGENT,
        ..PLAIN
    };
    let hem = assert_form(hem, "flat", &[("length", 8.0)]);
    assert_eq!(hem["kind"]["value"]["position"], "tangent_to_side");
    assert_eq!(hem["kind"]["value"]["side"], "opposite_face");
}

#[test]
fn a_rolled_hem_states_its_radius_and_angle() {
    let hem = Hem {
        form: ROLLED,
        gap: None,
        length: None,
        radius: Some(3.0),
        degrees: Some(270.0),
        ..PLAIN
    };
    let values = [("radius", 3.0), ("angle", 1.5 * std::f64::consts::PI)];
    assert_form(hem, "rolled", &values);
}

#[test]
fn a_teardrop_hem_states_its_radius_length_and_gap() {
    let hem = Hem {
        form: TEARDROP,
        radius: Some(4.0),
        ..PLAIN
    };
    let values = [("radius", 4.0), ("length", 8.0), ("gap", 2.0)];
    assert_form(hem, "teardrop", &values);
}

#[test]
fn a_form_without_a_type_keeps_its_dimensions_as_options() {
    for form in [DOUBLE, UNNAMED] {
        let hem = Hem {
            form,
            setback: Some(1.5),
            ..PLAIN
        };
        let (ir, operation, _) = decode(hem);
        let stated = &operation["kind"]["value"]["form"];
        assert_eq!(stated["kind"], "native", "{operation}");
        let options = &operation["native_options"];
        for (name, expected) in [("gap", 2.0), ("length", 8.0), ("setback", 1.5)] {
            let option = &options[format!("f3d:hem_{name}")]["value"];
            let actual = scalar(&ir, option);
            assert!((actual - expected).abs() < 1e-9, "{name}: {actual}");
        }
        let code = &options["f3d:hem_form"]["value"]["value"];
        assert_eq!(code.as_u64(), (form == UNNAMED).then_some(5), "{options}");
    }
}
