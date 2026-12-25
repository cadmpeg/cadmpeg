// SPDX-License-Identifier: Apache-2.0
//! The K-factor of `SheetMetal` objects of CC0 recipes, stated as the bend
//! allowance of their feature, and the automatic miter of walls on two
//! adjacent edges of a 100 by 60 by 2 mm plate.

use std::f64::consts::FRAC_PI_2;
use std::io::Cursor;
use std::path::Path;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, CornerSeamForm, Flange, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions, DecodeResult};

use crate::test_support::of_object;
use crate::test_support::test_archive::{assert_valid_document, rewrite_entry};
use crate::FcstdCodec;

const EPS: f64 = 1.0e-12;
/// A stored coordinate is a decimal of 15 significant digits.
const EPS_VERTEX_MM: f64 = 1.0e-6;
const NOT_STATED: &str = "feature.operand-not-transferred";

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

/// The document of `bytes` with `from` replaced by `to`, once, after the start
/// of property `name` of object `object`.
fn with_property(bytes: &[u8], object: &str, name: &str, from: &str, to: &str) -> Vec<u8> {
    rewrite_entry(bytes, "Document.xml", |data| {
        let text = std::str::from_utf8(data).expect("Document.xml is UTF-8");
        let data = text.find("<ObjectData").expect("object data");
        let owner = data
            + text[data..]
                .find(&format!("<Object name=\"{object}\""))
                .expect("object");
        let at = owner
            + text[owner..]
                .find(&format!("<Property name=\"{name}\""))
                .expect("property");
        let end = at + text[at..].find("</Property>").expect("terminated property");
        assert!(text[at..end].contains(from), "{}", &text[at..end]);
        format!(
            "{}{}{}",
            &text[..at],
            text[at..end].replacen(from, to, 1),
            &text[end..]
        )
        .into_bytes()
    })
}

fn sheet_metal<'a>(ir: &'a CadIr, object: &str) -> &'a SheetMetal {
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| of_object(feature, object))
        .expect("recipe feature");
    match &feature.definition.operation {
        FeatureOperation::SheetMetal(operation) => operation,
        other => panic!("{object} is {other:?}"),
    }
}

fn flange(ir: &CadIr) -> &Flange {
    match &sheet_metal(ir, "Bend").kind {
        SheetMetalKind::Flange(flange) => flange,
        other => panic!("{other:?}"),
    }
}

/// The parameter that `dimension` binds to.
fn bound<'a, T: std::fmt::Debug>(ir: &'a CadIr, dimension: &Dimension<T>) -> &'a DesignParameter {
    let Dimension::Parameter(id) = dimension else {
        panic!("{dimension:?}")
    };
    ir.design
        .parameters
        .iter()
        .find(|parameter| parameter.id == *id)
        .expect("bound parameter")
}

fn assert_bound<T: std::fmt::Debug>(ir: &CadIr, dimension: &Dimension<T>, name: &str, value: f64) {
    let parameter = bound(ir, dimension);
    assert_eq!(
        parameter.name.as_ref().map(NonBlankString::as_str),
        Some(name)
    );
    let Some(ParameterValue::Number(found)) = &parameter.value else {
        panic!("{name}: {:?}", parameter.value)
    };
    assert!((found.get() - value).abs() < EPS, "{name}: {}", found.get());
}

fn assert_k_factor(ir: &CadIr, object: &str, name: &str, value: f64) {
    let sheet = sheet_metal(ir, object);
    let Some(BendAllowance::KFactor(factor)) = &sheet.allowance else {
        panic!("{object}: {:?}", sheet.allowance)
    };
    assert_bound(ir, factor, name, value);
}

/// The messages of the operands that the design does not state.
fn not_stated(result: &DecodeResult) -> Vec<&str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == NOT_STATED)
        .map(|loss| loss.message.as_str())
        .collect()
}

fn has_option(sheet: &SheetMetal, name: &str) -> bool {
    sheet
        .native_options
        .keys()
        .any(|key| key.to_string() == name)
}

#[test]
fn the_unfolded_wall_measures_its_k_factor_from_the_inside_face() {
    let highest = |file: &str, axis: fn(cadmpeg_ir::math::Point3) -> f64| {
        decode(recipe(file))
            .ir()
            .geometry
            .points
            .iter()
            .map(|point| axis(point.position().get()))
            .fold(f64::NEG_INFINITY, f64::max)
    };
    // The bend of radius 1 ends 1 above the top of the plate, at z = 2.
    let straight = highest("1.1.4-S02a", |point| point.z) - 3.0;
    let flat = highest("1.1.4-S11a", |point| point.y);
    assert!((straight - 17.0).abs() < EPS_VERTEX_MM, "{straight}");
    // The bend starts at y = 57 and turns through a right angle.
    let zone = flat - 57.0 - straight;
    assert!(
        (zone - FRAC_PI_2 * (1.0 + 0.44 * 2.0)).abs() < EPS_VERTEX_MM,
        "{zone}"
    );
}

#[test]
fn a_k_factor_is_the_bend_allowance_of_its_feature() {
    for (file, object, name) in [
        ("1.1.4-S02a", "Bend", "kfactor"),
        ("0.21.2-S02f", "Bend", "kfactor"),
        ("1.0.2-S02f", "Bend", "kfactor"),
        ("1.1.4-S06a", "Bend", "kfactor"),
        ("1.1.4-S05a", "Bend", "kfactor"),
        ("1.1.4-S05a", "CornerRelief", "kfactor"),
        ("1.1.4-S05a", "FlatPattern", "KFactor"),
        ("1.1.4-S13d", "FlatPattern", "KFactor"),
        ("1.1.4-S12a", "Refold", "kfactor"),
    ] {
        let result = decode(recipe(file));
        assert_k_factor(result.ir(), object, name, 0.44);
        assert!(
            !has_option(sheet_metal(result.ir(), object), &format!("fcstd:{name}")),
            "{file}"
        );
        assert!(
            not_stated(&result)
                .iter()
                .all(|message| !message.contains("K-factor")),
            "{file}: {:?}",
            not_stated(&result)
        );
        assert_valid_document(result.ir());
    }
}

#[test]
fn a_k_factor_keeps_the_expression_that_drives_it() {
    let bytes = with_property(
        &recipe("1.1.4-S02a"),
        "Bend",
        "ExpressionEngine",
        "<ExpressionEngine count=\"0\">",
        "<ExpressionEngine count=\"1\">\n<Expression path=\"kfactor\" expression=\"0.4 + 0.04\"/>",
    );
    let result = decode(bytes);
    let ir = result.ir();
    assert_k_factor(ir, "Bend", "kfactor", 0.44);
    let Some(BendAllowance::KFactor(factor)) = &sheet_metal(ir, "Bend").allowance else {
        panic!("K-factor")
    };
    assert!(
        !matches!(
            bound(ir, factor).definition,
            ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Number { .. })))
        ),
        "{:?}",
        bound(ir, factor).definition
    );
}

#[test]
fn a_k_factor_outside_the_sheet_stays_a_native_option() {
    for stored in ["1.5000000000000000", "-0.5000000000000000"] {
        let bytes = with_property(
            &recipe("1.1.4-S02a"),
            "Bend",
            "kfactor",
            "0.4400000000000000",
            stored,
        );
        let result = decode(bytes);
        let sheet = sheet_metal(result.ir(), "Bend");
        assert!(sheet.allowance.is_none());
        let Some(NativeOption::Real(factor)) = sheet
            .native_options
            .get(&cadmpeg_ir::codec_name!("fcstd:kfactor"))
        else {
            panic!("{:?}", sheet.native_options)
        };
        assert_bound(
            result.ir(),
            factor,
            "kfactor",
            stored.parse().expect("number"),
        );
        assert!(not_stated(&result)
            .iter()
            .any(|message| message.contains("K-factor that puts the neutral line outside")));
    }
}

#[test]
fn an_automatic_miter_is_an_open_corner_with_the_gap_that_the_shape_has() {
    for (file, gap) in [
        ("0.21.2-S03a", 0.5),
        ("1.1.4-S03a", 0.5),
        ("1.1.4-S03b", 0.5),
        ("1.1.4-S05a", 0.5),
        ("1.1.4-S03e", 0.8),
    ] {
        let result = decode(recipe(file));
        let ir = result.ir();
        let Some(CornerSeamForm::Open { gap: Some(stated) }) = &flange(ir).corner else {
            panic!("{file}: {:?}", flange(ir).corner)
        };
        assert_bound(ir, stated, "minGap", gap);

        let sheet = sheet_metal(ir, "Bend");
        let Some(NativeOption::Length(limit)) = sheet
            .native_options
            .get(&cadmpeg_ir::codec_name!("fcstd:maxExtendDist"))
        else {
            panic!("{file}: {:?}", sheet.native_options)
        };
        assert_bound(ir, limit, "maxExtendDist", 5.0);
        assert!(!has_option(sheet, "fcstd:AutoMiter"), "{file}");
        let losses = not_stated(&result);
        assert!(
            losses
                .iter()
                .any(|message| message.contains("limit of the wall extension")),
            "{file}: {losses:?}"
        );
        assert!(
            losses
                .iter()
                .all(|message| !message.contains("automatic miter")),
            "{file}: {losses:?}"
        );
        assert_valid_document(ir);
    }
}

#[test]
fn walls_on_edges_that_do_not_meet_state_no_corner() {
    let result = decode(recipe("1.1.4-S02a"));
    assert!(flange(result.ir()).corner.is_none());
    assert!(!has_option(
        sheet_metal(result.ir(), "Bend"),
        "fcstd:maxExtendDist"
    ));
    assert!(not_stated(&result)
        .iter()
        .all(|message| !message.contains("common corner")));
}

/// The wall stays a flange, with its miter in native options and a loss.
fn assert_miter_not_stated(bytes: Vec<u8>, gap: f64) {
    let result = decode(bytes);
    let ir = result.ir();
    assert!(flange(ir).corner.is_none());
    let sheet = sheet_metal(ir, "Bend");
    assert!(has_option(sheet, "fcstd:AutoMiter"));
    let Some(NativeOption::Length(stored)) = sheet
        .native_options
        .get(&cadmpeg_ir::codec_name!("fcstd:minGap"))
    else {
        panic!("{:?}", sheet.native_options)
    };
    assert_bound(ir, stored, "minGap", gap);
    assert!(not_stated(&result)
        .iter()
        .any(|message| message.contains("automatic miter")));
}

#[test]
fn a_gap_that_the_shape_does_not_have_is_no_open_corner() {
    assert_miter_not_stated(
        with_property(
            &recipe("1.1.4-S03a"),
            "Bend",
            "minGap",
            "0.5000000000000000",
            "0.6000000000000000",
        ),
        0.6,
    );
}

#[test]
fn a_wall_that_does_not_end_square_to_its_edge_has_no_open_corner() {
    let square = "1 97.50000000000000000 57.00000000000000000 2.00000000000000000 \
                  1.00000000000000000 -0.00000000000000000 0.00000000000000000 \
                  0.00000000000000000 1.00000000000000000 0.00000000000000000 ";
    let slanted = "1 97.50000000000000000 57.00000000000000000 2.00000000000000000 \
                   0.80000000000000000 0.60000000000000000 0.00000000000000000 \
                   -0.60000000000000000 0.80000000000000000 0.00000000000000000 ";
    let bytes = rewrite_entry(&recipe("1.1.4-S03a"), "Bend.Shape.brp", |data| {
        let text = std::str::from_utf8(data).expect("text shape");
        assert_eq!(text.matches(square).count(), 1);
        text.replace(square, slanted).into_bytes()
    });
    assert_miter_not_stated(bytes, 0.5);
}
