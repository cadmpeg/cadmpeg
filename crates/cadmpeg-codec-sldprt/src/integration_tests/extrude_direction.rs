// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation as DesignOperation;
use cadmpeg_ir::design::ops::swept::ExtrudeDirection as DesignDirection;
use cadmpeg_ir::math::Vector3;

use crate::loss::SldprtLossCode;
use crate::test_support::container::{
    add_solidworks_version, make_block, native_envelope_fixture, sldprt_with_body,
};
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::parasolid::{owned_triangle, triangle_sheet};
use crate::SldprtCodec;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

fn extrusion(native: bool, direction: Option<&str>) -> Vec<u8> {
    let direction = direction
        .map(|value| format!(" Direction=\"{value}\""))
        .unwrap_or_default();
    let keywords = format!(
        "<Keywords><Extrusion Name=\"Extrude\" Type=\"BossExtrude\" id=\"31\" EndCondition=\"Blind\"{direction}><Dimension Name=\"Depth\">10mm</Dimension></Extrusion></Keywords>"
    );
    let mut source =
        sldprt_with_body(&triangle_sheet(&[owned_triangle(0, 700, 0.0)]).stream_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        keywords.as_bytes(),
    ));
    add_solidworks_version(&mut source, 18000);
    if native {
        source.extend(make_block(
            0x43,
            "Contents/Config-0-ResolvedFeatures",
            &resolved_feature_classes_with_ids(&[("moExtrusion_c", "Extrude", 31)]),
        ));
    }
    native_envelope_fixture(&source)
}

#[test]
fn uncontradicted_travel_preserves_native_and_mirrored_controls() {
    for (native, vector) in [
        (false, None),
        (true, None),
        (true, Some(("0,0,1", 1.0))),
        (true, Some(("0,0,-1", -1.0))),
    ] {
        let decoded = SldprtCodec
            .decode(
                &mut Cursor::new(extrusion(native, vector.map(|(literal, _)| literal))),
                &DecodeOptions::default(),
            )
            .expect("synthetic extrusion decodes");
        let native = crate::test_support::native::sldprt_native(decoded.ir());
        let record = native.feature_histories[0]
            .features
            .iter()
            .find(|record| record.name == "Extrude")
            .expect("extrusion record");
        assert_eq!(
            record.properties.get("Direction").map(String::as_str),
            vector.map(|(literal, _)| literal)
        );
        let feature = design_feature(decoded.ir(), "Extrude");
        let DesignOperation::Extrude(extrude) = &feature.definition.operation else {
            panic!("extrusion definition");
        };
        match vector {
            Some((_, z)) => {
                let Some(DesignDirection::Along { direction, .. }) = &extrude.direction else {
                    panic!("explicit extrusion direction");
                };
                assert_eq!(
                    direction.resolved.map(Vector3::from),
                    Some(Vector3::new(0.0, 0.0, z))
                );
            }
            None => assert_eq!(extrude.direction, Some(normal(false))),
        }
    }
}

/// An extrusion of `operation` and `attributes` over a start cap at `z = 0`
/// facing `-z` and an end cap at `z = side` facing `side`.
fn cap_part(side: f64, operation: &str, attributes: &str) -> Vec<u8> {
    use crate::test_support::history::sldprt_with_nested_sketch_profile;
    let mut nodes = XtNodes::new();
    cap(&mut nodes, 0, 0.0, 1.0);
    cap(&mut nodes, 200, side, side);
    let mut source = sldprt_with_nested_sketch_profile(&nodes.stream_body());
    let keywords = format!(
        r#"<Keywords><Sketch Name="Sketch1" Type="Sketch" id="1"/><Extrusion Name="Extrude" Type="BossExtrude" id="31" Profile="1" Operation="{operation}" EndCondition="Blind"{attributes}><Dimension Name="Depth">1m</Dimension></Extrusion></Keywords>"#
    );
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        keywords.as_bytes(),
    ));
    add_solidworks_version(&mut source, 18000);
    native_envelope_fixture(&source)
}

/// The decoded design direction and loss codes and messages of the [`cap_part`].
fn cap_pair(
    side: f64,
    operation: &str,
    attributes: &str,
) -> (
    Option<DesignDirection>,
    Vec<(cadmpeg_ir::report::loss::LossKind, String)>,
) {
    let decoded = decode(cap_part(side, operation, attributes));
    let feature = design_feature(decoded.ir(), "Extrude");
    let DesignOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("extrusion");
    };
    (extrude.direction.clone(), losses(&decoded))
}

fn normal(reversed: bool) -> DesignDirection {
    DesignDirection::ProfileNormal {
        reversed: reversed.then_some(cadmpeg_ir::design::dimension::Dimension::Literal(true)),
    }
}

fn design_feature<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::feature::Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .expect("the design feature")
}

fn has(losses: &[(cadmpeg_ir::report::loss::LossKind, String)], code: SldprtLossCode) -> bool {
    losses.iter().any(|(kind, _)| *kind == code.kind())
}

/// Whether an `export:evaluation.stale` loss names `feature`: the writer
/// writes its edit and regenerates no state (§3.4, States).
fn stale_evaluation(
    losses: &[(cadmpeg_ir::report::loss::LossKind, String)],
    feature: &cadmpeg_ir::design::ids::FeatureId,
) -> bool {
    losses.iter().any(|(kind, message)| {
        kind.local_code() == "evaluation.stale" && message.contains(feature.as_str())
    })
}

#[test]
fn decoded_opposite_cap_retains_travel_with_a_mirrored_cap_control() {
    for side in [-1.0, 1.0] {
        let (direction, _) = cap_pair(side, "Join", "");
        assert_eq!(direction.is_none(), side < 0.0, "side={side}");
    }
}

/// A reversal whose caps run along the profile normal travels along it and
/// charges `feature.extrude-reversal-contradicted`, which names the
/// extrusion; caps against the normal keep the reversal.
#[test]
fn caps_along_the_normal_override_a_decoded_reversal() {
    for side in [-1.0, 1.0] {
        let (bytes, anchor) = lane_flagged(Some(side), None);
        let decoded = decode(bytes);
        let (feature, direction, _) = extrusion_state(decoded.ir(), anchor);
        let expected = if side > 0.0 {
            Some(normal(false))
        } else {
            Some(normal(true))
        };
        assert_eq!(direction, expected, "side={side}");
        assert_eq!(feature.name.as_deref(), Some("Extrude"));
        let losses = losses(&decoded);
        let contradicted = messages(&losses, SldprtLossCode::FeatureExtrudeReversalContradicted);
        assert_eq!(contradicted.len(), usize::from(side > 0.0), "{losses:?}");
        assert!(
            contradicted
                .iter()
                .all(|message| message.contains("\"Extrude\" (")),
            "{contradicted:?}"
        );
    }
}

/// A cut whose record states its reversal only by a `Reverse` attribute has
/// no end-spec flag: it travels along the normal, and a stored solid that
/// contradicts that leaves the direction unread, without a reversal loss.
#[test]
fn a_cut_keeps_the_normal_under_the_reversal_flag() {
    for side in [-1.0, 1.0] {
        let (direction, losses) = cap_pair(side, "Cut", r#" Reverse="true""#);
        assert_eq!(
            direction,
            if side < 0.0 {
                None
            } else {
                Some(normal(false))
            },
            "side={side}"
        );
        assert!(!has(
            &losses,
            SldprtLossCode::FeatureExtrudeReversalContradicted
        ));
    }
}

/// The committed cuts on the front plane travel as their flag states: the
/// default cut against the profile normal, the flipped cut along it, and the
/// two-direction cut takes its first depth against it. No witness overrules
/// another.
#[test]
fn committed_cuts_travel_by_their_flag() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/sldprt/");
    for (part, reversed) in [
        ("cut_blind_default", true),
        ("cut_blind_flip", false),
        ("cut_two_dir_unequal", true),
    ] {
        let decoded = decode(std::fs::read(format!("{root}{part}.SLDPRT")).unwrap());
        let feature = design_feature(decoded.ir(), "Cut-Extrude1");
        let DesignOperation::Extrude(extrude) = &feature.definition.operation else {
            panic!("extrusion");
        };
        assert_eq!(extrude.direction, Some(normal(reversed)), "{part}");
        assert!(
            !has(
                &losses(&decoded),
                SldprtLossCode::FeatureExtrudeReversalContradicted
            ),
            "{part}"
        );
    }
}

/// An edit that clears the reversal of a cut is dropped: the written part
/// keeps the stored flag, face, and travel, and reads the cut back reversed.
#[test]
fn a_cleared_cut_reversal_is_dropped_and_reads_back_reversed() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/sldprt/");
    let decoded = decode(std::fs::read(format!("{root}cut_blind_default.SLDPRT")).unwrap());
    assert_eq!(cut_direction(decoded.ir()), Some(normal(true)));
    let (bytes, losses) = edit_and_write(decoded, |ir| {
        let feature = ir
            .design
            .features
            .iter_mut()
            .find(|feature| feature.name.as_deref() == Some("Cut-Extrude1"))
            .expect("the cut");
        let DesignOperation::Extrude(extrude) = &mut feature.definition.operation else {
            panic!("a design extrusion");
        };
        extrude.direction = Some(DesignDirection::ProfileNormal { reversed: None });
    })
    .expect("the part writes");
    let dropped: Vec<_> = losses
        .iter()
        .filter(|(kind, _)| crate::test_support::is_edit_dropped(kind))
        .collect();
    assert!(
        dropped
            .iter()
            .any(|(_, message)| message.contains("definition.operation.value.direction")),
        "{losses:?}"
    );
    assert_eq!(cut_direction(decode(bytes).ir()), Some(normal(true)));
}

fn cut_direction(ir: &cadmpeg_ir::CadIr) -> Option<DesignDirection> {
    let DesignOperation::Extrude(extrude) =
        &design_feature(ir, "Cut-Extrude1").definition.operation
    else {
        panic!("extrusion");
    };
    extrude.direction.clone()
}

/// A one-face solid on the plane `base + 100` at `z` with normal `(0, 0,
/// normal)`, by [`owned_triangle_on`] with corners `(0,0,z)`, `(1,0,z)`, and
/// `(0,1,z)`.
///
/// [`owned_triangle_on`]: crate::test_support::parasolid::owned_triangle_on
fn cap(nodes: &mut XtNodes, base: u16, z: f64, normal: f64) {
    crate::test_support::parasolid::owned_triangle_on(
        nodes,
        base,
        [[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z]],
        base + 100,
    );
    nodes.plane(
        base + 100,
        [0.0, 0.0, z],
        [0.0, 0.0, normal],
        [1.0, 0.0, 0.0],
    );
}

/// A part whose join `Extrude` (id 31) states no reversal in Keywords and
/// whose feature-input lane holds its one-direction blind end spec with
/// reversal flag `1`, and the offset of that end spec's anchor in the lane.
/// With `caps`, the body holds a start cap at `z = 0` and an end cap at
/// `z = caps`, and the extrusion's profile is a placed sketch; without, the
/// solid can neither hold nor contradict the travel. With `alternate`, the
/// part has a second, inactive configuration `Alternate` whose own lane
/// states the same end spec, with reversal flag `1` and that end-condition
/// code; the partition of `Default` makes it active. Where the code is not
/// blind (`0`), Keywords state no end condition, so that the lanes decide
/// it.
fn lane_flagged(caps: Option<f64>, alternate: Option<u8>) -> (Vec<u8>, usize) {
    flagged_part(caps, alternate, false)
}

/// The `lane_flagged` part, and with `round` a fillet `Round1` after the
/// extrusion whose radius `D1` each lane states as a scalar: 25 mm in the
/// first lane and 50 mm in the second.
fn flagged_part(caps: Option<f64>, alternate: Option<u8>, round: bool) -> (Vec<u8>, usize) {
    use crate::test_support::history::{
        resolved_features_payload, resolved_features_payload_with_names_relation_and_scalar,
    };
    use crate::test_support::parasolid::{parasolid_with_body, triangle_body};
    let (mut source, mut payload, keywords) = match caps {
        Some(side) => {
            let mut nodes = XtNodes::new();
            cap(&mut nodes, 0, 0.0, 1.0);
            cap(&mut nodes, 200, side, side);
            let body = nodes.stream_body();
            let mut payload = resolved_features_payload(&[0, 1, 1, 1]);
            payload.extend(parasolid_with_body(
                "feature input sketch",
                "SCH_SW_33103_11000",
                &triangle_body(),
            ));
            (
                sldprt_with_body(&body),
                payload,
                r#"<Keywords><Sketch Name="Sketch1" Type="Sketch" id="1"/><Extrusion Name="Extrude" Type="BossExtrude" id="31" Profile="1" Operation="Join" EndCondition="Blind"><Dimension Name="Depth">1m</Dimension></Extrusion></Keywords>"#,
            )
        }
        None => (
            sldprt_with_body(&triangle_sheet(&[owned_triangle(0, 700, 0.0)]).stream_body()),
            Vec::new(),
            r#"<Keywords><Extrusion Name="Extrude" Type="BossExtrude" id="31" Operation="Join" EndCondition="Blind"><Dimension Name="Depth">10mm</Dimension></Extrusion></Keywords>"#,
        ),
    };
    payload.extend(resolved_feature_classes_with_ids(&[(
        "moExtrusion_c",
        "Extrude",
        31,
    )]));
    let anchor = payload.len();
    payload.resize(anchor + 26, 0);
    payload[anchor..anchor + 2].copy_from_slice(&[0x0c, 0x8e]);
    payload[anchor + 4] = 1;
    payload[anchor + 12] = 1;
    payload.extend_from_slice(b"\xff\xff\x01\x00\x16\x00moDisplayDistanceDim_c");
    let block = payload.len();
    payload.resize(block + 16, 0);
    payload[block + 9] = 0x20;
    payload.extend_from_slice(&[0xff, 0xff, 0, 0, 3]);
    payload.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
    payload.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x80, 0xbf]);
    payload.resize(anchor + 200, 0);
    let keywords = match alternate {
        Some(code) => {
            let keywords = keywords.replacen(
                "<Keywords>",
                r#"<Keywords><Configuration Name="Default" SourceIndex="0"/><Configuration Name="Alternate" SourceIndex="1"/>"#,
                1,
            );
            if code == 0 {
                keywords
            } else {
                keywords.replacen(r#" EndCondition="Blind""#, "", 1)
            }
        }
        None => keywords.to_owned(),
    };
    let keywords = if round {
        keywords.replacen(
            "</Keywords>",
            r#"<Fillet Name="Round1" Type="Fillet"><Dimension Name="D1">30mm</Dimension></Fillet></Keywords>"#,
            1,
        )
    } else {
        keywords
    };
    let lane = |radius: f64| {
        let mut lane = payload.clone();
        if round {
            lane.extend(resolved_features_payload_with_names_relation_and_scalar(
                &[],
                &["Round1", "D1"],
                "sgPntPntDist",
                radius,
            ));
        }
        lane
    };
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        keywords.as_bytes(),
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &lane(0.025),
    ));
    if let Some(code) = alternate {
        let mut payload = lane(0.050);
        payload[anchor + 18] = code;
        source.extend(make_block(
            0x45,
            "Contents/Config-1-ResolvedFeatures",
            &payload,
        ));
    }
    add_solidworks_version(&mut source, 18000);
    (native_envelope_fixture(&source), anchor)
}

fn decode(bytes: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the part decodes")
}

/// The extrusion `Extrude` of `ir`, its direction, and the reversal word of
/// its end spec at `anchor` in the first lane.
fn extrusion_state(
    ir: &cadmpeg_ir::CadIr,
    anchor: usize,
) -> (
    &cadmpeg_ir::design::feature::Feature,
    Option<DesignDirection>,
    Vec<u8>,
) {
    let feature = design_feature(ir, "Extrude");
    let DesignOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("Extrude is no extrusion");
    };
    let native = crate::test_support::native::sldprt_native(ir);
    let word = native.feature_input_lanes[0].native_payload[anchor + 12..anchor + 16].to_vec();
    (feature, extrude.direction.clone(), word)
}

fn messages(
    losses: &[(cadmpeg_ir::report::loss::LossKind, String)],
    code: SldprtLossCode,
) -> Vec<&str> {
    losses
        .iter()
        .filter(|(kind, _)| *kind == code.kind())
        .map(|(_, message)| message.as_str())
        .collect()
}

fn losses(
    decoded: &cadmpeg_ir::codec::DecodeResult,
) -> Vec<(cadmpeg_ir::report::loss::LossKind, String)> {
    decoded
        .report()
        .losses
        .iter()
        .map(|loss| (loss.code.clone(), loss.message.clone()))
        .collect()
}

/// Clears the decoded reversal of `Extrude` and writes the part, with the
/// write's losses.
fn clear_and_write(decoded: cadmpeg_ir::codec::DecodeResult) -> Written {
    edit_and_write(decoded, |ir| {
        let feature = ir
            .design
            .features
            .iter_mut()
            .find(|feature| feature.name.as_deref() == Some("Extrude"))
            .expect("the extrusion");
        let DesignOperation::Extrude(extrude) = &mut feature.definition.operation else {
            panic!("a design extrusion");
        };
        extrude.direction = Some(DesignDirection::ProfileNormal { reversed: None });
    })
    .expect("the cleared reversal writes")
}

/// The written bytes and the write's losses.
type Written = (Vec<u8>, Vec<(cadmpeg_ir::report::loss::LossKind, String)>);

/// Applies `edit` to the decoded part and writes it, with the write's
/// losses.
fn edit_and_write(
    decoded: cadmpeg_ir::codec::DecodeResult,
    edit: impl FnOnce(&mut cadmpeg_ir::CadIr),
) -> Result<Written, cadmpeg_ir::codec::write::EncodeError> {
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir = decoded.ir_mut();
        edit(&mut ir);
    }
    write_editable(&decoded)
}

/// Writes `decoded` with a request that names no target, with its sidecar.
fn write_editable(
    decoded: &cadmpeg_test_support::EditableDecodeResult,
) -> Result<Written, cadmpeg_ir::codec::write::EncodeError> {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    let plan = SldprtCodec.plan(EncodeInput::new(
        decoded.ir(),
        Some(decoded.source_fidelity()),
    ))?;
    let losses = plan
        .report()
        .losses
        .iter()
        .map(|loss| (loss.code.clone(), loss.message.clone()))
        .collect();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("the write completes");
    let read = crate::test_support::cadir::round_trip(decoded.ir());
    let mut again = Vec::new();
    SldprtCodec
        .plan(EncodeInput::new(&read, Some(decoded.source_fidelity())))?
        .write_to(&mut again)
        .expect("the write completes");
    assert!(again == bytes, "CADIR makes another part");
    Ok((bytes, losses))
}

/// A reversal read from the end-spec word alone travels against the normal
/// and names its assumption.
#[test]
fn a_reversal_read_from_the_end_spec_word_names_its_assumption() {
    let (bytes, anchor) = lane_flagged(None, None);
    let decoded = decode(bytes);
    let (feature, direction, word) = extrusion_state(decoded.ir(), anchor);
    let _extrude = feature.id.clone();
    assert_eq!(direction, Some(normal(true)));
    assert_eq!(word, [1, 0, 0, 0]);
    let decode_losses = losses(&decoded);
    let assumed = messages(
        &decode_losses,
        SldprtLossCode::FeatureExtrudeReversalAssumed,
    );
    assert_eq!(assumed.len(), 1, "{decode_losses:?}");
    assert!(assumed[0].contains("\"Extrude\" ("), "{assumed:?}");
}

/// An edit that clears a reversal whose stored caps still show it is
/// written, with the `0` word, and the solid is named stale. The written part
/// reads the extrusion back as its stored caps show it.
#[test]
fn a_cleared_reversal_over_its_stored_caps_is_written_and_named() {
    let (bytes, anchor) = lane_flagged(Some(-1.0), None);
    let decoded = decode(bytes);
    let (feature, direction, word) = extrusion_state(decoded.ir(), anchor);
    let extrude = feature.id.clone();
    assert_eq!(direction, Some(normal(true)));
    assert_eq!(word, [1, 0, 0, 0]);
    // The solid holds the reversal, so it rests on more than the flag.
    assert!(!has(
        &losses(&decoded),
        SldprtLossCode::FeatureExtrudeReversalAssumed
    ));

    let (written, write_losses) = clear_and_write(decoded);
    assert!(
        write_losses
            .iter()
            .any(|(code, _)| code.local_code() == "arena.omitted"),
        "{write_losses:?}"
    );
    assert!(
        stale_evaluation(&write_losses, &extrude),
        "{write_losses:?}"
    );

    let (_, _, word) = extrusion_state(decode(written).ir(), anchor);
    assert_eq!(word, [0, 0, 0, 0]);
}

/// The stored caps contradict a travel only at the depth of their distance.
/// An edit of the depth is written, and the part reads back the travel its
/// record states.
#[test]
fn a_depth_edited_off_its_stored_caps_is_written() {
    use cadmpeg_ir::design::edit::Literal;
    use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};

    let travel = |ir: &cadmpeg_ir::CadIr| {
        let mut features = ir.design.features.iter();
        let feature = features.find(|feature| feature.name.as_deref() == Some("Extrude"));
        match &feature.expect("the extrusion").definition.operation {
            DesignOperation::Extrude(extrude) => extrude.direction.clone(),
            other => panic!("{other:?}"),
        }
    };
    let decoded = decode(cap_part(-1.0, "Join", r#" DissectableChildren="1""#));
    assert_eq!(travel(decoded.ir()), None);
    let mut parameters = decoded.ir().design.parameters.iter();
    let depth = parameters.find(|parameter| {
        let name = parameter.name.as_ref();
        name.is_some_and(|name| *name == "Depth")
    });
    let depth = depth.expect("the depth").id.clone();
    let (written, losses) = edit_and_write(decoded, |ir| {
        let value = cadmpeg_ir::scalar::FiniteReal::new(1500.0).expect("a finite depth");
        let unit = Unit(vec![UnitFactor {
            symbol: UnitSymbol::Mm,
            power: std::num::NonZeroI8::new(1).expect("a power"),
        }]);
        ir.edit(&cadmpeg_ir::report::strictness::Strictness::default())
            .expect("the design edits")
            .set_dimension(&depth, Literal::Number { value, unit })
            .expect("the depth is set");
    })
    .expect("the depth writes");
    assert!(
        losses
            .iter()
            .all(|(code, _)| !crate::test_support::is_edit_dropped(code)),
        "{losses:?}"
    );
    assert_eq!(
        travel(decode(written).ir()),
        Some(DesignDirection::ProfileNormal { reversed: None })
    );
}

/// The direction of `Extrude` in the inactive configuration `Alternate`.
fn configured_direction(ir: &cadmpeg_ir::CadIr, name: &str) -> Option<DesignDirection> {
    let feature = design_feature(ir, "Extrude");
    let configuration = ir
        .design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|value| value == name)
        })
        .expect("the configuration");
    let definition = configuration
        .overrides
        .features
        .get(&feature.id)
        .and_then(|state| state.definition.as_ref())
        .unwrap_or(&feature.definition);
    let DesignOperation::Extrude(extrude) = &definition.operation else {
        panic!("Extrude is no extrusion in the configuration");
    };
    extrude.direction.clone()
}

fn alternate_direction(ir: &cadmpeg_ir::CadIr) -> Option<DesignDirection> {
    configured_direction(ir, "Alternate")
}

/// The reversal word of the end spec at `anchor` in each feature-input lane.
fn lane_words(ir: &cadmpeg_ir::CadIr, anchor: usize) -> Vec<Vec<u8>> {
    crate::test_support::native::sldprt_native(ir)
        .feature_input_lanes
        .iter()
        .map(|lane| lane.native_payload[anchor + 12..anchor + 16].to_vec())
        .collect()
}

/// With no solid to test it, the reversal of an inactive configuration rests
/// on the flag of its own lane, and the assumption names the extrusion once.
#[test]
fn a_reversal_without_a_witness_is_named_once_for_its_configurations() {
    let (bytes, anchor) = lane_flagged(None, Some(0));
    let decoded = decode(bytes);
    let (_, direction, _) = extrusion_state(decoded.ir(), anchor);
    assert_eq!(direction, Some(normal(true)));
    assert_eq!(alternate_direction(decoded.ir()), Some(normal(true)));
    let decode_losses = losses(&decoded);
    let assumed = messages(
        &decode_losses,
        SldprtLossCode::FeatureExtrudeReversalAssumed,
    );
    assert_eq!(assumed.len(), 1, "{decode_losses:?}");
    assert!(assumed[0].contains("\"Extrude\" ("), "{assumed:?}");
}

/// The active solid witnesses the inactive state of the same extrusion with
/// the same definition: where it contradicts the reversal, the state falls
/// back with the model's feature, which the contradiction names; where it
/// holds it, the state keeps it unnamed.
#[test]
fn an_inactive_configuration_reversal_follows_the_active_solid() {
    for side in [1.0, -1.0] {
        let (bytes, anchor) = lane_flagged(Some(side), Some(0));
        let decoded = decode(bytes);
        let expected = if side > 0.0 {
            Some(normal(false))
        } else {
            Some(normal(true))
        };
        let (_, direction, _) = extrusion_state(decoded.ir(), anchor);
        assert_eq!(direction, expected, "side={side}");
        assert_eq!(alternate_direction(decoded.ir()), expected, "side={side}");
        let decode_losses = losses(&decoded);
        let contradicted = messages(
            &decode_losses,
            SldprtLossCode::FeatureExtrudeReversalContradicted,
        );
        assert_eq!(
            contradicted.len(),
            usize::from(side > 0.0),
            "{decode_losses:?}"
        );
        assert!(
            !has(
                &decode_losses,
                SldprtLossCode::FeatureExtrudeReversalAssumed
            ),
            "side={side}: {decode_losses:?}"
        );
    }
}

/// The direction of `Extrude` in the active configuration `Default`.
fn default_direction(ir: &cadmpeg_ir::CadIr) -> Option<DesignDirection> {
    configured_direction(ir, "Default")
}

/// Where the lanes state different end conditions under flag `1`, the active
/// solid tests the active configuration's reversal. The design's base and
/// configuration states follow that verdict, and a contradiction is named.
#[test]
fn an_active_configuration_reversal_takes_the_active_solid_verdict() {
    for side in [1.0, -1.0] {
        let (bytes, anchor) = lane_flagged(Some(side), Some(1));
        let decoded = decode(bytes);
        let (_, direction, _) = extrusion_state(decoded.ir(), anchor);
        let expected = if side > 0.0 {
            Some(normal(false))
        } else {
            Some(normal(true))
        };
        assert_eq!(direction, expected, "side={side}");
        assert_eq!(default_direction(decoded.ir()), expected, "side={side}");
        assert_eq!(alternate_direction(decoded.ir()), expected, "side={side}");
        let losses = losses(&decoded);
        let contradicted = messages(&losses, SldprtLossCode::FeatureExtrudeReversalContradicted);
        assert_eq!(contradicted.len(), usize::from(side > 0.0), "{losses:?}");
        assert!(!has(&losses, SldprtLossCode::FeatureExtrudeReversalAssumed));
    }
}

/// With no solid to settle the travel, the design states the travel of the
/// active lane, which the assumption names.
#[test]
fn an_active_configuration_reversal_without_a_witness_is_stated_and_named() {
    let (bytes, _) = lane_flagged(None, Some(1));
    let decoded = decode(bytes);
    let mut features = decoded.ir().design.features.iter();
    let extrude = features.find(|feature| feature.name.as_deref() == Some("Extrude"));
    let DesignOperation::Extrude(extrude) = &extrude.expect("the extrusion").definition.operation
    else {
        panic!("a design extrusion");
    };
    let reversed = Some(cadmpeg_ir::design::dimension::Dimension::Literal(true));
    let direction = Some(DesignDirection::ProfileNormal { reversed });
    assert_eq!(extrude.direction, direction);
    let losses = losses(&decoded);
    assert!(
        has(&losses, SldprtLossCode::FeatureExtrudeReversalAssumed),
        "{losses:?}"
    );
}

/// Clearing the model's reversal clears the flag in every lane. The write
/// names the inactive configuration's lane, whose state still travels
/// against the normal. The solid is named stale.
#[test]
fn a_cleared_reversal_names_the_inactive_configuration_lane_it_clears() {
    let (bytes, anchor) = lane_flagged(Some(-1.0), Some(0));
    let decoded = decode(bytes);
    let extrude = extrusion_state(decoded.ir(), anchor).0.id.clone();
    assert_eq!(
        lane_words(decoded.ir(), anchor),
        [[1, 0, 0, 0], [1, 0, 0, 0]]
    );
    let (written, write_losses) = clear_and_write(decoded);
    let cleared = messages(
        &write_losses,
        SldprtLossCode::WriterExtrudeReversalConfigurationCleared,
    );
    assert_eq!(cleared.len(), 1, "{write_losses:?}");
    assert!(
        cleared[0].contains("Extrusion \"Extrude\" (")
            && cleared[0].contains("configuration \"Alternate\" ("),
        "{cleared:?}"
    );
    assert!(
        stale_evaluation(&write_losses, &extrude),
        "{write_losses:?}"
    );
    assert!(
        write_losses
            .iter()
            .any(|(code, _)| code.local_code() == "arena.omitted"),
        "{write_losses:?}"
    );

    let again = decode(written);
    assert_eq!(lane_words(again.ir(), anchor), [[0, 0, 0, 0], [0, 0, 0, 0]]);
}

/// Clearing a reversal clears it in the definition that a configuration has
/// of the extrusion.
#[test]
fn a_cleared_reversal_is_cleared_in_the_definition_of_a_configuration() {
    let direction = |ir: &cadmpeg_ir::CadIr| {
        let mut overrides = ir
            .design
            .configurations
            .iter()
            .flat_map(|configuration| configuration.overrides.features.values());
        let own = overrides.next().and_then(|own| own.definition.as_ref());
        match own.map(|definition| &definition.operation) {
            Some(DesignOperation::Extrude(extrude)) => extrude.direction.clone(),
            other => panic!("an extrude: {other:?}"),
        }
    };
    let normal = |reversed| Some(DesignDirection::ProfileNormal { reversed });
    // The caps are no depth of the extrusion apart, so they do not settle it.
    let decoded = decode(lane_flagged(Some(-2.0), Some(1)).0);
    let reversed = cadmpeg_ir::design::dimension::Dimension::Literal(true);
    assert_eq!(direction(decoded.ir()), normal(Some(reversed)));
    let (written, _) = clear_and_write(decoded);
    assert_eq!(direction(decode(written).ir()), normal(None));
}

/// The `Depth` parameter of `Extrude` and its value in the configuration
/// `Alternate`.
fn alternate_depth(ir: &cadmpeg_ir::CadIr) -> (cadmpeg_ir::design::ids::ParameterId, f64) {
    let parameter = design_parameter(ir, "Extrude", "Depth");
    (
        parameter.id.clone(),
        alternate_parameter_value(ir, parameter),
    )
}

fn design_parameter<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    feature_name: &str,
    parameter_name: &str,
) -> &'a cadmpeg_ir::design::parameter::DesignParameter {
    use cadmpeg_ir::design::parameter::ParameterOwner;
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(feature_name))
        .expect("the feature");
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name == parameter_name)
                && parameter.owner == Some(ParameterOwner::Feature(feature.id.clone()))
        })
        .expect("the feature parameter")
}

fn alternate_parameter_value(
    ir: &cadmpeg_ir::CadIr,
    parameter: &cadmpeg_ir::design::parameter::DesignParameter,
) -> f64 {
    use cadmpeg_ir::design::parameter::ParameterValue;
    let configuration = ir
        .design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|name| name == "Alternate")
        })
        .expect("the configuration Alternate");
    let value = configuration
        .overrides
        .parameters
        .get(&parameter.id)
        .and_then(|entry| entry.value.as_ref())
        .or(parameter.value.as_ref());
    let Some(ParameterValue::Number(value)) = value else {
        panic!("Alternate states no numeric value for {}", parameter.id);
    };
    value.get()
}

/// States the value `millimetres` of the parameter `name` in the
/// configuration `Alternate`.
fn override_alternate(
    ir: &mut cadmpeg_ir::CadIr,
    name: &cadmpeg_ir::design::ids::ParameterId,
    millimetres: f64,
) {
    use cadmpeg_ir::design::configuration::ParameterOverride;
    use cadmpeg_ir::design::parameter::ParameterValue;
    let value = cadmpeg_ir::scalar::FiniteReal::new(millimetres).expect("a finite length");
    ir.design
        .configurations
        .iter_mut()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|name| *name == "Alternate")
        })
        .expect("the configuration Alternate")
        .overrides
        .parameters
        .insert(
            name.clone(),
            ParameterOverride {
                expression: None,
                value: Some(ParameterValue::Number(value)),
            },
        );
}

/// The four parts of the `lane_flagged` fixture with an inactive
/// configuration `Alternate` and caps: the lanes state the same end
/// condition (`0`) or not (`1`), and the solid holds the reversal (`-1`) or
/// contradicts it (`1`).
const SETTLED_CASES: [(u8, f64); 4] = [(0, 1.0), (0, -1.0), (1, 1.0), (1, -1.0)];

/// The travel of `Extrude` in the model, in `Default` and in `Alternate`.
fn directions(
    ir: &cadmpeg_ir::CadIr,
    anchor: usize,
) -> (
    Option<DesignDirection>,
    Option<DesignDirection>,
    Option<DesignDirection>,
) {
    (
        extrusion_state(ir, anchor).1,
        default_direction(ir),
        alternate_direction(ir),
    )
}

/// The fixture states the depth only as a Keywords dimension, so no lane
/// scalar carries an edit of its value in a configuration: the write names
/// that alike whether the solid holds the reversal or contradicts it.
#[test]
fn a_configuration_edit_that_no_lane_scalar_carries_is_named() {
    for (alternate, side) in SETTLED_CASES {
        let (bytes, _) = lane_flagged(Some(side), Some(alternate));
        let decoded = decode(bytes);
        let (parameter, depth) = alternate_depth(decoded.ir());
        let (_, losses) = edit_and_write(decoded, |ir| {
            override_alternate(ir, &parameter, 2.0 * depth);
        })
        .expect("the write completes");
        assert!(
            losses.iter().any(|(kind, message)| {
                crate::test_support::is_edit_dropped(kind)
                    && message.contains(parameter.as_str())
                    && message.contains("no stored scalar of the configuration")
            }),
            "alternate={alternate} side={side}: {losses:#?}"
        );
    }
}

/// The value of `D1` of `Round1` in the configuration `Alternate`, and the
/// radius of that configuration's state of `Round1`.
fn alternate_round(ir: &cadmpeg_ir::CadIr) -> (f64, f64) {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Round1"))
        .expect("the fillet");
    let parameter = design_parameter(ir, "Round1", "D1");
    let value = alternate_parameter_value(ir, parameter);
    let configuration = ir
        .design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|name| name == "Alternate")
        })
        .expect("the configuration Alternate");
    let definition = configuration
        .overrides
        .features
        .get(&feature.id)
        .and_then(|state| state.definition.as_ref())
        .unwrap_or(&feature.definition);
    let DesignOperation::Fillet(fillet) = &definition.operation else {
        panic!("Round1 is no fillet in Alternate");
    };
    let [FilletSet::Edges { section, .. }] = fillet.sets.as_slice() else {
        panic!("Round1 has no edge set in Alternate");
    };
    let radius = match &section.size {
        Some(FilletSize::Radius(Dimension::Parameter(id))) if id == &parameter.id => value,
        Some(FilletSize::Radius(Dimension::Literal(radius))) => radius.get(),
        other => panic!("Round1 has no constant radius in Alternate: {other:?}"),
    };
    (value, radius)
}

/// Sets the value of `D1` of `Round1` in the configuration `Alternate`.
fn round_alternate(ir: &mut cadmpeg_ir::CadIr, radius: f64) {
    let parameter = design_parameter(ir, "Round1", "D1").id.clone();
    override_alternate(ir, &parameter, radius);
}

/// An edit of a configuration parameter that a lane scalar carries is
/// written over configuration states whose reversal the decoder settled
/// against the active solid. The written part decodes the edited value and
/// the same travel in every configuration.
#[test]
fn a_lane_scalar_configuration_edit_writes_over_settled_reversals() {
    let mut failures = Vec::new();
    for (alternate, side) in SETTLED_CASES {
        let case = format!("alternate={alternate} side={side}");
        let (bytes, anchor) = flagged_part(Some(side), Some(alternate), true);
        let decoded = decode(bytes);
        assert_eq!(alternate_round(decoded.ir()), (50.0, 50.0), "{case}");
        assert_eq!(
            lane_words(decoded.ir(), anchor),
            [[1, 0, 0, 0], [1, 0, 0, 0]],
            "{case}"
        );
        let decoded_directions = directions(decoded.ir(), anchor);
        if side > 0.0 {
            assert_eq!(decoded_directions.1, Some(normal(false)), "{case}");
        }
        match edit_and_write(decoded, |ir| round_alternate(ir, 75.0)) {
            Ok((written, _)) => {
                let again = decode(written);
                assert_eq!(alternate_round(again.ir()), (75.0, 75.0), "{case}");
                assert_eq!(directions(again.ir(), anchor), decoded_directions, "{case}");
            }
            Err(error) => failures.push(format!("{case}: {error}")),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
