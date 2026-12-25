// SPDX-License-Identifier: Apache-2.0
//! A wall stored in its unfolded state, a pocket across its bend, and a fold
//! that turns it back, in CC0 recipes: a 100 by 60 by 2 mm plate with a wall of
//! 20 mm at 90 degrees, inside radius 1 mm, K-factor 0.44.

use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sheet_metal::{BendAllowance, BendSet, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions, DecodeResult, Exactness};

use crate::test_support::of_object;
use crate::test_support::test_archive::{assert_valid_document, entry_payloads, rewrite_entry};
use crate::FcstdCodec;

const DERIVED: &str = "feature.sheet-metal-unfold-derived";
const NATIVE_WALL: &str = "feature.sheet-metal-wall-not-transferred";
const NATIVE_FOLD: &str = "feature.sheet-metal-not-transferred";
const RECIPES: [&str; 3] = ["0.21.2-S12a", "1.0.2-S12a", "1.1.4-S12a"];

fn recipe(file: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures/recipes")
        .join(format!("{file}.FCStd"));
    std::fs::read(path).expect("CC0 recipe")
}

fn decode(bytes: Vec<u8>) -> DecodeResult {
    FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("recipe decode")
}

/// The recipe `file` with each `from` in the stored property `name` of `object`
/// replaced by `to`, and its shapes as they are.
fn changed(file: &str, object: &str, name: &str, from: &str, to: &str) -> Vec<u8> {
    rewrite_entry(&recipe(file), "Document.xml", |data| {
        let text = std::str::from_utf8(data).expect("Document.xml is UTF-8");
        let data_at = text.find("<ObjectData").expect("object data");
        let object_at = data_at
            + text[data_at..]
                .find(&format!("<Object name=\"{object}\""))
                .expect("object");
        let start = object_at
            + text[object_at..]
                .find(&format!("<Property name=\"{name}\""))
                .expect("property");
        let end = start + text[start..].find("</Property>").expect("end of property");
        let stored = &text[start..end];
        assert!(stored.contains(from), "{stored}");
        format!(
            "{}{}{}",
            &text[..start],
            stored.replace(from, to),
            &text[end..]
        )
        .into_bytes()
    })
}

fn messages<'a>(result: &'a DecodeResult, code: &str) -> Vec<&'a str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

/// The feature that `object` is read as. The derived unfold of a wall is not it.
fn operation<'a>(ir: &'a CadIr, object: &str) -> (&'a FeatureId, &'a FeatureOperation) {
    ir.design
        .features
        .iter()
        .find(|feature| of_object(feature, object) && !feature.id.as_str().ends_with(":unfold"))
        .map(|feature| (&feature.id, &feature.definition.operation))
        .expect("recipe feature")
}

fn unfold(ir: &CadIr) -> Option<(&FeatureId, &SheetMetal)> {
    ir.design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::SheetMetal(sheet)
                if matches!(sheet.kind, SheetMetalKind::Unfold { .. }) =>
            {
                Some((&feature.id, sheet.as_ref()))
            }
            _ => None,
        })
}

fn kind<'a>(ir: &'a CadIr, object: &str) -> &'a SheetMetalKind {
    match operation(ir, object).1 {
        FeatureOperation::SheetMetal(sheet) => &sheet.kind,
        other => panic!("{object} is {other:?}"),
    }
}

fn is_native(ir: &CadIr, object: &str) -> bool {
    matches!(operation(ir, object).1, FeatureOperation::Native { .. })
}

#[test]
fn a_cut_in_the_flat_is_between_an_unfold_and_a_refold() {
    for file in RECIPES {
        let result = decode(recipe(file));
        let ir = result.ir();
        let (unfold_id, _) = unfold(ir).unwrap_or_else(|| panic!("{file}: no unfold"));
        assert!(matches!(kind(ir, "Bend"), SheetMetalKind::Flange(_)));
        assert!(matches!(
            operation(ir, "FlatCut").1,
            FeatureOperation::Extrude(_)
        ));
        assert!(matches!(
            kind(ir, "Refold"),
            SheetMetalKind::Refold {
                bends: Some(BendSet::All)
            }
        ));

        let (members, rollback) = ir
            .design
            .containers
            .iter()
            .find_map(|container| match container {
                Container::Ordered {
                    kind: OrderedKind::Body,
                    members,
                    rollback,
                    ..
                } => Some((members, rollback)),
                _ => None,
            })
            .expect("Body");
        let id = |object| Member::Feature(operation(ir, object).0.clone());
        let expected = [
            id("Sketch"),
            id("Pad"),
            id("Bend"),
            Member::Feature(unfold_id.clone()),
            id("Sketch001"),
            id("FlatCut"),
            id("FoldLine"),
            id("Refold"),
        ];
        assert_eq!(members.as_slice(), expected, "{file}");
        assert!(matches!(rollback, Some(Rollback::End)));
        assert!(ir.design.scopes[0]
            .current
            .iter()
            .any(|state| state.at == Position::After(id("Refold"))));
        assert!(messages(&result, NATIVE_WALL).is_empty());
        assert!(messages(&result, NATIVE_FOLD).is_empty());
        assert_valid_document(ir);
    }
}

#[test]
fn the_unfold_is_derived_and_has_the_stored_flat_shape() {
    for file in RECIPES {
        let result = decode(recipe(file));
        let ir = result.ir();
        let (id, sheet) = unfold(ir).expect("unfold");
        let after = |id: &FeatureId| {
            let at = Evaluated::State(Position::After(Member::Feature(id.clone())));
            ir.design
                .evaluations
                .iter()
                .any(|evaluation| evaluation.of == at)
        };
        assert!(after(id), "{file}");
        assert!(!after(operation(ir, "Bend").0), "{file}");
        let note = result
            .source_fidelity()
            .annotations
            .exactness()
            .get(id.as_str())
            .expect("exactness of the unfold");
        assert_eq!(note.entity(), Exactness::Derived);
        let [message] = messages(&result, DERIVED)[..] else {
            panic!("{file}: {:?}", messages(&result, DERIVED))
        };
        // 90 degrees about 1 + 0.44 * 2 mm.
        assert!(message.contains("2.95309709437"), "{message}");

        let SheetMetalKind::Unfold {
            fixed: Some(fixed),
            bends: Some(BendSet::All),
        } = &sheet.kind
        else {
            panic!("{file}: {:?}", sheet.kind)
        };
        assert_eq!(
            fixed.at,
            Anchor::Pinned(Position::After(Member::Feature(
                operation(ir, "Pad").0.clone()
            )))
        );
        let Picks::Named(picks) = &fixed.picks else {
            panic!("{fixed:?}")
        };
        assert!(matches!(picks.as_slice(), [pick] if pick.resolved.is_some()));
    }
}

#[test]
fn a_refold_keeps_the_values_of_its_fold() {
    let result = decode(recipe("1.1.4-S12a"));
    let FeatureOperation::SheetMetal(sheet) = operation(result.ir(), "Refold").1 else {
        panic!("refold")
    };
    let option = |name| sheet.native_options.get(&name);
    assert!(matches!(
        option(cadmpeg_ir::codec_name!("fcstd:BendLine")),
        Some(NativeOption::Selection(_))
    ));
    assert!(matches!(
        option(cadmpeg_ir::codec_name!("fcstd:angle")),
        Some(NativeOption::Angle(_))
    ));
    assert!(matches!(
        option(cadmpeg_ir::codec_name!("fcstd:radius")),
        Some(NativeOption::Length(_))
    ));
    assert!(matches!(sheet.allowance, Some(BendAllowance::KFactor(_))));
}

/// The wall is the `Tip`, so the state after its unfold is the current one.
#[test]
fn an_unfolded_wall_at_the_tip_is_unfolded_in_the_current_model() {
    let result = decode(recipe("1.1.4-S11a"));
    let ir = result.ir();
    let (id, _) = unfold(ir).expect("unfold");
    assert!(ir.design.scopes[0].current.iter().any(|state| state.at
        == Position::After(Member::Feature(id.clone()))
        && !state.bodies.is_empty()));
    assert!(messages(&result, NATIVE_WALL).is_empty());
    assert!(messages(&result, "feature.output-not-stated").is_empty());
    assert_valid_document(ir);
}

#[test]
fn a_wall_that_its_flat_shape_contradicts_stays_native() {
    for (name, from, to) in [
        ("kfactor", "0.4400000000000000", "0.5000000000000000"),
        ("length", "20.0000000000000000", "21.0000000000000000"),
        ("radius", "1.0000000000000000", "2.0000000000000000"),
        ("angle", "90.0000000000000000", "80.0000000000000000"),
    ] {
        let result = decode(changed("1.1.4-S12a", "Bend", name, from, to));
        let ir = result.ir();
        assert!(is_native(ir, "Bend"), "{name}");
        assert!(unfold(ir).is_none(), "{name}");
        let [message] = messages(&result, NATIVE_WALL)[..] else {
            panic!("{name}: {:?}", messages(&result, NATIVE_WALL))
        };
        assert!(message.contains("is not the flat length"), "{message}");
        assert_valid_document(ir);
    }
}

#[test]
fn a_fold_that_differs_from_the_unfolded_wall_stays_native() {
    for (name, from, to, reason) in [
        (
            "kfactor",
            "0.4400000000000000",
            "0.5000000000000000",
            "its K-factor is not that of the wall",
        ),
        (
            "radius",
            "1.0000000000000000",
            "2.0000000000000000",
            "its radius is not that of the wall",
        ),
        (
            "angle",
            "90.0000000000000000",
            "80.0000000000000000",
            "its angle is not that of the wall",
        ),
        (
            "baseObject",
            "\"FlatCut\"",
            "\"Pad\"",
            "it does not fold the sheet of the unfolded wall",
        ),
        (
            "baseObject",
            "\"FlatCut\"",
            "\"Bend\"",
            "a member between the sheet it folds and it changes the Body",
        ),
    ] {
        let result = decode(changed("1.1.4-S12a", "Refold", name, from, to));
        let ir = result.ir();
        assert!(is_native(ir, "Refold"), "{name}");
        assert!(unfold(ir).is_some(), "{name}");
        let [message] = messages(&result, NATIVE_FOLD)[..] else {
            panic!("{name}: {:?}", messages(&result, NATIVE_FOLD))
        };
        assert!(message.contains(reason), "{message}");
        assert_valid_document(ir);
    }
}

/// The pocket stores the flat sheet without its cut here, and the refolded shape
/// still has it.
#[test]
fn a_fold_whose_shape_is_not_its_sheet_folded_back_stays_native() {
    let bytes = recipe("0.21.2-S12a");
    let uncut = entry_payloads(&bytes)
        .remove("PartShape4.brp")
        .expect("shape of the wall");
    let bytes = rewrite_entry(&bytes, "PartShape7.brp", |_| uncut.clone());
    let result = decode(bytes);
    assert!(is_native(result.ir(), "Refold"));
    assert!(unfold(result.ir()).is_some());
    let [message] = messages(&result, NATIVE_FOLD)[..] else {
        panic!("{:?}", messages(&result, NATIVE_FOLD))
    };
    assert!(
        message.contains("its stored shape is not the flat sheet folded back"),
        "{message}"
    );
}

/// The line is 7 mm before the bend of the wall, so it folds back no bend, and
/// the stored shape has no bend at it.
#[test]
fn a_fold_with_its_line_off_the_bend_stays_native() {
    let bytes = changed(
        "1.1.4-S12a",
        "FoldLine",
        "Geometry",
        "57.0000000000000000",
        "50.0000000000000000",
    );
    let result = decode(bytes);
    assert!(is_native(result.ir(), "Refold"));
    assert!(unfold(result.ir()).is_some());
    assert_eq!(messages(&result, NATIVE_FOLD).len(), 1);
    assert_valid_document(result.ir());
}
