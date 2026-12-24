// SPDX-License-Identifier: Apache-2.0
//! Base walls and folds of CC0 recipe sheets.

use std::io::Cursor;
use std::path::Path;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::{
    BendLineFace, BendZone, LineSide, RadiusSide, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::{NativeOption, Thickness, WallSide};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions, DecodeResult};

use crate::test_support::of_object;
use crate::test_support::test_archive::{assert_valid_document, rewrite_entry};
use crate::FcstdCodec;

const NOT_TRANSFERRED: &str = "feature.sheet-metal-not-transferred";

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

fn feature<'a>(ir: &'a CadIr, object: &str) -> &'a Feature {
    ir.design
        .features
        .iter()
        .find(|feature| of_object(feature, object))
        .expect("recipe feature")
}

fn sheet_metal<'a>(ir: &'a CadIr, object: &str) -> &'a SheetMetal {
    match &feature(ir, object).definition.operation {
        FeatureOperation::SheetMetal(operation) => operation,
        other => panic!("{object} is {other:?}"),
    }
}

/// The value of the parameter `name` that `dimension` binds to.
fn bound<T: std::fmt::Debug>(ir: &CadIr, dimension: &Dimension<T>, name: &str) -> f64 {
    let Dimension::Parameter(id) = dimension else {
        panic!("{name} is {dimension:?}")
    };
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == *id)
        .expect("bound parameter");
    assert_eq!(
        parameter.name.as_ref().map(NonBlankString::as_str),
        Some(name)
    );
    match &parameter.value {
        Some(ParameterValue::Number(value)) => value.get(),
        other => panic!("{name} is {other:?}"),
    }
}

/// `bytes` with the last property `name` of the document set from `from` to
/// `to`.
fn with_property(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    rewrite_entry(bytes, "Document.xml", |data| {
        let text = std::str::from_utf8(data).expect("Document.xml is UTF-8");
        let at = text
            .rfind(&format!("<Property name=\"{name}\""))
            .expect("stored property");
        let (head, tail) = text.split_at(at);
        let (from, to) = (format!("value=\"{from}\""), format!("value=\"{to}\""));
        let end = tail.find("</Property>").expect("terminated property");
        assert!(tail[..end].contains(&from), "{}", &tail[..end]);
        format!("{head}{}", tail.replacen(&from, &to, 1)).into_bytes()
    })
}

/// `bytes` with the K-factor of the first object that stores one, the wall,
/// changed.
fn with_wall_factor(bytes: &[u8]) -> Vec<u8> {
    rewrite_entry(bytes, "Document.xml", |data| {
        let text = std::str::from_utf8(data).expect("Document.xml is UTF-8");
        let at = text
            .find("<Property name=\"kfactor\"")
            .expect("stored K-factor");
        let (head, tail) = text.split_at(at);
        let stored = "value=\"0.4400000000000000\"";
        let end = tail.find("</Property>").expect("terminated property");
        assert!(tail[..end].contains(stored), "{}", &tail[..end]);
        format!(
            "{head}{}",
            tail.replacen(stored, "value=\"0.5000000000000000\"", 1)
        )
        .into_bytes()
    })
}

fn assert_native_with_loss(result: &DecodeResult, object: &str, cause: &str) {
    let operation = &feature(result.ir(), object).definition.operation;
    let FeatureOperation::Native { native_options, .. } = operation else {
        panic!("{object} is {operation:?}")
    };
    assert!(!native_options.is_empty());
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == NOT_TRANSFERRED)
        .collect::<Vec<_>>();
    let [loss] = losses.as_slice() else {
        panic!("{losses:?}")
    };
    assert!(loss.message.contains(cause), "{loss:?}");
    assert_valid_document(result.ir());
}

/// The sketch runs 50 mm and then turns left by 30 mm. The stored solid lies
/// outside the turn and has a bend cylinder of radius 1 one millimetre from
/// the profile.
#[test]
fn a_base_wall_is_a_contour_flange() {
    for file in ["0.21.2-S08a", "1.1.4-S08a"] {
        let result = decode(recipe(file));
        let ir = result.ir();
        let SheetMetalKind::ContourFlange {
            profile,
            edges: None,
            width: None,
            extent: Some(Span::Between { start, end }),
            thickness:
                Some(Thickness::OneSide {
                    value: Some(thickness),
                    side: Some(WallSide::Right),
                }),
            bend,
            vertex_bends,
            rule: None,
        } = &sheet_metal(ir, "BaseBend").kind
        else {
            panic!("{file}: {:?}", sheet_metal(ir, "BaseBend"))
        };
        let Picks::Named(picks) = &profile.picks else {
            panic!("{profile:?}")
        };
        let [pick] = picks.as_slice() else {
            panic!("{picks:?}")
        };
        assert!(matches!(pick.target, PickTarget::Sketch(_)));
        assert!(matches!(**start, Limit::AtOrigin));
        let Limit::Amount(length) = &**end else {
            panic!("{end:?}")
        };
        assert_eq!(bound(ir, length, "Length"), 40.0);
        assert_eq!(bound(ir, thickness, "Thickness"), 2.0);
        assert_eq!(
            bound(ir, bend.radius.as_ref().expect("radius"), "Radius"),
            1.0
        );
        assert_eq!(bend.radius_side, Some(RadiusSide::Inside));
        assert!(vertex_bends.is_empty());
        assert!(result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code.local_code() != NOT_TRANSFERRED));
        assert_valid_document(ir);
    }
}

/// The line lies on the top of a flat sheet, 57 mm from the end that stays
/// flat in the stored solid, and the far part is turned up beyond it. The two
/// files store opposite values of `invertbend` with one solid. The K-factor of
/// the wall before the fold is changed here, so that wall stays native and the
/// fold folds back no bend of it.
#[test]
fn a_fold_is_a_bend_along_its_line() {
    for file in ["0.21.2-S12a", "1.1.4-S12a"] {
        let result = decode(with_wall_factor(&recipe(file)));
        let ir = result.ir();
        let operation = sheet_metal(ir, "Refold");
        let SheetMetalKind::Bend {
            line,
            angle: Some(angle),
            radius: Some(radius),
            radius_side,
            flat_length: None,
            zone,
            line_face,
            fixed_side,
        } = &operation.kind
        else {
            panic!("{file}: {operation:?}")
        };
        let Picks::Named(picks) = &line.picks else {
            panic!("{line:?}")
        };
        let [pick] = picks.as_slice() else {
            panic!("{picks:?}")
        };
        assert!(matches!(pick.target, PickTarget::SketchEntity(_)));
        assert_eq!(bound(ir, angle, "angle"), 90.0_f64.to_radians());
        assert_eq!(bound(ir, radius, "radius"), 1.0);
        assert_eq!(*radius_side, Some(RadiusSide::Inside));
        assert_eq!(*zone, Some(BendZone::MovingSide));
        assert_eq!(*line_face, Some(BendLineFace::Inner));
        assert_eq!(*fixed_side, Some(LineSide::Left));
        let options = operation.native_options.iter().collect::<Vec<_>>();
        let [(name, NativeOption::Real(factor))] = options.as_slice() else {
            panic!("{options:?}")
        };
        assert_eq!(name.to_string(), "fcstd:kfactor");
        assert_eq!(bound(ir, factor, "kfactor"), 0.44);
        assert!(result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code.local_code() != NOT_TRANSFERRED));
        assert_valid_document(ir);
    }
}

#[test]
fn an_unfolded_fold_stays_native() {
    let bytes = with_property(&recipe("1.1.4-S12a"), "unfold", "false", "true");
    assert_native_with_loss(&decode(bytes), "Refold", "shows the sheet unfolded");
}

#[test]
fn a_base_wall_that_its_solid_contradicts_stays_native() {
    let bytes = with_property(
        &recipe("1.1.4-S08a"),
        "Length",
        "40.0000000000000000",
        "41.0000000000000000",
    );
    assert_native_with_loss(&decode(bytes), "BaseBend", "length and direction");
}
