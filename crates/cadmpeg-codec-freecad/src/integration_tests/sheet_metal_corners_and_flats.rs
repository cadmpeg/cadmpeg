// SPDX-License-Identifier: Apache-2.0
//! `SheetMetal` corner reliefs and flat patterns of CC0 recipes: a 100 by 60 by
//! 2 mm plate with walls on its edges at x = 100 and y = 60.

use std::io::Cursor;

use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sheet_metal::{
    CornerRelief, CornerReliefCentre, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Picks, SetSelection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::recipe;
use crate::test_support::test_archive::rewrite_entry;
use crate::FcstdCodec;

const EPS: f64 = 1.0e-12;
const NATIVE_RELIEF: &str = "feature.sheet-metal-corner-relief-not-transferred";
const NATIVE_FLAT: &str = "feature.sheet-metal-flat-pattern-not-transferred";

struct Decoded {
    ir: CadIr,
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
        let SheetMetalKind::CornerRelief {
            corners,
            relief,
            centre,
        } = &sheet.kind
        else {
            panic!("{file}")
        };
        assert_eq!(*centre, CornerReliefCentre::BendCentreLines, "{file}");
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

fn with_pocket_on_flat(file: &str, base: &str) -> Vec<u8> {
    rewrite_entry(&recipe(file), "Document.xml", |data| {
        let mut text = std::str::from_utf8(data)
            .expect("Document.xml is UTF-8")
            .to_owned();
        for (from, to) in [
            (
                "    </Objects>",
                "<Object type=\"PartDesign::Pocket\" name=\"Pocket\" id=\"9001\"/></Objects>".to_owned(),
            ),
            (
                "<Objects Count=\"15\"",
                "<Objects Count=\"16\"".to_owned(),
            ),
            (
                "<ObjectData Count=\"15\"",
                "<ObjectData Count=\"16\"".to_owned(),
            ),
            ("<LinkList count=\"5\">", "<LinkList count=\"6\">".to_owned()),
            (
                "<Link value=\"FlatPattern\"/>",
                "<Link value=\"FlatPattern\"/><Link value=\"Pocket\"/>".to_owned(),
            ),
            (
                "    </ObjectData>",
                format!(
                    "<Object name=\"Pocket\"><Properties Count=\"1\">{base}</Properties></Object></ObjectData>"
                ),
            ),
        ] {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text = text.replace(from, &to);
        }
        let first = text.find("<Object type=").expect("Object");
        text.insert_str(
            first,
            "<ObjectDeps Name=\"Pocket\" Count=\"1\"><Dep Name=\"FlatPattern\"/></ObjectDeps>",
        );
        let (start, rest) = text.split_once("<Property name=\"Tip\"").expect("Tip");
        let rest = rest.replacen("value=\"CornerRelief\"", "value=\"Pocket\"", 1);
        format!("{start}<Property name=\"Tip\"{rest}").into_bytes()
    })
}

#[test]
fn a_flat_pattern_that_a_later_feature_builds_on_stays_in_its_body() {
    for base in [
        "<Property name=\"BaseFeature\" type=\"App::PropertyLink\"><Link value=\"FlatPattern\"/></Property>",
        "<Property name=\"baseObject\" type=\"App::PropertyLinkSub\"><LinkSub value=\"FlatPattern\" count=\"0\"></LinkSub></Property>",
    ] {
        let decoded = decode_bytes(with_pocket_on_flat("1.1.4-S05a", base));
        let messages = decoded.messages(NATIVE_FLAT);
        let [message] = messages.as_slice() else {
            panic!("{base}: {messages:?}")
        };
        assert!(
            message.contains("another feature of its Body builds on it"),
            "{message}"
        );
        let mut body = None;
        for container in &decoded.ir.design.containers {
            if let Container::Ordered { kind, members, .. } = container {
                assert_eq!(*kind, OrderedKind::Body, "{base}");
                body = Some(members);
            }
        }
        let body = body.expect("Body");
        let position = |object: &str| {
            body.iter()
                .position(|member| {
                    matches!(member, Member::Feature(id) if id.as_str().ends_with(&format!("#{object}")))
                })
                .unwrap_or_else(|| panic!("{base}: {object}: {body:?}"))
        };
        assert!(position("CornerRelief") < position("FlatPattern"), "{base}");
        assert!(position("FlatPattern") < position("Pocket"), "{base}");
    }
}

#[test]
fn driven_zero_corner_relief_offset_reports_operand_not_transferred() {
    for offset in ["XOffset", "YOffset"] {
        let bytes = rewrite_entry(&recipe("1.1.4-S05a"), "Document.xml", |data| {
            let text = std::str::from_utf8(data).expect("UTF-8");
            let marker = r#"<Object name="CornerRelief""#;
            let (before, rest) = text.split_once(marker).expect("CornerRelief object");
            let (body, after) = rest.split_once("</Object>").expect("end CornerRelief");
            let empty = r#"<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="0"></ExpressionEngine></Property>"#;
            let driven = format!(
                r#"<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="{offset}" expression="0mm"/></ExpressionEngine></Property>"#
            );
            let body = if body.contains(empty) {
                body.replacen(empty, &driven, 1)
            } else {
                body.replacen("</Properties>", &format!("{driven}</Properties>"), 1)
            };
            format!("{before}{marker}{body}</Object>{after}").into_bytes()
        });
        let decoded = decode_bytes(bytes);
        let messages = decoded.messages("feature.operand-not-transferred");
        assert!(
            messages
                .iter()
                .any(|message| message.contains("expression of the relief offset")),
            "driven zero {offset} must report expression of the relief offset; messages={messages:?}"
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

const CHAINS: &[u8] =
    include_bytes!("../../../../corpus/freecad_fcstd/fixtures/sheet-chains.FCStd");

fn flat_patterns(decoded: &Decoded) -> Vec<&str> {
    let mut names = decoded
        .ir
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                &feature.definition.operation,
                FeatureOperation::SheetMetal(sheet)
                    if matches!(sheet.kind, SheetMetalKind::FlatPattern { fixed: Some(_) })
            )
        })
        .filter_map(|feature| feature.id.as_str().rsplit('#').next())
        .collect::<Vec<_>>();
    names.sort_unstable();
    names
}

#[test]
fn a_strip_with_two_bends_in_a_row_states_its_flat_pattern() {
    let decoded = decode_bytes(CHAINS.to_vec());
    assert_eq!(decoded.messages(NATIVE_FLAT), Vec::<&str>::new());
    assert_eq!(flat_patterns(&decoded), ["BackFlat", "OnFlat"]);
}

#[test]
fn a_flat_pattern_that_is_wrong_beyond_the_second_bend_stays_native() {
    let bytes = rewrite_entry(CHAINS, "BackFlat.Shape.brp", |data| {
        let text = std::str::from_utf8(data).expect("shape text");
        assert_eq!(text.matches("85.906194188").count(), 10);
        text.replace("85.906194188", "84.906194188").into_bytes()
    });
    let decoded = decode_bytes(bytes);
    let messages = decoded.messages(NATIVE_FLAT);
    let [message] = messages.as_slice() else {
        panic!("{messages:?}")
    };
    assert!(
        message.contains("BackFlat")
            && message.contains("its stored shape does not agree with its properties"),
        "{message}"
    );
    assert_eq!(flat_patterns(&decoded), ["OnFlat"]);
}
