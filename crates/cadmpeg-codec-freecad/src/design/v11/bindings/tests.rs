// SPDX-License-Identifier: Apache-2.0
//! Bound Boolean properties: what reads them, and the loss of one that nothing
//! reads.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_core::serde_erase;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use crate::loss::FreecadLossCode;
use crate::test_support::link_list_property;
use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;

const PROFILE: &str =
    r#"<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>"#;

fn number(name: &str, kind: &str, value: f64) -> String {
    format!(
        r#"<Property name="{name}" type="App::Property{kind}"><Float value="{value}"/></Property>"#
    )
}

fn selector(name: &str, value: i64) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyEnumeration"><Integer value="{value}"/></Property>"#
    )
}

/// The Boolean property `name` that stores `value` and is bound to the cell
/// `A1` of the document's sheet.
fn bound(name: &str, value: bool) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyBool"><Bool value="{value}"/></Property><Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="{name}" expression="Sheet.A1"/></ExpressionEngine></Property>"#
    )
}

/// The sizes of a box.
fn sizes() -> String {
    ["Length", "Width", "Height"]
        .map(|name| number(name, "Length", 2.0))
        .concat()
}

/// A sheet whose cell `A1` holds 1 where `cell` is true and 0 where it is not,
/// a placed sketch, a datum plane, a box, and the object `Target`. Gives the decoded
/// document and the messages of the losses of its unread Boolean properties.
fn decode(cell: bool, kind: &str, properties: &str) -> (CadIr, Vec<String>) {
    decode_all(cell, &[("Target", kind, properties)])
}

/// As [`decode`], with the objects `(name, type, properties)` in place of
/// `Target`.
fn decode_all(cell: bool, objects: &[(&str, &str, &str)]) -> (CadIr, Vec<String>) {
    let cell = u8::from(cell);
    let sizes = sizes();
    let total = objects.len() + 4;
    let named = objects
        .iter()
        .map(|(name, kind, _)| format!(r#"<Object name="{name}" type="{kind}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    let stored = objects
        .iter()
        .map(|(name, _, properties)| {
            let count = properties.matches("<Property ").count();
            format!(
                r#"<Object name="{name}"><Properties Count="{count}">{properties}</Properties></Object>"#
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let placement = r#"<Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="2" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties>"#;
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="{total}"><Object name="Sheet" type="Spreadsheet::Sheet"/><Object name="Sketch" type="Sketcher::SketchObject"/><Object name="Plane" type="PartDesign::Plane"/><Object name="Seed" type="Part::Box"/>{named}</Objects>
<ObjectData Count="{total}">
<Object name="Sheet"><Properties Count="1"><Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" content="{cell}"/></Cells></Property></Properties></Object>
<Object name="Sketch">{placement}</Object>
<Object name="Plane">{placement}</Object>
<Object name="Seed"><Properties Count="3">{sizes}</Properties></Object>
{stored}
</ObjectData></Document>"#
    );
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    let code = FreecadLossCode::FeatureOperandNotTransferred.note("").code;
    let messages = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == code
                && loss
                    .message
                    .contains("has no place in the design operation")
        })
        .map(|loss| loss.message.clone())
        .collect();
    (decoded.ir().clone(), messages)
}

fn target(ir: &CadIr) -> &Feature {
    ir.design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Target"))
        .unwrap()
}

/// The value at `path` in the operation of `Target`.
fn stated(ir: &CadIr, path: &str) -> Option<Value> {
    serde_erase::json::to_value(&target(ir).definition.operation)
        .unwrap()
        .pointer(path)
        .cloned()
}

fn helix() -> String {
    [
        PROFILE.to_owned(),
        r#"<Property name="Base" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property><Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>"#.to_owned(),
        selector("Mode", 0),
        number("Pitch", "Length", 4.0),
        number("Height", "Length", 12.0),
        number("Turns", "FloatConstraint", 3.0),
        number("Growth", "Distance", 0.0),
        number("Angle", "Angle", 0.0),
    ]
    .concat()
}

fn draft() -> String {
    r#"<Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Seed" count="1"><Sub value="Face1"/></LinkSub></Property><Property name="NeutralPlane" type="App::PropertyLinkSub"><LinkSub value="Plane" count="1"><Sub value=""/></LinkSub></Property>"#.to_owned()
        + &number("Angle", "Angle", 5.0)
}

fn hole() -> String {
    [
        PROFILE.to_owned(),
        number("Diameter", "Length", 3.0),
        selector("DepthType", 1),
        selector("DrillPoint", 0),
    ]
    .concat()
}

fn pattern() -> String {
    r#"<Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property><Property name="Occurrences" type="App::PropertyIntegerConstraint"><Integer value="3"/></Property>"#.to_owned()
        + &number("Length", "Length", 30.0)
}

fn pad() -> String {
    PROFILE.to_owned() + &number("Length", "Length", 8.0)
}

#[test]
fn a_flip_reads_the_bound_reversal_for_each_stored_value() {
    for (kind, properties, path, sense) in [
        (
            "PartDesign::AdditiveHelix",
            helix(),
            "/value/helix/placement/after",
            "parameter",
        ),
        (
            "PartDesign::Draft",
            draft(),
            "/value/pull/after",
            "parameter",
        ),
        (
            "PartDesign::LinearPattern",
            pattern(),
            "/value/layout/value/first/direction/after",
            "parameter",
        ),
        // A hole drills against the profile's normal unless it is reversed.
        (
            "PartDesign::Hole",
            hole(),
            "/value/direction/after",
            "negated",
        ),
    ] {
        for reversed in [false, true] {
            let properties = properties.clone() + &bound("Reversed", reversed);
            let (ir, losses) = decode(reversed, kind, &properties);
            assert_eq!(
                stated(&ir, path),
                Some(json!([{"kind": "flip", "value": {
                    "kind": sense,
                    "value": "fcstd:design:parameter#Target:Reversed",
                }}])),
                "{kind} {reversed}"
            );
            assert!(losses.is_empty(), "{kind} {reversed}: {losses:?}");
        }
    }
}

/// The parameters of a stage belong to the multi-transform that lists it.
#[test]
fn the_flip_of_a_pattern_stage_reads_the_bound_reversal_of_the_stage() {
    let multi = [
        link_list_property("Originals", &["Seed"]),
        link_list_property("Transformations", &["Row"]),
    ]
    .concat();
    for reversed in [false, true] {
        let stage = pattern() + &bound("Reversed", reversed);
        let (ir, losses) = decode_all(
            reversed,
            &[
                ("Row", "PartDesign::LinearPattern", &stage),
                ("Target", "PartDesign::MultiTransform", &multi),
            ],
        );
        assert_eq!(
            stated(&ir, "/value/layout/value/first/direction/after"),
            Some(json!([{"kind": "flip", "value": {
                "kind": "parameter",
                "value": "fcstd:design:parameter#Row:Reversed",
            }}])),
            "{reversed}"
        );
        assert!(losses.is_empty(), "{reversed}: {losses:?}");
    }
}

#[test]
fn an_unbound_reversal_that_is_false_has_no_flip() {
    let (ir, _) = decode(false, "PartDesign::AdditiveHelix", &helix());
    let after = stated(&ir, "/value/helix/placement/after");
    assert!(after.is_none_or(|steps| steps == json!([])));
}

#[test]
fn an_extrusion_along_its_profile_normal_reads_the_bound_reversal() {
    // A pocket cuts against the profile normal unless it is reversed.
    for (kind, sense) in [
        ("PartDesign::Pad", "parameter"),
        ("PartDesign::Pocket", "negated"),
    ] {
        for reversed in [false, true] {
            let properties = pad() + &bound("Reversed", reversed);
            let (ir, losses) = decode(reversed, kind, &properties);
            assert_eq!(
                stated(&ir, "/value/direction/reversed"),
                Some(json!({
                    "kind": sense,
                    "value": "fcstd:design:parameter#Target:Reversed",
                })),
                "{kind} {reversed}"
            );
            assert!(losses.is_empty(), "{kind} {reversed}: {losses:?}");
        }
    }
}

#[test]
fn a_bound_suppression_is_live_and_decides_the_state() {
    for suppressed in [false, true] {
        let properties = pad() + &bound("Suppressed", suppressed);
        let (ir, losses) = decode(suppressed, "PartDesign::Pad", &properties);
        let feature = target(&ir);
        assert!(
            matches!(&feature.suppressed, Some(Dimension::Parameter(id)) if id.as_str() == "fcstd:design:parameter#Target:Suppressed"),
            "{:?}",
            feature.suppressed
        );
        assert!(ir
            .is_stateless(&feature.id, None)
            .is_ok_and(|stateless| stateless == suppressed));
        assert!(losses.is_empty(), "{losses:?}");
    }
}

#[test]
fn an_attached_sketch_reads_its_bound_reversal() {
    let support = r#"<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Plane" sub=""/></LinkSubList></Property><Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property>"#;
    for reversed in [false, true] {
        let properties = support.to_owned() + &bound("MapReversed", reversed);
        let (ir, losses) = decode(reversed, "Sketcher::SketchObject", &properties);
        let sketch = ir
            .design
            .sketches
            .iter()
            .find(|sketch| sketch.id.as_str() == "fcstd:design:sketch#Target")
            .unwrap();
        let sketch = serde_erase::json::to_value(&sketch.plane)
            .unwrap()
            .to_string();
        assert!(
            sketch.contains("\"fcstd:design:parameter#Target:MapReversed\""),
            "{sketch}"
        );
        assert!(losses.is_empty(), "{losses:?}");
    }
}

#[test]
fn a_bound_flag_that_the_operation_cannot_read_is_a_loss() {
    let properties = pad() + &bound("Midplane", true);
    let (ir, losses) = decode(true, "PartDesign::Pad", &properties);
    let [loss] = losses.as_slice() else {
        panic!("{losses:?}");
    };
    assert!(loss.contains("Midplane = Sheet.A1"), "{loss}");
    assert!(ir
        .design
        .parameters
        .iter()
        .any(|parameter| parameter.id.as_str() == "fcstd:design:parameter#Target:Midplane"));
}

#[test]
fn only_a_helical_sweep_takes_a_hand() {
    let hands = |ir: &CadIr| {
        ir.design
            .parameters
            .iter()
            .filter(|parameter| parameter.id.as_str().ends_with(":hand"))
            .count()
    };
    let properties = sizes() + &bound("LeftHanded", true);
    let (ir, losses) = decode(true, "Part::Box", &properties);
    assert_eq!(hands(&ir), 0);
    assert_eq!(losses.len(), 1, "{losses:?}");

    let properties = helix() + &bound("LeftHanded", true);
    let (ir, losses) = decode(true, "PartDesign::AdditiveHelix", &properties);
    assert_eq!(hands(&ir), 1);
    assert!(losses.is_empty(), "{losses:?}");
}
