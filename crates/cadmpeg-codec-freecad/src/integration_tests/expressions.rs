// SPDX-License-Identifier: Apache-2.0
//! Expressions of CC0 files, and the limits of the formula reader.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions, DecodeResult};

use crate::loss::FreecadLossCode;
use crate::test_support::of_object;
use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/freecad_fcstd/fixtures")
}

fn decode(bytes: Vec<u8>) -> DecodeResult {
    FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("document decode")
}

fn recipe(name: &str) -> DecodeResult {
    let path = fixtures().join("recipes").join(format!("{name}.FCStd"));
    let decoded = decode(std::fs::read(path).expect("CC0 recipe"));
    assert_valid_document(decoded.ir());
    decoded
}

/// The parameter `name` of the feature of object `object`.
fn parameter<'a>(ir: &'a CadIr, object: &str, name: &str) -> &'a DesignParameter {
    let prefix = format!("fcstd:design:parameter#{object}:");
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.id.as_str().starts_with(&prefix)
                && parameter.name.as_ref().map(NonBlankString::as_str) == Some(name)
        })
        .unwrap_or_else(|| panic!("{object}.{name}: {:?}", ir.design.parameters))
}

/// The canonical text of the parameter's expression, and the names of the
/// parameters it reads.
fn neutral(ir: &CadIr, parameter: &DesignParameter) -> (String, Vec<String>) {
    let wire = json::to_value(&parameter.definition).unwrap();
    assert_eq!(wire["value"]["kind"], "neutral", "{wire}");
    let names = wire["value"]["value"]["refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reference| {
            let id = reference["target"]["value"].as_str().unwrap();
            let read = ir
                .design
                .parameters
                .iter()
                .find(|parameter| parameter.id.as_str() == id)
                .unwrap_or_else(|| panic!("{id}"));
            read.name
                .as_ref()
                .map_or_else(|| id.to_owned(), |name| name.as_str().to_owned())
        })
        .collect();
    let text = wire["value"]["value"]["text"].as_str().unwrap().to_owned();
    (text, names)
}

fn charged(decoded: &DecodeResult, code: FreecadLossCode) -> Vec<&str> {
    let code = code.note("").code;
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn a_coil_sketch_and_the_hand_of_its_helix_follow_the_cells() {
    for (name, left) in [("1.1.4-F13a", false), ("1.1.4-F13b", true)] {
        let decoded = recipe(name);
        let ir = decoded.ir();
        let angle = parameter(ir, "Sketch", "AttachmentOffset.Rotation.Angle");
        assert_eq!(
            neutral(ir, angle),
            (
                "(1 - 2 * $0) * atan($1 / (2 * pi * $2))".to_owned(),
                ["left_handed", "pitch", "radius"]
                    .map(str::to_owned)
                    .to_vec()
            ),
            "{name}"
        );

        let flag = parameter(ir, "AdditiveHelix", "LeftHanded");
        assert_eq!(flag.kind, Some(ValueKind::Boolean), "{name}");
        assert_eq!(flag.value, Some(ParameterValue::Boolean(left)), "{name}");
        assert_eq!(
            neutral(ir, flag),
            ("round($0) != 0".to_owned(), vec!["left_handed".to_owned()]),
            "{name}"
        );

        let helix = ir
            .design
            .features
            .iter()
            .find(|feature| of_object(feature, "AdditiveHelix"))
            .unwrap();
        let FeatureOperation::HelicalSweep(sweep) = &helix.definition.operation else {
            panic!("{name}: {:?}", helix.definition.operation);
        };
        let Some(Dimension::Parameter(hand)) = &sweep.helix.hand else {
            panic!("{name}: {:?}", sweep.helix.hand);
        };
        let hand = ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id == *hand)
            .unwrap();
        let expected = if left { "left" } else { "right" };
        assert_eq!(
            hand.value,
            Some(ParameterValue::Text(expected.to_owned())),
            "{name}"
        );
        assert_eq!(
            neutral(ir, hand),
            (
                "if($0, \"left\", \"right\")".to_owned(),
                vec!["LeftHanded".to_owned()]
            ),
            "{name}"
        );
        for code in [
            FreecadLossCode::ParameterBindingUnheld,
            FreecadLossCode::ParameterDependencyDropped,
            FreecadLossCode::ParameterExpressionDisagrees,
            FreecadLossCode::DesignSketchOffsetUnbound,
        ] {
            let messages = charged(&decoded, code);
            assert!(messages.is_empty(), "{name}: {messages:?}");
        }
    }
}

#[test]
fn the_offset_of_a_datum_plane_follows_its_expression() {
    for (name, component, text, read, value) in [
        ("1.1.4-F16d", "Base.y", "$0 / 2", "height", 15.0),
        ("1.1.4-F16e", "Base.z", "-$0 / 2", "Length", -5.0),
    ] {
        let decoded = recipe(name);
        let ir = decoded.ir();
        let offset = parameter(ir, "DatumPlane", &format!("AttachmentOffset.{component}"));
        assert_eq!(
            neutral(ir, offset),
            (text.to_owned(), vec![read.to_owned()]),
            "{name}"
        );
        let Some(ParameterValue::Number(stored)) = &offset.value else {
            panic!("{name}: {:?}", offset.value);
        };
        assert_eq!(stored.get(), value, "{name}");
        let plane = ir
            .design
            .features
            .iter()
            .find(|feature| of_object(feature, "DatumPlane"))
            .unwrap();
        let operation = json::to_value(&plane.definition.operation)
            .unwrap()
            .to_string();
        assert!(operation.contains(offset.id.as_str()), "{operation}");
        for code in [
            FreecadLossCode::ParameterBindingUnheld,
            FreecadLossCode::DesignSketchOffsetUnbound,
        ] {
            let messages = charged(&decoded, code);
            assert!(messages.is_empty(), "{name}: {messages:?}");
        }
    }
}

/// Every `FCStd` file of the corpus, in path order.
fn corpus() -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![fixtures()];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(folder).expect("corpus folder") {
            let path = entry.expect("corpus entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "FCStd")
            {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

#[test]
fn each_translated_expression_of_the_corpus_gives_its_stored_value() {
    let mut tested = 0;
    for path in corpus() {
        let decoded = decode(std::fs::read(&path).expect("corpus file"));
        let disagreements = charged(&decoded, FreecadLossCode::ParameterExpressionDisagrees);
        assert!(
            disagreements.is_empty(),
            "{}: {disagreements:?}",
            path.display()
        );
        let findings = cadmpeg_ir::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .filter(|finding| {
                finding.rule.as_str() == "design.parameter-cached-value-disagrees-expression-value"
            })
            .collect::<Vec<_>>();
        assert!(findings.is_empty(), "{}: {findings:?}", path.display());
        tested += decoded
            .ir()
            .design
            .parameters
            .iter()
            .filter(|parameter| {
                parameter.value.is_some()
                    && matches!(
                        &parameter.definition,
                        ParameterDefinition::Expression(Expression::Neutral(tree))
                            if tree.0.operands().next().is_some()
                    )
            })
            .count();
    }
    assert!(tested > 0);
}

/// A sheet whose cell `A2` holds `formula`, which can read `A1`, 1 mm.
fn sheet(formula: &str) -> DecodeResult {
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object name="Sheet" type="Spreadsheet::Sheet"/></Objects>
<ObjectData Count="1"><Object name="Sheet"><Properties Count="1">
<Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="2"><Cell address="A1" content="1 mm"/><Cell address="A2" content="={formula}"/></Cells></Property>
</Properties></Object></ObjectData></Document>"#
    );
    let decoded = decode(archive(&document));
    assert_valid_document(decoded.ir());
    decoded
}

fn cell_is_neutral(decoded: &DecodeResult) -> bool {
    let cell = decoded
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == "fcstd:design:parameter#Sheet:cell:A2")
        .expect("formula cell");
    matches!(
        cell.definition,
        ParameterDefinition::Expression(Expression::Neutral(_))
    )
}

#[test]
fn a_long_formula_translates_up_to_the_token_limit() {
    let sum = |terms: usize| vec!["A1"; terms].join(" + ");
    // 500 terms are 999 tokens, and 600 terms are more than the 1024 that the
    // reader takes.
    let within = sheet(&sum(500));
    assert!(cell_is_neutral(&within));
    assert!(charged(&within, FreecadLossCode::ParameterKindUnread).is_empty());
    let past = sheet(&sum(600));
    assert!(!cell_is_neutral(&past));
    assert_eq!(
        charged(&past, FreecadLossCode::ParameterKindUnread).len(),
        1
    );
}

#[test]
fn a_deep_formula_translates_up_to_the_depth_of_an_expression() {
    let nested = |depth: usize| format!("{}A1{}", "abs(".repeat(depth), ")".repeat(depth));
    assert!(cell_is_neutral(&sheet(&nested(20))));
    // The kind of a formula past the limit is not found, and the text stays.
    let past = sheet(&nested(100));
    assert!(!cell_is_neutral(&past));
    assert_eq!(
        charged(&past, FreecadLossCode::ParameterKindUnread).len(),
        1
    );
}
