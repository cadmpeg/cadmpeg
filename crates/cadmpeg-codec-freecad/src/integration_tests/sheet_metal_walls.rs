// SPDX-License-Identifier: Apache-2.0
//! `SheetMetal` walls of CC0 recipes: a 100 by 60 by 2 mm plate and a wall on
//! its edge at y = 60, z = 2, which runs from x = 100 to x = 0.

use std::io::{Cursor, Read};
use std::path::Path;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendPosition, Flange, FlangeHeight, FlangeWidth, HeightDatum, RadiusSide, ReliefShape,
    SheetMetalKind,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::archive_entries;
use crate::FcstdCodec;

const EPS: f64 = 1.0e-12;
const NATIVE_WALL: &str = "feature.sheet-metal-wall-not-transferred";

struct Decoded {
    ir: CadIr,
    /// The messages of the losses of walls that stay native.
    refused: Vec<String>,
}

fn recipe(file: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures/recipes")
        .join(format!("{file}.FCStd"));
    std::fs::read(path).expect("CC0 recipe")
}

/// `file` with the one occurrence of `from` in its document replaced.
fn recipe_with(file: &str, from: &str, to: &str) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(recipe(file))).expect("recipe archive");
    let entries = (0..archive.len())
        .map(|index| {
            let mut entry = archive.by_index(index).expect("entry");
            let name = entry.name().expect("entry name").into_owned();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).expect("entry bytes");
            if name == "Document.xml" {
                let document = String::from_utf8(data).expect("UTF-8 document");
                assert_eq!(document.matches(from).count(), 1, "{from}");
                data = document.replace(from, to).into_bytes();
            }
            (name, data)
        })
        .collect::<Vec<_>>();
    archive_entries(
        &entries
            .iter()
            .map(|(name, data)| (name.as_str(), data.as_slice()))
            .collect::<Vec<_>>(),
    )
}

fn decode(file: &str) -> Decoded {
    decode_bytes(recipe(file))
}

fn decode_bytes(bytes: Vec<u8>) -> Decoded {
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("recipe decode");
    let refused = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == NATIVE_WALL)
        .map(|loss| loss.message.clone())
        .collect();
    Decoded {
        ir: decoded.ir().clone(),
        refused,
    }
}

fn number<T>(ir: &CadIr, dimension: &Dimension<T>, literal: impl Fn(&T) -> f64) -> f64 {
    match dimension {
        Dimension::Literal(value) => literal(value),
        Dimension::Parameter(id) | Dimension::Negated(id) => {
            let parameter = ir.design.parameters.iter().find(|p| &p.id == id);
            let Some(ParameterValue::Number(value)) = parameter.and_then(|p| p.value.as_ref())
            else {
                panic!("number parameter")
            };
            value.get()
        }
    }
}

struct Expected {
    height: f64,
    degrees: f64,
    datum: HeightDatum,
    position: BendPosition,
    gaps: Option<[f64; 2]>,
    edges: usize,
}

const WALL: Expected = Expected {
    height: 20.0,
    degrees: 90.0,
    datum: HeightDatum::OuterSharp,
    position: BendPosition::MaterialInside,
    gaps: None,
    edges: 1,
};

fn flange(decoded: &Decoded) -> &Flange {
    decoded
        .ir
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::SheetMetal(sheet) => match &sheet.kind {
                SheetMetalKind::Flange(flange) => Some(flange),
                _ => None,
            },
            _ => None,
        })
        .unwrap_or_else(|| panic!("flange; refused: {:?}", decoded.refused))
}

#[test]
fn a_wall_states_the_flange_that_its_stored_shape_has() {
    let gapped = |gaps| Expected {
        gaps: Some(gaps),
        ..WALL
    };
    for (file, expected) in [
        ("1.1.4-S02a", WALL),
        (
            "1.1.4-S02b",
            Expected {
                height: 25.0,
                ..WALL
            },
        ),
        (
            "1.1.4-S02c",
            Expected {
                degrees: 60.0,
                position: BendPosition::OuterRadiusInside,
                ..WALL
            },
        ),
        (
            "1.1.4-S02d",
            Expected {
                datum: HeightDatum::InnerSharp,
                ..WALL
            },
        ),
        (
            "1.1.4-S02e",
            Expected {
                position: BendPosition::AtEdge,
                ..WALL
            },
        ),
        ("0.21.2-S02f", gapped([30.0, 20.0])),
        ("1.0.2-S02f", gapped([30.0, 20.0])),
        ("1.1.4-S02f", gapped([30.0, 20.0])),
        ("1.1.4-S02g", gapped([30.0, 10.0])),
        ("1.1.4-S03a", Expected { edges: 2, ..WALL }),
        ("1.1.4-S06a", WALL),
    ] {
        let decoded = decode(file);
        let flange = flange(&decoded);
        let ir = &decoded.ir;
        assert!(decoded.refused.is_empty(), "{file}");
        let Some(FlangeHeight::Distance(height)) = &flange.height else {
            panic!("{file}: height")
        };
        assert!(
            (number(ir, height, |value| value.get()) - expected.height).abs() < EPS,
            "{file}"
        );
        let angle = number(ir, flange.angle.as_ref().expect("angle"), |v| v.get());
        assert!(
            (angle - expected.degrees.to_radians()).abs() < EPS,
            "{file}"
        );
        let radius = number(ir, flange.bend.radius.as_ref().expect("radius"), |v| {
            v.get()
        });
        assert!((radius - 1.0).abs() < EPS, "{file}");
        assert_eq!(flange.bend.radius_side, Some(RadiusSide::Inside), "{file}");
        assert_eq!(flange.height_datum, Some(expected.datum), "{file}");
        assert_eq!(flange.position, Some(expected.position), "{file}");
        match (&flange.width, expected.gaps) {
            (Some(FlangeWidth::Full), None) => {}
            (
                Some(FlangeWidth::FromEnds {
                    first: Some(first),
                    second: Some(second),
                }),
                Some(gaps),
            ) => {
                assert!(
                    (number(ir, first, |v| v.get()) - gaps[0]).abs() < EPS,
                    "{file}"
                );
                assert!(
                    (number(ir, second, |v| v.get()) - gaps[1]).abs() < EPS,
                    "{file}"
                );
            }
            (width, _) => panic!("{file}: {width:?}"),
        }
        let Picks::Named(edges) = &flange.edges.picks else {
            panic!("{file}: edges")
        };
        assert_eq!(edges.as_slice().len(), expected.edges, "{file}");
        assert!(
            edges.as_slice().iter().all(|edge| edge.resolved.is_some()),
            "{file}: the edges are those of the plate's stored state"
        );
    }
}

#[test]
fn a_wall_keeps_its_relief_and_what_the_flange_does_not_state() {
    for (file, shape, width) in [
        ("1.1.4-S02f", "fcstd:Rectangle", 0.8),
        ("1.1.4-S06a", "fcstd:Round", 3.0),
    ] {
        let decoded = decode(file);
        let relief = flange(&decoded).bend.relief.as_ref().expect("relief");
        let Some(ReliefShape::Native(name)) = &relief.shape else {
            panic!("{file}: {:?}", relief.shape)
        };
        assert_eq!(name.as_str(), shape);
        let stored = relief.width.as_ref().expect("relief width");
        assert!((number(&decoded.ir, stored, |v| v.get()) - width).abs() < EPS);
    }

    let options = |file: &str| {
        decode(file)
            .ir
            .design
            .features
            .iter()
            .find_map(|feature| match &feature.definition.operation {
                FeatureOperation::SheetMetal(sheet) => Some(sheet.native_options.clone()),
                _ => None,
            })
            .expect("sheet metal")
    };
    let single = options("1.1.4-S02a");
    let Some(NativeOption::Real(Dimension::Literal(k_factor))) =
        single.get(&cadmpeg_ir::codec_name!("fcstd:kfactor"))
    else {
        panic!("K-factor")
    };
    assert!((k_factor.get() - 0.44).abs() < EPS);
    let miter = cadmpeg_ir::codec_name!("fcstd:AutoMiter");
    assert!(!single.contains_key(&miter));
    assert!(options("1.1.4-S03a").contains_key(&miter));
}

#[test]
fn a_wall_that_the_flange_cannot_state_stays_native_and_says_why() {
    for (file, reason) in [
        ("1.1.4-S09a", "its sketch is a section across the edge"),
        ("1.1.4-S11a", "it is stored in its unfolded state"),
    ] {
        let decoded = decode(file);
        let [message] = decoded.refused.as_slice() else {
            panic!("{file}: {:?}", decoded.refused)
        };
        assert!(message.contains(reason), "{file}: {message}");
        assert!(!decoded.ir.design.features.iter().any(|feature| matches!(
            feature.definition.operation,
            FeatureOperation::SheetMetal(_)
        )));
        let kept = decoded
            .ir
            .design
            .features
            .iter()
            .find_map(|feature| match &feature.definition.operation {
                FeatureOperation::Native { native_options, .. }
                    if native_options
                        .contains_key(&cadmpeg_ir::codec_name!("fcstd:Proxy.class")) =>
                {
                    Some(native_options)
                }
                _ => None,
            })
            .expect("native wall");
        assert!(kept.contains_key(&cadmpeg_ir::codec_name!("fcstd:length")));
    }
}

#[test]
fn a_wall_with_a_bend_position_of_no_stored_example_stays_native() {
    let index = |value: u8| {
        format!(
            "doc=\"Bend Type\" attr=\"0\" ro=\"0\" hide=\"0\" status=\"2097152\">\n                    \
             <Integer value=\"{value}\""
        )
    };
    let decoded = decode_bytes(recipe_with("1.1.4-S02a", &index(1), &index(2)));
    let [message] = decoded.refused.as_slice() else {
        panic!("{:?}", decoded.refused)
    };
    assert!(
        message.contains("its bend position is Thickness Outside"),
        "{message}"
    );
}
