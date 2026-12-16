// SPDX-License-Identifier: Apache-2.0
//! Extrusion projection and adjacent-profile binding decode tests.

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::EditableDecodeResult;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::add_solidworks_version;
use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

fn extrude<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::ops::swept::Extrude {
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap();
    let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
        &feature.definition.operation
    else {
        panic!("{name}: extrude")
    };
    extrude
}

fn assert_profile_feature(ir: &cadmpeg_ir::CadIr, consumer: &str, producer: &str) {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picks};
    use cadmpeg_ir::design::{container::Container, refs::Member};
    let producer_index = ir
        .design
        .features
        .iter()
        .position(|f| f.name.as_deref() == Some(producer))
        .unwrap();
    let consumer_index = ir
        .design
        .features
        .iter()
        .position(|f| f.name.as_deref() == Some(consumer))
        .unwrap();
    let producer_id = &ir.design.features[producer_index].id;
    let Picks::Named(picks) = &extrude(ir, consumer).profile.picks else {
        panic!("{consumer}: profile")
    };
    assert!(
        matches!(picks.as_slice(), [pick] if match &pick.target {
            PickTarget::Native { within: Some(NativeOwner::Feature(id)) } => id == producer_id,
            PickTarget::Sketch(id) => matches!(&ir.design.features[producer_index].definition.operation, FeatureOperation::Sketch(sketch) if sketch == id),
            _ => false,
        }),
        "profile: {picks:?}"
    );
    let producer = Member::Feature(producer_id.clone());
    let consumer = Member::Feature(ir.design.features[consumer_index].id.clone());
    assert!(ir.design.containers.iter().any(|container| match container {
        Container::Ordered { members, .. } => matches!((members.iter().position(|m| m == &producer), members.iter().position(|m| m == &consumer)), (Some(a), Some(b)) if a < b),
        _ => false,
    }));
}

fn end_depth(ir: &cadmpeg_ir::CadIr, name: &str) -> f64 {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        ops::shared::{Limit, Span},
        parameter::ParameterValue,
    };
    let Some(Span::Between { end, .. }) = &extrude(ir, name).span else {
        panic!("{name}: span")
    };
    let Limit::Amount(depth) = &**end else {
        panic!("{name}: depth")
    };
    match depth {
        Dimension::Literal(value) => value.get(),
        Dimension::Parameter(id) | Dimension::Negated(id) => {
            let parameter = ir
                .design
                .parameters
                .iter()
                .find(|parameter| &parameter.id == id)
                .unwrap();
            let Some(ParameterValue::Number(value)) = parameter.value else {
                panic!("{name}: parameter value")
            };
            if matches!(depth, Dimension::Negated(_)) {
                -value.get()
            } else {
                value.get()
            }
        }
    }
}

#[test]
fn decode_projects_cut_extrude_with_canonical_length() {
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Cut" Type="CutExtrude" id="9"><Dimension Name="Depth">0.5in</Dimension></Extrusion></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();

    assert_eq!(end_depth(decoded.ir(), "Cut"), 12.7);
    assert!(matches!(
        &extrude(decoded.ir(), "Cut").output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            ..
        })
    ));
}

#[test]
fn decode_projects_compact_extrusion_with_unresolved_extent() {
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::selection::Picks;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Compact" Type="Extrusion" id="9"/></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let compact = extrude(decoded.ir(), "Compact");
    assert!(matches!(compact.profile.picks, Picks::Unread));
    assert!(
        matches!(&compact.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Unread))
    );
    assert_eq!(compact.output.boolean, None);

    decoded
        .ir_mut()
        .design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Compact"))
        .unwrap()
        .name = Some("Renamed compact extrusion".into());
    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let compact = extrude(regenerated.ir(), "Renamed compact extrusion");
    assert!(matches!(compact.profile.picks, Picks::Unread));
    assert!(
        matches!(&compact.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Unread))
    );
}

#[test]
fn decode_does_not_globalize_configuration_local_extrusion_termination() {
    use crate::resolved_features::terminations::Termination;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};

    fn compact_extrusion_payload(through_all: bool) -> Vec<u8> {
        let mut payload = resolved_feature_classes_with_ids(&[("moExtrusion_c", "Boss", 9)]);
        let offset = payload.len();
        payload.resize(offset + 104, 0);
        if through_all {
            payload[offset..offset + 2].copy_from_slice(&[0x0c, 0x8e]);
            payload[offset + 4] = 1;
            payload[offset + 18] = 1;
            payload[offset + 30..offset + 34].copy_from_slice(&[1, 0, 0, 1]);
            payload[offset + 92] = 1;
        }
        payload
    }

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default"/><Configuration Name="Blind"/><Extrusion Name="Boss" Type="Extrusion" id="9"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &compact_extrusion_payload(true),
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-1-ResolvedFeatures",
        &compact_extrusion_payload(false),
    ));

    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    let ir = decoded.ir();
    assert!(ir.design.configurations.is_empty());
    assert!(
        matches!(&extrude(ir, "Boss").span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Unread))
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap();
    let native = crate::test_support::native::sldprt_native(ir);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (slot, through_all) in [("0", true), ("1", false)] {
        let lane = native
            .feature_input_lanes
            .iter()
            .find(|lane| lane.configuration.as_deref() == Some(slot))
            .unwrap();
        let ends = crate::resolved_features::terminations::extrusion_end_specs(
            &ctx,
            &native.feature_histories,
            std::slice::from_ref(lane),
            &crate::resolved_features::extrusion_start::WalkedStartTags::default(),
        )
        .unwrap();
        let end = ends
            .get(
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    .unwrap(),
            )
            .and_then(|spec| spec.termination.as_ref());
        assert_eq!(matches!(end, Some(Termination::ThroughAll)), through_all);
    }
}

#[test]
fn decode_binds_adjacent_profile_feature_to_extrusion() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Sketch Name="Profile" Type="Sketch" id="8"/>
            <Extrusion Name="Boss" Type="Extrusion" id="9"/>
            <Sketch Name="Following" Type="Sketch" id="10"/>
        </Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moProfileFeature_c", "Profile", 8),
            ("moExtrusion_c", "Boss", 9),
            ("moProfileFeature_c", "Following", 10),
        ]),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_profile_feature(decoded.ir(), "Boss", "Profile");
}

#[test]
fn decode_does_not_globalize_configuration_local_adjacent_profile() {
    use cadmpeg_ir::design::selection::Picks;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default"/><Configuration Name="Alternate"/><Sketch Name="Profile A" Type="Sketch" id="7"/><Sketch Name="Profile B" Type="Sketch" id="8"/><Extrusion Name="Boss" Type="Extrusion" id="9"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moProfileFeature_c", "Profile A", 7),
            ("moExtrusion_c", "Boss", 9),
        ]),
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-1-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moProfileFeature_c", "Profile B", 8),
            ("moExtrusion_c", "Boss", 9),
        ]),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    assert!(ir.design.configurations.is_empty());
    assert!(matches!(extrude(ir, "Boss").profile.picks, Picks::Unread));
    let native = crate::test_support::native::sldprt_native(ir);
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap();
    for (slot, name) in [("0", "Profile A"), ("1", "Profile B")] {
        let lane = native
            .feature_input_lanes
            .iter()
            .find(|lane| lane.configuration.as_deref() == Some(slot))
            .unwrap();
        let parents = crate::resolved_features::component_paths::adjacent_extrusion_profiles(
            &native.feature_histories,
            std::slice::from_ref(lane),
        );
        let expected = native.feature_histories[0]
            .features
            .iter()
            .find(|record| record.name == name)
            .unwrap();
        assert_eq!(
            parents
                .get(
                    feature
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str)
                        .unwrap()
                )
                .copied(),
            Some(expected.id.as_str())
        );
    }
}

#[test]
fn configuration_local_extrusion_profiles_remain_distinct() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default" SourceIndex="0"/><Configuration Name="Alternate" SourceIndex="1"/><Sketch Name="Profile A" Type="Sketch" id="7"/><Sketch Name="Profile B" Type="Sketch" id="8"/><Extrusion Name="Boss" Type="Extrusion" id="9"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moProfileFeature_c", "Profile A", 7),
            ("moExtrusion_c", "Boss", 9),
        ]),
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-1-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moProfileFeature_c", "Profile B", 8),
            ("moExtrusion_c", "Boss", 9),
        ]),
    ));

    for (active, active_profile, other, alternate_profile) in [
        ("Default", "Profile A", "Alternate", "Profile B"),
        ("Alternate", "Profile B", "Default", "Profile A"),
    ] {
        use cadmpeg_ir::design::{
            feature::FeatureOperation,
            selection::{NativeOwner, PickTarget, Picks},
        };
        let mut configured_source = source.clone();
        configured_source.extend(make_block(
            0x43,
            "Contents/SolidWorks",
            format!(r#"<swSolidWorks><swModel swConfigurationName="{active}"/></swSolidWorks>"#)
                .as_bytes(),
        ));
        let decoded = SldprtCodec
            .decode(
                &mut Cursor::new(configured_source),
                &DecodeOptions::default(),
            )
            .unwrap();
        let ir = decoded.ir();
        assert_profile_feature(ir, "Boss", active_profile);
        let boss = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Boss"))
            .unwrap();
        let profile = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(alternate_profile))
            .unwrap();
        let alternate = ir
            .design
            .configurations
            .iter()
            .find(|configuration| {
                configuration
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == other)
            })
            .unwrap();
        let state = alternate
            .overrides
            .features
            .get(&boss.id)
            .expect("alternate profile definition");
        let FeatureOperation::Extrude(extrude) = &state.definition.as_ref().unwrap().operation
        else {
            panic!("extrude")
        };
        let Picks::Named(picks) = &extrude.profile.picks else {
            panic!("alternate profile")
        };
        assert!(matches!(picks.as_slice(), [pick] if match &pick.target {
            PickTarget::Native { within: Some(NativeOwner::Feature(id)) } => id == &profile.id,
            PickTarget::Sketch(id) => matches!(&profile.definition.operation, FeatureOperation::Sketch(sketch) if sketch == id),
            _ => false,
        }));
        let report = cadmpeg_ir::validate_neutral(ir).unwrap();
        assert!(report.findings.is_empty(), "{:?}", report.findings);
        let read: cadmpeg_ir::CadIr = serde_json::from_str(&json::to_string(ir).unwrap()).unwrap();
        assert_eq!(read.design.configurations, ir.design.configurations);
    }
}

#[test]
fn decode_binds_following_profile_marked_as_dissected_child() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Sketch Name="Previous" Type="Sketch" id="7"/>
            <Extrusion Name="Boss" Type="Extrusion" id="9"/>
            <Sketch Name="Profile&lt;3&gt;" Type="Sketch" id="8" Description="Profile&lt;3&gt;"/>
        </Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moProfileFeature_c", "Previous", 7),
            ("moICE_c", "Boss", 9),
            ("moProfileFeature_c", "Profile<3>", 8),
        ]),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_profile_feature(decoded.ir(), "Boss", "Profile<3>");
}

#[test]
fn decode_binds_profile_to_inline_extrusion_with_ambiguous_class_token() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Sketch Name="Profile" Type="Sketch" id="8"/>
            <Extrusion Name="Cut" Type="Localized" id="9"/>
        </Keywords>"#,
    ));
    let mut payload = resolved_feature_classes_with_ids(&[("moProfileFeature_c", "Profile", 8)]);
    payload.extend_from_slice(&0x84c5u16.to_le_bytes());
    payload.extend_from_slice(&[0x04, 0x80, 0xff, 0xfe, 0xff, 3]);
    for unit in "Cut".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(&[0; 4]);
    payload.extend_from_slice(&[0xca, 1, 2, 0x40]);
    payload.extend_from_slice(&9u32.to_le_bytes());
    payload.extend_from_slice(&[0; 4]);
    payload.extend_from_slice(&[0xff, 0xfe, 0xff]);
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_profile_feature(decoded.ir(), "Cut", "Profile");
    assert!(matches!(
        &extrude(decoded.ir(), "Cut").output.boolean,
        Some(cadmpeg_ir::design::options::Boolean::Apply {
            op: cadmpeg_ir::design::options::BooleanOp::Cut,
            ..
        })
    ));
}

#[test]
fn explicit_extrusion_end_conditions_are_stated() {
    use cadmpeg_ir::design::{
        ops::shared::{Limit, Span},
        selection::{PickTarget, Picks},
    };
    for condition in [
        "Blind",
        "Symmetric",
        "TwoSided",
        "ThroughAll",
        "ThroughAllBoth",
        "ThroughNext",
        "ToFace",
        "ToVertex",
        "OffsetFromFace",
        "Unrecognized",
    ] {
        let mut source = sldprt_with_body(&triangle_body());
        source.extend(make_block(0x42, "swXmlContents/KeyWords", format!(
            r#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" EndCondition="{condition}" Face="face:1" Vertex="vertex:2"><Dimension Name="Depth">4mm</Dimension><Dimension Name="Depth2">6mm</Dimension></Extrusion></Keywords>"#
        ).as_bytes()));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        let span = extrude(decoded.ir(), "Boss").span.as_ref().unwrap();
        match (condition, span) {
            (
                "Symmetric",
                Span::Symmetric {
                    amount: Some(_), ..
                },
            ) => {}
            ("TwoSided", Span::Between { start, end })
                if matches!(&**start, Limit::Amount(_)) && matches!(&**end, Limit::Amount(_)) => {}
            ("ThroughAllBoth", Span::Between { start, end })
                if matches!(&**start, Limit::ThroughAll) && matches!(&**end, Limit::ThroughAll) => {
            }
            (_, Span::Between { end, .. }) => match (condition, &**end) {
                ("Blind", Limit::Amount(_))
                | ("ThroughAll", Limit::ThroughAll)
                | ("ThroughNext", Limit::Native(_))
                | ("ToVertex", Limit::ToPoint(_))
                | ("Unrecognized", Limit::Unread) => {}
                ("ToFace" | "OffsetFromFace", Limit::ToGeometry { target, .. }) if matches!(&target.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Native { .. }))) =>
                    {}
                _ => panic!("{condition}: {span:?}"),
            },
            _ => panic!("{condition}: {span:?}"),
        }
    }
}

#[test]
fn explicit_second_extrusion_end_keeps_the_first() {
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    for (attributes, expected_through_all) in [
        ("EndCondition2=\"ThroughAll\"", true),
        ("EndCondition2=\"Blind\"", false),
    ] {
        let mut source = sldprt_with_body(&triangle_body());
        source.extend(make_block(0x42, "swXmlContents/KeyWords", format!(
            r#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" {attributes}><Dimension Name="Depth">4mm</Dimension><Dimension Name="Depth2">6mm</Dimension></Extrusion></Keywords>"#
        ).as_bytes()));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        let Some(Span::Between { start, end }) = &extrude(decoded.ir(), "Boss").span else {
            panic!("span")
        };
        assert!(matches!(&**end, Limit::Amount(_)));
        assert!(if expected_through_all {
            matches!(&**start, Limit::ThroughAll)
        } else {
            matches!(&**start, Limit::Amount(_))
        });
    }
}

#[test]
fn decode_projects_generic_extrusion_with_explicit_operation() {
    use cadmpeg_ir::design::options::Boolean;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Generic" Type="Extrusion" id="10" Operation="NewBody"><Dimension Name="Depth">6mm</Dimension></Extrusion></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_eq!(end_depth(decoded.ir(), "Generic"), 6.0);
    assert_eq!(
        extrude(decoded.ir(), "Generic").output.boolean,
        Some(Boolean::NewBody)
    );
}

#[test]
fn explicit_extrusion_operation_takes_precedence_over_the_type() {
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};
    for (operation, expected) in [("Cut", BooleanOp::Cut), ("Intersect", BooleanOp::Intersect)] {
        let mut source = sldprt_with_body(&triangle_body());
        source.extend(make_block(0x42, "swXmlContents/KeyWords", format!(
            r#"<Keywords><Extrusion Name="Explicit" Type="Boss-Extrude" Operation="{operation}"><Dimension Name="Depth">6mm</Dimension></Extrusion></Keywords>"#
        ).as_bytes()));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        assert!(matches!(&extrude(decoded.ir(), "Explicit").output.boolean,
            Some(Boolean::Apply { op, .. }) if *op == expected));
    }
}

#[test]
fn decode_projects_hyphenated_extrusion_operations() {
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};
    for (kind, expected) in [
        ("Boss-Extrude", None),
        ("Cut-Extrude", Some(BooleanOp::Cut)),
    ] {
        let mut source = sldprt_with_body(&triangle_body());
        source.extend(make_block(
            0x42,
            "swXmlContents/KeyWords",
            format!(
                "<Keywords><Extrusion Name=\"Extrude1\" Type=\"{kind}\"><Dimension Name=\"D1\">25</Dimension></Extrusion></Keywords>"
            )
            .as_bytes(),
        ));

        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        let output = &extrude(decoded.ir(), "Extrude1").output.boolean;
        match expected {
            Some(expected) => {
                assert!(matches!(output, Some(Boolean::Apply { op, .. }) if *op == expected));
            }
            None => assert_eq!(output, &Some(Boolean::NewBody)),
        }
        let native = crate::test_support::native::sldprt_native(decoded.ir());
        let feature = decoded
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Extrude1"))
            .unwrap();
        assert!(native.feature_histories[0]
            .features
            .iter()
            .any(|record| feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(record.id.as_str())
                && record.kind == kind));
    }
}

#[test]
fn decode_binds_generic_extrusion_to_its_dissectable_sketch_child() {
    use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picks};
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Extrude1" Type="Extrusion" id="8" DissectableChildren="3"><Dimension Name="D1">25</Dimension></Extrusion><Sketch Name="Sketch1" Type="Sketch" id="3"/></Keywords>"#,
    ));
    let original = source.clone();

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_profile_feature(decoded.ir(), "Extrude1", "Sketch1");
    assert!(matches!(&extrude(decoded.ir(), "Extrude1").profile.picks,
        Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Native { within: Some(NativeOwner::Feature(_)) }))));
    let report = cadmpeg_ir::validate_neutral(decoded.ir()).unwrap();
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    cadmpeg_test_support::roundtrip::verbatim_replay_holds(
        &SldprtCodec,
        "decode_projects_sketch_feature_dependencies",
        &original,
    );
}

#[test]
fn decode_projects_feature_input_extrusion_operations() {
    fn assert_input_operation(
        ir: &cadmpeg_ir::CadIr,
        expected: Option<cadmpeg_ir::design::options::BooleanOp>,
        case: &str,
    ) {
        use cadmpeg_ir::design::options::{Boolean, BooleanOp};
        let actual = &extrude(ir, "Extrude1").output.boolean;
        let agrees = match (expected, actual) {
            (None, None) | (Some(BooleanOp::Join), Some(Boolean::NewBody)) => true,
            (Some(expected), Some(Boolean::Apply { op, .. })) => expected == *op,
            _ => false,
        };
        assert!(agrees, "{case}: {actual:?}");
    }

    fn operation_payload(
        code: u32,
        object_id: u32,
        name: &str,
        class_name: &str,
        direct_class: bool,
        padding: usize,
    ) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&code.to_le_bytes());
        payload.extend(std::iter::repeat_n(0, padding));
        if direct_class {
            payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
            payload.extend_from_slice(&u16::try_from(class_name.len()).unwrap().to_le_bytes());
            payload.extend_from_slice(class_name.as_bytes());
        } else {
            payload.extend_from_slice(&0x84d8u16.to_le_bytes());
        }
        payload.extend_from_slice(&[0x04, 0x80, 0xff, 0xfe, 0xff]);
        payload.push(u8::try_from(name.encode_utf16().count()).unwrap());
        for unit in name.encode_utf16() {
            payload.extend_from_slice(&unit.to_le_bytes());
        }
        payload.extend_from_slice(&[0; 8]);
        payload.extend_from_slice(&object_id.to_le_bytes());
        payload
    }

    fn inline_operation_payload(family: u8, operation: u8, object_id: u32) -> Vec<u8> {
        let class_name = if family == 0x40 {
            "moExtrusion_c"
        } else {
            "moICE_c"
        };
        let mut payload = operation_payload(14, object_id, "Extrude1", class_name, true, 8);
        payload.truncate(payload.len() - 12);
        payload.extend_from_slice(&[0; 4]);
        payload.extend_from_slice(&[family, 1, operation, 0x40]);
        payload.extend_from_slice(&object_id.to_le_bytes());
        payload.extend_from_slice(&[0; 4]);
        payload.extend_from_slice(&[0xff, 0xfe, 0xff]);
        payload
    }

    for (code, expected, class_name, layouts) in [
        (
            3,
            cadmpeg_ir::design::options::BooleanOp::Join,
            "moICE_c",
            &[(true, 8), (true, 4), (false, 8), (false, 4)][..],
        ),
        (
            1,
            cadmpeg_ir::design::options::BooleanOp::Join,
            "moExtrusion_c",
            &[(true, 8), (true, 4)][..],
        ),
        (
            34,
            cadmpeg_ir::design::options::BooleanOp::Join,
            "moExtrusion_c",
            &[(true, 8), (true, 4)][..],
        ),
        (
            11,
            cadmpeg_ir::design::options::BooleanOp::Cut,
            "moICE_c",
            &[(true, 8), (true, 4)][..],
        ),
        (
            2,
            cadmpeg_ir::design::options::BooleanOp::Cut,
            "moICE_c",
            &[(true, 8), (true, 4)][..],
        ),
        (
            10,
            cadmpeg_ir::design::options::BooleanOp::Cut,
            "moICE_c",
            &[(true, 8), (true, 4)][..],
        ),
        (
            0,
            cadmpeg_ir::design::options::BooleanOp::Cut,
            "moICE_c",
            &[(true, 8), (true, 4)][..],
        ),
        (
            22_993,
            cadmpeg_ir::design::options::BooleanOp::Cut,
            "moICE_c",
            &[(true, 8), (true, 4)][..],
        ),
    ] {
        for &(direct_class, padding) in layouts {
            let mut source = sldprt_with_body(&triangle_body());
            add_solidworks_version(&mut source, if padding == 8 { 17_000 } else { 11_000 });
            source.extend(make_block(
                0x42,
                "swXmlContents/KeyWords",
                br#"<Keywords><Extrusion Name="Extrude1" Type="Extrusion" id="8"><Dimension Name="D1">25</Dimension></Extrusion></Keywords>"#,
            ));
            source.extend(make_block(
                0x45,
                "Contents/Config-0-ResolvedFeatures",
                &operation_payload(code, 8, "Extrude1", class_name, direct_class, padding),
            ));

            let decoded = SldprtCodec
                .decode(&mut Cursor::new(source), &DecodeOptions::default())
                .unwrap();
            assert_input_operation(
                decoded.ir(),
                Some(expected.clone()),
                &format!(
                    "code {code}, class {class_name}, direct {direct_class}, padding {padding}"
                ),
            );
        }
    }

    for code in [1, 6, 21] {
        let expected = (code == 1).then_some(cadmpeg_ir::design::options::BooleanOp::Cut);
        let mut source = sldprt_with_body(&triangle_body());
        add_solidworks_version(&mut source, 17_000);
        source.extend(make_block(
            0x42,
            "swXmlContents/KeyWords",
            br#"<Keywords><Extrusion Name="Extrude1" Type="Extrusion" id="8"><Dimension Name="D1">25</Dimension></Extrusion></Keywords>"#,
        ));
        source.extend(make_block(
            0x45,
            "Contents/Config-0-ResolvedFeatures",
            &operation_payload(code, 8, "Extrude1", "moICE_c", true, 8),
        ));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        assert_input_operation(decoded.ir(), expected.clone(), &format!("code {code}"));
        let charged = if expected.is_some() {
            crate::loss::SldprtLossCode::DesignExtrudeOperationAssumed
        } else {
            crate::loss::SldprtLossCode::DesignOperandUnread
        };
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == charged.kind()),
            "code {code}"
        );
    }

    // The Keywords type token outranks form code 6, which states no
    // operation, and form code 1, whose subtraction is only its likely reading.
    for (code, kind, expected) in [
        (
            6,
            "BossExtrude",
            cadmpeg_ir::design::options::BooleanOp::Join,
        ),
        (6, "CutExtrude", cadmpeg_ir::design::options::BooleanOp::Cut),
        (
            1,
            "BossExtrude",
            cadmpeg_ir::design::options::BooleanOp::Join,
        ),
    ] {
        let mut source = sldprt_with_body(&triangle_body());
        add_solidworks_version(&mut source, 17_000);
        source.extend(make_block(
            0x42,
            "swXmlContents/KeyWords",
            format!(
                "<Keywords><Extrusion Name=\"Extrude1\" Type=\"{kind}\" id=\"8\"><Dimension Name=\"D1\">25</Dimension></Extrusion></Keywords>"
            )
            .as_bytes(),
        ));
        source.extend(make_block(
            0x45,
            "Contents/Config-0-ResolvedFeatures",
            &operation_payload(code, 8, "Extrude1", "moICE_c", true, 8),
        ));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        let case = format!("code {code}, {kind}");
        assert_input_operation(decoded.ir(), Some(expected), &case);
        assert!(
            !decoded.report().losses.iter().any(|loss| loss.code
                == crate::loss::SldprtLossCode::DesignExtrudeOperationAssumed.kind()),
            "{case}"
        );
    }

    for (family, operation, expected) in [
        (0x40, 0, cadmpeg_ir::design::options::BooleanOp::Join),
        (0xca, 2, cadmpeg_ir::design::options::BooleanOp::Cut),
    ] {
        let mut source = sldprt_with_body(&triangle_body());
        source.extend(make_block(
            0x42,
            "swXmlContents/KeyWords",
            br#"<Keywords><Extrusion Name="Extrude1" Type="Extrusion" id="8"><Dimension Name="D1">25</Dimension></Extrusion></Keywords>"#,
        ));
        source.extend(make_block(
            0x45,
            "Contents/Config-0-ResolvedFeatures",
            &inline_operation_payload(family, operation, 8),
        ));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        assert_input_operation(decoded.ir(), Some(expected), "inline");
    }
}
