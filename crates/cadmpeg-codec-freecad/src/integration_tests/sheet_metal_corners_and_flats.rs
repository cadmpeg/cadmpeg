// SPDX-License-Identifier: Apache-2.0
//! `SheetMetal` corner reliefs and flat patterns of CC0 recipes: a 100 by 60 by
//! 2 mm plate with walls on its edges at x = 100 and y = 60.

use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sheet_metal::{CornerRelief, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Picks, SetSelection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::rewrite_entry;
use crate::FcstdCodec;

const EPS: f64 = 1.0e-12;
const NATIVE_RELIEF: &str = "feature.sheet-metal-corner-relief-not-transferred";
const NATIVE_FLAT: &str = "feature.sheet-metal-flat-pattern-not-transferred";

struct Decoded {
    ir: CadIr,
    /// The code and the message of each loss.
    losses: Vec<(String, String)>,
}

impl Decoded {
    fn messages(&self, code: &str) -> Vec<&str> {
        self.losses
            .iter()
            .filter(|(found, _)| found == code)
            .map(|(_, message)| message.as_str())
            .collect()
    }

    fn sheet_metal(&self, wanted: impl Fn(&SheetMetalKind) -> bool) -> (&FeatureId, &SheetMetal) {
        self.ir
            .design
            .features
            .iter()
            .find_map(|feature| match &feature.definition.operation {
                FeatureOperation::SheetMetal(sheet) if wanted(&sheet.kind) => {
                    Some((&feature.id, sheet.as_ref()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("sheet metal feature; losses: {:?}", self.losses))
    }

    fn flat_pattern(&self) -> (&FeatureId, &SetSelection) {
        let (id, sheet) =
            self.sheet_metal(|kind| matches!(kind, SheetMetalKind::FlatPattern { .. }));
        let SheetMetalKind::FlatPattern { fixed: Some(fixed) } = &sheet.kind else {
            panic!("fixed face")
        };
        (id, fixed)
    }
}

fn recipe(file: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures/recipes")
        .join(format!("{file}.FCStd"));
    std::fs::read(path).expect("CC0 recipe")
}

/// The recipe `file` with the value of property `name` changed from `from` to
/// `to`, and its shapes as they are.
fn with_value(file: &str, name: &str, from: &str, to: &str) -> Vec<u8> {
    rewrite_entry(&recipe(file), "Document.xml", |data| {
        let text = std::str::from_utf8(data).expect("Document.xml is UTF-8");
        let (start, rest) = text
            .split_once(&format!("<Property name=\"{name}\""))
            .expect("property");
        let (attributes, rest) = rest.split_once(from).expect("stored value");
        assert!(!attributes.contains("</Property>"), "{name}: {attributes}");
        format!("{start}<Property name=\"{name}\"{attributes}{to}{rest}").into_bytes()
    })
}

fn decode(file: &str) -> Decoded {
    decode_bytes(recipe(file))
}

fn decode_bytes(bytes: Vec<u8>) -> Decoded {
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("recipe decode");
    let losses = decoded
        .report()
        .losses
        .iter()
        .map(|loss| (loss.code.local_code().to_owned(), loss.message.clone()))
        .collect();
    Decoded {
        ir: decoded.ir().clone(),
        losses,
    }
}

fn is_relief(kind: &SheetMetalKind) -> bool {
    matches!(kind, SheetMetalKind::CornerRelief { .. })
}

/// Whether `selection` names one entity of a stored state.
fn is_one_resolved(selection: &SetSelection) -> bool {
    let Picks::Named(picked) = &selection.picks else {
        return false;
    };
    matches!(picked.as_slice(), [pick] if pick.resolved.is_some())
}

#[test]
fn a_corner_relief_states_the_outline_that_its_stored_shape_has() {
    for (file, round, measure) in [
        ("1.1.4-S03a", true, 8.0),
        ("1.1.4-S03b", false, 4.0 * std::f64::consts::SQRT_2),
        ("1.1.4-S05a", true, 8.0),
        ("0.21.2-S03a", true, 8.0),
    ] {
        let decoded = decode(file);
        assert!(decoded.messages(NATIVE_RELIEF).is_empty(), "{file}");
        let (_, sheet) = decoded.sheet_metal(is_relief);
        let SheetMetalKind::CornerRelief { corners, relief } = &sheet.kind else {
            panic!("{file}")
        };
        let stated = match relief {
            CornerRelief::Round {
                diameter: Some(Dimension::Literal(diameter)),
            } if round => diameter.get(),
            CornerRelief::Square {
                width: Some(Dimension::Literal(width)),
            } if !round => width.get(),
            other => panic!("{file}: {other:?}"),
        };
        assert!((stated - measure).abs() < EPS, "{file}");
        let [corner] = corners.as_slice() else {
            panic!("{file}: one corner")
        };
        assert!(corner.iter().all(is_one_resolved), "{file}");
        assert_ne!(corner[0], corner[1], "{file}");
        assert!(
            matches!(
                sheet
                    .native_options
                    .get(&cadmpeg_ir::codec_name!("fcstd:Size")),
                Some(NativeOption::Length(Dimension::Parameter(_)))
            ),
            "{file}: the size stays a parameter"
        );
    }
}

#[test]
fn an_object_whose_shape_does_not_agree_stays_native_in_its_body() {
    for (file, name, from, to, code) in [
        (
            "1.1.4-S03a",
            "Size",
            "4.0000000000000000",
            "5.0000000000000000",
            NATIVE_RELIEF,
        ),
        (
            "1.1.4-S05a",
            "KFactor",
            "0.4400000000000000",
            "0.5000000000000000",
            NATIVE_FLAT,
        ),
    ] {
        let decoded = decode_bytes(with_value(file, name, from, to));
        let messages = decoded.messages(code);
        let [message] = messages.as_slice() else {
            panic!("{file}: {messages:?}")
        };
        assert!(
            message.contains("its stored shape does not agree with its properties"),
            "{message}"
        );
        assert!(
            decoded
                .ir
                .design
                .containers
                .iter()
                .all(|container| !matches!(
                    container,
                    Container::Ordered {
                        kind: OrderedKind::Timeline,
                        ..
                    }
                )),
            "{file}: a refused flat pattern has no timeline"
        );
    }
}

#[test]
fn a_flat_pattern_is_a_result_beside_its_body() {
    for file in ["1.1.4-S05a", "1.1.4-S13d"] {
        let decoded = decode(file);
        assert!(decoded.messages(NATIVE_FLAT).is_empty(), "{file}");
        let (flat, fixed) = decoded.flat_pattern();
        assert!(is_one_resolved(fixed), "{file}");

        let design = &decoded.ir.design;
        let mut body = None;
        let mut own = None;
        for container in &design.containers {
            let Container::Ordered {
                kind,
                members,
                rollback,
                ..
            } = container
            else {
                continue;
            };
            assert_eq!(rollback, &Some(Rollback::End), "{file}");
            match kind {
                OrderedKind::Body => body = members.last().cloned(),
                _ => own = Some(members.clone()),
            }
        }
        assert_eq!(own, Some(vec![Member::Feature(flat.clone())]), "{file}");
        let tip = Position::After(body.expect("Body"));
        assert_eq!(fixed.at, Anchor::Pinned(tip.clone()), "{file}");

        let [scope] = design.scopes.as_slice() else {
            panic!("{file}: one scope")
        };
        assert!(
            scope.current.iter().any(|state| state.at == tip),
            "{file}: the folded part is the current model"
        );
        let after = Position::After(Member::Feature(flat.clone()));
        assert!(
            scope.current.iter().all(|state| state.at != after),
            "{file}"
        );
        let evaluation = design
            .evaluations
            .iter()
            .find(|evaluation| evaluation.of == Evaluated::State(after.clone()))
            .unwrap_or_else(|| panic!("{file}: the state of the flat pattern"));
        let content = evaluation.content.as_ref().expect("stored flat pattern");
        assert_eq!(content.base, StateBase::Empty, "{file}");
    }
}

#[test]
fn the_sketch_of_a_hole_is_before_the_hole() {
    let decoded = decode("1.1.4-S13d");
    let members = decoded
        .ir
        .design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered {
                kind: OrderedKind::Body,
                members,
                ..
            } => Some(members),
            _ => None,
        })
        .expect("Body");
    let position = |object: &str| {
        members
            .iter()
            .position(|member| {
                matches!(member, Member::Feature(id) if id.as_str().ends_with(&format!("#{object}")))
            })
            .unwrap_or_else(|| panic!("{object}: {members:?}"))
    };
    assert!(position("Sketch001") < position("Hole"));
}
