// SPDX-License-Identifier: Apache-2.0
//! Combine, revolution, sweep, operand, and XML-family projection tests.

use cadmpeg_test_support::EditableDecodeResult;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::add_solidworks_version;
use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::history::resolved_features_payload;
use crate::test_support::history::resolved_features_payload_with_names;
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::owned_triangle;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::triangle_sheet;
use crate::SldprtCodec;

const EPS_REVOLUTION_HALF_TURN: f64 = 1.0e-12;
const EPS_PATTERN_FULL_TURN: f64 = 1.0e-12;

fn assert_sweep_native_section(ir: &cadmpeg_ir::CadIr, name: &str, offset: usize) {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        names::NativeNameValue,
        ops::swept::SweepSection,
        selection::{PickTarget, Picks},
    };
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap();
    let FeatureOperation::Sweep(sweep) = &feature.definition.operation else {
        panic!("sweep")
    };
    let SweepSection::Profile(section) = &sweep.section else {
        panic!("section")
    };
    assert!(
        matches!(&section.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Native { .. }) && matches!(&pick.native.as_ref().unwrap().value, NativeNameValue::Text(value) if value.as_str().ends_with(&format!(":{offset}"))))),
        "section: {section:?}"
    );
    assert!(matches!(sweep.path.picks, Picks::Unread));
}

fn assert_sweep_path(ir: &cadmpeg_ir::CadIr, consumer: &str, producer: &str) -> String {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        ops::swept::SweepSection,
        selection::{NativeOwner, PickTarget, Picks},
    };
    let feature = |name: &str| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    let FeatureOperation::Sweep(sweep) = &feature(consumer).definition.operation else {
        panic!("sweep")
    };
    assert!(
        matches!(&sweep.section, SweepSection::Profile(section) if matches!(section.picks, Picks::Unread))
    );
    let Picks::Named(path) = &sweep.path.picks else {
        panic!("path: {:?}", sweep.path)
    };
    assert!(
        matches!(path.as_slice(), [pick] if matches!(&pick.target, PickTarget::Native { within: Some(NativeOwner::Feature(id)) } if id == &feature(producer).id)),
        "path: {path:?}"
    );
    let [pick] = path.as_slice() else {
        panic!("unexpected branch")
    };
    let Some(cadmpeg_ir::design::names::NativeName {
        value: cadmpeg_ir::design::names::NativeNameValue::Text(name),
        ..
    }) = &pick.native
    else {
        panic!("native path name")
    };
    name.as_str().to_owned()
}

#[test]
fn native_feature_records_keep_topology_selection_names() {
    // Two bodies so the combine has disjoint operands: a body cannot be both
    // the target and the tool of its own boolean.
    let body_bytes_nodes =
        triangle_sheet(&[owned_triangle(0, 700, 0.0), owned_triangle(200, 701, 10.0)]);
    let body_bytes = body_bytes_nodes.stream_body();
    let base = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body_bytes)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(base.ir().geometry.bodies.len(), 2);
    let body = &base.ir().geometry.bodies[0].id.as_str();
    let tool_body = &base.ir().geometry.bodies[1].id.as_str();
    let face = &base.ir().geometry.faces[0].id.as_str();
    let edge = &base.ir().geometry.edges[0].id.as_str();
    let keywords = format!(
        r#"<Keywords>
            <Fillet Name="Round" Type="Fillet" id="1" Edges="{edge}"><Dimension Name="Radius">1mm</Dimension></Fillet>
            <DeleteFace Name="Delete" Type="DeleteFace" id="2" Faces="{face}" Heal="true"/>
            <Combine Name="Union" Type="Combine" id="3" Target="{body}" Tools="{tool_body}" Operation="Join"/>
            <Extrusion Name="UpTo" Type="BossExtrude" id="4" Profile="{face}" EndCondition="ToFace" Face="{face}" Operation="Join"/>
            <Hole Name="Drill" Type="Hole" id="5" Face="{face}" EndCondition="ThroughAll"><Dimension Name="Diameter">2mm</Dimension></Hole>
            <Sweep Name="Rail" Type="Sweep" id="6" Profile="{face}" Path="{edge}" Operation="NewBody"/>
        </Keywords>"#
    );
    let mut source = sldprt_with_body(&body_bytes);
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        keywords.as_bytes(),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    assert!(decoded
        .ir()
        .geometry
        .edges
        .iter()
        .any(|item| item.id.as_str() == *edge));
    assert!(decoded
        .ir()
        .geometry
        .faces
        .iter()
        .any(|item| item.id.as_str() == *face));
    assert!(decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .any(|item| item.id.as_str() == *body));
    assert!(decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .any(|item| item.id.as_str() == *tool_body));
    let native = sldprt_native(decoded.ir());
    for (name, fields) in [
        ("Round", vec![("Edges", *edge)]),
        ("Delete", vec![("Faces", *face)]),
        ("Union", vec![("Target", *body), ("Tools", *tool_body)]),
        ("UpTo", vec![("Profile", *face), ("Face", *face)]),
        ("Drill", vec![("Face", *face)]),
        ("Rail", vec![("Profile", *face), ("Path", *edge)]),
    ] {
        let record = native
            .feature_histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|feature| feature.name == name)
            .expect("native feature");
        let feature = decoded
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .expect("design feature");
        assert_eq!(
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str),
            Some(record.id.as_str())
        );
        for (key, expected) in fields {
            assert_eq!(
                record.properties.get(key).map(String::as_str),
                Some(expected),
                "{name}.{key}"
            );
        }
    }
}

#[test]
fn a_scope_that_names_no_body_has_no_named_body_output() {
    use cadmpeg_ir::design::names::TopoName;
    use cadmpeg_ir::design::refs::EntityRef;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Scoped" Type="Custom" id="1" Scope="MissingBody"/></Keywords>"#,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();

    let ir = decoded.ir();
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Scoped"))
        .unwrap();
    let native = sldprt_native(ir);
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|record| {
            Some(record.id.as_str())
                == feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .unwrap();
    assert_eq!(
        record.properties.get("Scope").map(String::as_str),
        Some("MissingBody")
    );
    assert!(!ir.design.names.entries().iter().any(|(entity, entry)| {
        matches!(entity, EntityRef::Body(_))
            && matches!(&entry.name, Some(TopoName::Generated { feature: producer, .. }) if producer == &feature.id)
    }));
}

#[test]
fn decode_dispatches_typed_features_by_xml_family() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
    use cadmpeg_ir::design::ops::dressup::{ChamferSize, FilletSet, FilletSize, HoleShape};
    use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Sketch Name="Profile" Type="CustomSketch" id="51"/>
            <ReferencePoint Name="Origin" Type="CustomDatum" id="52"/>
            <Fillet Name="Round" Type="CustomFillet" id="53" Dependencies="51,52,51" Algorithm="RollingBall"><Dimension Name="Radius">2mm</Dimension></Fillet>
            <Chamfer Name="Bevel" Type="CustomChamfer" id="54"><Dimension Name="Distance">3mm</Dimension></Chamfer>
            <Hole Name="Drill" Type="CustomHole" id="55"><Dimension Name="Diameter">4mm</Dimension><Dimension Name="Depth">5mm</Dimension></Hole>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    let ir = decoded.ir();
    let feature = |name: &str| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    let parameter = |owner: &str, name: &str, expected: f64| {
        let parameter = ir
            .design
            .parameters
            .iter()
            .find(|parameter| {
                parameter.owner == Some(ParameterOwner::Feature(feature(owner).id.clone()))
                    && parameter
                        .name
                        .as_ref()
                        .is_some_and(|value| value.as_str() == name)
            })
            .unwrap();
        assert!(
            matches!(&parameter.value, Some(ParameterValue::Number(value)) if value.get() == expected)
        );
        parameter.id.clone()
    };
    assert!(matches!(
        &feature("Profile").definition.operation,
        FeatureOperation::Sketch(_)
            | FeatureOperation::Unresolved {
                family: OperationFamily::Sketch,
                ..
            }
    ));
    assert!(matches!(&feature("Origin").definition.operation,
        FeatureOperation::Datum(datum) if matches!(datum.element, cadmpeg_ir::design::ops::datum::DatumElement::Points(_))));
    let radius = parameter("Round", "Radius", 2.0);
    let FeatureOperation::Fillet(fillet) = &feature("Round").definition.operation else {
        panic!("fillet")
    };
    assert!(
        matches!(fillet.sets.as_slice(), [FilletSet::Edges { section, .. }]
        if section.size == Some(FilletSize::Radius(Dimension::Parameter(radius))))
    );
    let distance = parameter("Bevel", "Distance", 3.0);
    let FeatureOperation::Chamfer(chamfer) = &feature("Bevel").definition.operation else {
        panic!("chamfer")
    };
    assert!(
        matches!(chamfer.sets.as_slice(), [set] if set.size == Some(ChamferSize::Distance(Dimension::Parameter(distance))))
    );
    let diameter = parameter("Drill", "Diameter", 4.0);
    let FeatureOperation::Hole(hole) = &feature("Drill").definition.operation else {
        panic!("hole")
    };
    assert!(
        matches!(&hole.shape, HoleShape::Bore(bore) if bore.diameter == Some(Dimension::Parameter(diameter)))
    );
    let native = sldprt_native(ir);
    let round = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|record| record.name == "Round")
        .unwrap();
    assert_eq!(
        feature("Round")
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(round.id.as_str())
    );
    assert_eq!(
        round.properties.get("Algorithm").map(String::as_str),
        Some("RollingBall")
    );
    assert_eq!(
        round.properties.get("Dependencies").map(String::as_str),
        Some("51,52,51")
    );
}

#[test]
fn decode_retains_compact_combine_with_unresolved_semantics_as_native() {
    use cadmpeg_ir::design::{feature::FeatureOperation, selection::Picks};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Compact" Type="Localized" id="119"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moCombineBodies_c", "Compact", 119)]),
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
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Compact"))
        .unwrap();
    assert!(
        matches!(&feature.definition.operation, FeatureOperation::Combine(combine) if matches!(&combine.target, Some(target) if matches!(target.picks, Picks::Unread)) && matches!(combine.tools.picks, Picks::Unread) && combine.op.is_none())
    );
    let native = sldprt_native(decoded.ir());
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(native.feature_histories[0].features[0].id.as_str())
    );
    assert_eq!(
        native.feature_histories[0].features[0]
            .input_class
            .as_deref(),
        Some("moCombineBodies_c")
    );
    decoded
        .ir_mut()
        .design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Compact"))
        .unwrap()
        .name = Some("Renamed compact combine".into());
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
    let feature = regenerated
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Renamed compact combine"))
        .unwrap();
    assert!(
        matches!(&feature.definition.operation, FeatureOperation::Combine(combine) if matches!(&combine.target, Some(target) if matches!(target.picks, Picks::Unread)) && matches!(combine.tools.picks, Picks::Unread) && combine.op.is_none())
    );
}

#[test]
fn decode_does_not_globalize_configuration_local_combine_selection() {
    use cadmpeg_ir::design::{feature::FeatureOperation, selection::Picks};

    fn append_body_path(payload: &mut Vec<u8>, local_id: u32) {
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&[0, 3, 0, 0]);
        payload.extend_from_slice(&[0; 4]);
        payload.extend_from_slice(&[
            0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49,
            0xb2, 0x54,
        ]);
        payload.extend_from_slice(&[0, 0]);
        payload.extend_from_slice(&[0x32, 0x80, 0, 0]);
        payload.extend_from_slice(&[1; 12]);
        payload.extend_from_slice(&local_id.to_le_bytes());
    }

    fn combine_payload(has_selection: bool) -> Vec<u8> {
        let mut payload =
            resolved_feature_classes_with_ids(&[("moCombineBodies_c", "Combine", 119)]);
        if has_selection {
            append_body_path(&mut payload, 6);
            append_body_path(&mut payload, 7);
        }
        payload
    }

    let resolved_selection = combine_payload(true);
    assert_eq!(
        (12..resolved_selection.len())
            .filter(
                |offset| crate::resolved_features::terminations::compact_body_path_at(
                    &resolved_selection,
                    *offset
                )
                .is_some()
            )
            .count(),
        2
    );

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default"/><Configuration Name="Alternate"/><Feature Name="Combine" Type="Localized" id="119" Operation="Join"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_selection,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-1-ResolvedFeatures",
        &combine_payload(false),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Combine"))
        .unwrap();
    let FeatureOperation::Combine(combine) = &feature.definition.operation else {
        panic!("combine")
    };
    assert!(matches!(&combine.target, Some(target) if matches!(target.picks, Picks::Unread)));
    assert!(matches!(combine.tools.picks, Picks::Unread));
    assert!(ir.design.configurations.is_empty());
    let native = sldprt_native(ir);
    let feature_ref = feature
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .unwrap();
    for (slot, selected) in [("0", true), ("1", false)] {
        let lane = native
            .feature_input_lanes
            .iter()
            .find(|lane| lane.configuration.as_deref() == Some(slot))
            .unwrap();
        let (read, _) = crate::resolved_features::terminations::combine_selections(
            &native.feature_histories,
            std::slice::from_ref(lane),
        );
        assert_eq!(read.contains_key(feature_ref), selected);
    }

    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-1-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body()),
    ));
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default"/><Configuration Name="Alternate"/><Feature Name="Combine" Type="Localized" id="119" Operation="Join"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<?xml version="1.0"?><swSolidWorks swVersion="34000"><swModel swName="Part" swConfigurationName="Default"/></swSolidWorks>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &combine_payload(false),
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-1-ResolvedFeatures",
        &resolved_selection,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let scope = &ir.design.scopes[0];
    let active = ir
        .design
        .configurations
        .iter()
        .find(|configuration| Some(&configuration.id) == scope.active_configuration.as_ref())
        .unwrap();
    assert_eq!(active.name.as_ref().unwrap().as_str(), "Default");
    let native = sldprt_native(ir);
    let record = native.feature_histories[0]
        .configurations
        .iter()
        .find(|record| {
            Some(record.id.as_str())
                == active
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .unwrap();
    assert_eq!(record.source_index, Some(1));
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Combine"))
        .unwrap();
    let FeatureOperation::Combine(combine) = &feature.definition.operation else {
        panic!("combine")
    };
    assert!(
        matches!(&combine.target, Some(target) if matches!(target.picks, Picks::Unread)),
        "combine: {combine:?}"
    );
}

#[test]
fn combine_selections_stay_with_their_configuration() {
    use cadmpeg_ir::design::{feature::FeatureOperation, selection::Picks};
    fn append_body_path(payload: &mut Vec<u8>, local_id: u32) {
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&[0, 3, 0, 0]);
        payload.extend_from_slice(&[0; 4]);
        payload.extend_from_slice(&[
            0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49,
            0xb2, 0x54,
        ]);
        payload.extend_from_slice(&[0, 0]);
        payload.extend_from_slice(&[0x32, 0x80, 0, 0]);
        payload.extend_from_slice(&[1; 12]);
        payload.extend_from_slice(&local_id.to_le_bytes());
    }

    fn combine_payload(has_selection: bool) -> Vec<u8> {
        let mut payload =
            resolved_feature_classes_with_ids(&[("moCombineBodies_c", "Combine", 119)]);
        if has_selection {
            append_body_path(&mut payload, 6);
            append_body_path(&mut payload, 7);
        }
        payload
    }

    for (active, active_selected) in [("Default", true), ("Alternate", false)] {
        let mut source = sldprt_with_body(&triangle_body());
        source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Configuration Name="Default" SourceIndex="0"/><Configuration Name="Alternate" SourceIndex="1"/><Feature Name="Combine" Type="Localized" id="119" Operation="Join"/></Keywords>"#));
        source.extend(make_block(
            0x42,
            "Contents/Config-0-ResolvedFeatures",
            &combine_payload(true),
        ));
        source.extend(make_block(
            0x42,
            "Contents/Config-1-ResolvedFeatures",
            &combine_payload(false),
        ));
        source.extend(make_block(
            0x43,
            "Contents/SolidWorks",
            format!(r#"<swSolidWorks><swModel swConfigurationName="{active}"/></swSolidWorks>"#)
                .as_bytes(),
        ));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        let ir = decoded.ir();
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Combine"))
            .unwrap();
        let state = |definition: &cadmpeg_ir::design::feature::FeatureDefinition| {
            let FeatureOperation::Combine(combine) = &definition.operation else {
                panic!("combine")
            };
            (
                combine
                    .target
                    .as_ref()
                    .is_some_and(|target| matches!(target.picks, Picks::Named(_))),
                matches!(combine.tools.picks, Picks::Named(_)),
            )
        };
        assert_eq!(
            state(&feature.definition),
            (active_selected, active_selected),
            "active {active}: {:?}",
            feature.definition
        );
        let other_name = if active_selected {
            "Alternate"
        } else {
            "Default"
        };
        let other = ir
            .design
            .configurations
            .iter()
            .find(|configuration| {
                configuration
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == other_name)
            })
            .unwrap();
        let own = other
            .overrides
            .features
            .get(&feature.id)
            .and_then(|state| state.definition.as_ref())
            .expect("other combine definition");
        assert_eq!(state(own), (!active_selected, !active_selected));
        let report = cadmpeg_ir::validate_neutral(ir).unwrap();
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }
}

#[test]
fn decode_projects_generic_revolution_with_explicit_operation() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        options::{Boolean, BooleanOp},
        parameter::ParameterValue,
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Revolution Name="Generic" Type="GenericRevolution" id="43" Operation="Cut" AxisOrigin="0mm,0mm,0mm" AxisDirection="0,0,1"><Dimension Name="Angle">180deg</Dimension></Revolution></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Generic"))
        .unwrap();
    let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
        panic!("revolve")
    };
    assert!(matches!(
        &revolve.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            ..
        })
    ));
    let angle = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Angle")
        })
        .unwrap();
    assert!(
        matches!(angle.value, Some(ParameterValue::Number(value)) if (value.get() - std::f64::consts::PI).abs() < EPS_REVOLUTION_HALF_TURN)
    );
    let native = sldprt_native(ir);
    let record = &native.feature_histories[0].features[0];
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(record.id.as_str())
    );
    assert_eq!(record.properties["Operation"], "Cut");
    assert_eq!(record.properties["AxisOrigin"], "0mm,0mm,0mm");
    assert_eq!(record.properties["AxisDirection"], "0,0,1");
    assert_eq!(record.parameters["Angle"], "180deg");
}

#[test]
fn explicit_revolution_operation_takes_precedence_over_its_type() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        options::{Boolean, BooleanOp},
    };
    for (source_op, expected) in [
        ("Cut", Some(BooleanOp::Cut)),
        ("Intersect", Some(BooleanOp::Intersect)),
        ("NewBody", None),
    ] {
        let mut source = sldprt_with_body(&triangle_body());
        source.extend(make_block(0x42, "swXmlContents/KeyWords", format!(
            r#"<Keywords><Revolution Name="Explicit" Type="BossRevolve" Operation="{source_op}"><Dimension Name="Angle">360deg</Dimension></Revolution></Keywords>"#
        ).as_bytes()));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        let feature = decoded
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Explicit"))
            .unwrap();
        let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
            panic!("revolve")
        };
        match expected {
            Some(expected) => assert!(
                matches!(&revolve.output.boolean, Some(Boolean::Apply { op, .. }) if *op == expected)
            ),
            None => assert_eq!(revolve.output.boolean, Some(Boolean::NewBody)),
        }
    }
}

#[test]
fn decode_projects_compact_solid_sweep_join_operation() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        options::{BodyForm, Boolean},
    };
    let mut source = sldprt_with_body(&triangle_body());
    add_solidworks_version(&mut source, 17_000);
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default"/><Feature Name="Sweep" Type="Localized" id="137"/></Keywords>"#,
    ));
    let mut resolved = 15u32.to_le_bytes().to_vec();
    resolved.extend_from_slice(&[0; 8]);
    resolved.extend(resolved_feature_classes_with_ids(&[(
        "moSweep_c",
        "Sweep",
        137,
    )]));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sweep"))
        .unwrap();
    let FeatureOperation::Sweep(sweep) = &feature.definition.operation else {
        panic!("sweep")
    };
    assert_eq!(sweep.output.body, Some(BodyForm::Solid));
    assert_eq!(sweep.output.boolean, Some(Boolean::NewBody));
    let native = sldprt_native(decoded.ir());
    let record = &native.feature_histories[0].features[0];
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(record.id.as_str())
    );
    assert_eq!(record.input_class.as_deref(), Some("moSweep_c"));
}

#[test]
fn decode_projects_compact_solid_sweep_general_curve_section() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Sweep" Type="Localized" id="137"/></Keywords>"#,
    ));
    let mut resolved = resolved_feature_classes_with_ids(&[("moSweep_c", "Sweep", 137)]);
    let path_offset = resolved.len();
    resolved.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    let path_class = b"moGeneralCurveRef_w";
    resolved.extend_from_slice(&u16::try_from(path_class.len()).unwrap().to_le_bytes());
    resolved.extend_from_slice(path_class);
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_sweep_native_section(decoded.ir(), "Sweep", path_offset);
}

#[test]
fn decode_does_not_globalize_configuration_local_sweep_section() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation, ops::swept::SweepSection, selection::Picks,
    };

    fn sweep_payload(has_path: bool) -> Vec<u8> {
        let mut payload = resolved_feature_classes_with_ids(&[("moSweep_c", "Sweep", 137)]);
        if has_path {
            payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
            let path_class = b"moGeneralCurveRef_w";
            payload.extend_from_slice(&u16::try_from(path_class.len()).unwrap().to_le_bytes());
            payload.extend_from_slice(path_class);
        }
        payload
    }

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default"/><Configuration Name="Alternate"/><Feature Name="Sweep" Type="Localized" id="137"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &sweep_payload(true),
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-1-ResolvedFeatures",
        &sweep_payload(false),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sweep"))
        .unwrap();
    let FeatureOperation::Sweep(sweep) = &feature.definition.operation else {
        panic!("sweep")
    };
    assert!(
        matches!(&sweep.section, SweepSection::Profile(profile) if matches!(profile.picks, Picks::Unread))
    );
    assert!(ir.design.configurations.is_empty());
    let native = sldprt_native(ir);
    let record = &native.feature_histories[0].features[0];
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(record.id.as_str())
    );
    for (slot, present) in [("0", true), ("1", false)] {
        let lane = native
            .feature_input_lanes
            .iter()
            .find(|lane| lane.configuration.as_deref() == Some(slot))
            .unwrap();
        assert!(lane.names.iter().any(|name| name.value == "Sweep"
            && name.object_id.and_then(crate::records::ObjectId::value) == Some(137)));
        assert_eq!(
            lane.native_payload
                .windows(b"moGeneralCurveRef_w".len())
                .any(|bytes| bytes == b"moGeneralCurveRef_w"),
            present
        );
    }
}

#[test]
fn sweep_sections_stay_with_their_configuration() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation, ops::swept::SweepSection, selection::Picks,
    };
    fn sweep_payload(has_path: bool) -> Vec<u8> {
        let mut payload = resolved_feature_classes_with_ids(&[("moSweep_c", "Sweep", 137)]);
        if has_path {
            payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
            let path_class = b"moGeneralCurveRef_w";
            payload.extend_from_slice(&u16::try_from(path_class.len()).unwrap().to_le_bytes());
            payload.extend_from_slice(path_class);
        }
        payload
    }

    for (active, active_selected) in [("Default", true), ("Alternate", false)] {
        let mut source = sldprt_with_body(&triangle_body());
        source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Configuration Name="Default" SourceIndex="0"/><Configuration Name="Alternate" SourceIndex="1"/><Feature Name="Sweep" Type="Localized" id="137"/></Keywords>"#));
        source.extend(make_block(
            0x42,
            "Contents/Config-0-ResolvedFeatures",
            &sweep_payload(true),
        ));
        source.extend(make_block(
            0x42,
            "Contents/Config-1-ResolvedFeatures",
            &sweep_payload(false),
        ));
        source.extend(make_block(
            0x43,
            "Contents/SolidWorks",
            format!(r#"<swSolidWorks><swModel swConfigurationName="{active}"/></swSolidWorks>"#)
                .as_bytes(),
        ));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        let ir = decoded.ir();
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Sweep"))
            .unwrap();
        let selected = |definition: &cadmpeg_ir::design::feature::FeatureDefinition| {
            let FeatureOperation::Sweep(sweep) = &definition.operation else {
                panic!("sweep")
            };
            matches!(&sweep.section, SweepSection::Profile(profile) if matches!(profile.picks, Picks::Named(_)))
        };
        assert_eq!(
            selected(&feature.definition),
            active_selected,
            "active {active}: {:?}",
            feature.definition
        );
        let other_name = if active_selected {
            "Alternate"
        } else {
            "Default"
        };
        let other = ir
            .design
            .configurations
            .iter()
            .find(|configuration| {
                configuration
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == other_name)
            })
            .unwrap();
        let own = other
            .overrides
            .features
            .get(&feature.id)
            .and_then(|state| state.definition.as_ref())
            .expect("other sweep definition");
        assert_eq!(selected(own), !active_selected);
        let report = cadmpeg_ir::validate_neutral(ir).unwrap();
        assert!(report.findings.is_empty(), "{:?}", report.findings);
    }
}

#[test]
fn decode_projects_native_surface_sweep_class_without_localized_type() {
    use cadmpeg_ir::design::{feature::FeatureOperation, options::BodyForm};
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Operacion1" Type="Personalizado" id="137"/></Keywords>"#,
    ));
    let mut resolved =
        resolved_feature_classes_with_ids(&[("moSweepRefSurface_c", "Operacion1", 137)]);
    let path_offset = resolved.len();
    resolved.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    let path_class = b"moGeneralCurveRef_w";
    resolved.extend_from_slice(&u16::try_from(path_class.len()).unwrap().to_le_bytes());
    resolved.extend_from_slice(path_class);
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_sweep_native_section(decoded.ir(), "Operacion1", path_offset);
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Operacion1"))
        .unwrap();
    assert!(
        matches!(&feature.definition.operation, FeatureOperation::Sweep(sweep) if sweep.output.body == Some(BodyForm::Sheet))
    );
}

#[test]
fn decode_projects_surface_sweep_reference_curve_path() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Feature Name="Helix1" Type="Helix/Spiral" id="119"/>
            <Feature Name="Surface-Sweep1" Type="Surface-Sweep" id="137"/>
        </Keywords>"#,
    ));
    let mut resolved = resolved_feature_classes_with_ids(&[
        ("moHelix_c", "Helix1", 119),
        ("moSweepRefSurface_c", "Surface-Sweep1", 137),
    ]);
    resolved.extend_from_slice(&[0xdd, 0x94, 0xff, 0xff, 1, 0]);
    let class = b"moCompReferenceCurve_c";
    resolved.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
    resolved.extend_from_slice(class);
    let prefix = resolved.len();
    resolved.resize(prefix + 133, 0);
    resolved[prefix..prefix + 10].copy_from_slice(&[0x2b, 0x80, 0x02, 0, 0, 0, 0, 0, 0, 0]);
    resolved[prefix + 45..prefix + 61].fill(0xff);
    let reference = prefix + 81;
    resolved[reference..reference + 4].copy_from_slice(&119u32.to_le_bytes());
    resolved[reference + 4..reference + 8].copy_from_slice(&0x5edf_5674u32.to_le_bytes());
    resolved[reference + 16..reference + 20].copy_from_slice(&0x65u32.to_le_bytes());
    resolved[reference + 24..reference + 28].fill(0xff);
    for offset in [reference + 32, reference + 36, reference + 40] {
        resolved[offset..offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    resolved[reference + 48..reference + 52].copy_from_slice(&[0xf8, 0x2a, 0, 0]);
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(assert_sweep_path(decoded.ir(), "Surface-Sweep1", "Helix1")
        .starts_with("sldprt:feature-input:component-reference-curve:"));
}

#[test]
fn decode_projects_generated_surface_sweep_profile_path() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Feature Name="Surface-Sweep1" Type="Surface-Sweep" id="137"/>
            <Feature Name="Surface-Sweep2" Type="Surface-Sweep" id="211"/>
        </Keywords>"#,
    ));
    let mut resolved =
        resolved_feature_classes_with_ids(&[("moSweepRefSurface_c", "Surface-Sweep1", 137)]);
    resolved.extend_from_slice(&[0xdd, 0x94, 0xff, 0xff, 1, 0]);
    let class = b"moCompReferenceCurve_c";
    resolved.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
    resolved.extend_from_slice(class);
    resolved.extend_from_slice(&[0x2b, 0x80, 0x02, 0, 0, 0, 0, 0, 0, 0]);
    resolved.extend(resolved_feature_classes_with_ids(&[(
        "moSweepRefSurface_c",
        "Surface-Sweep2",
        211,
    )]));
    let wrapper = resolved.len();
    resolved.extend_from_slice(&[0xdd, 0x94, 0xa3, 0x92, 0x2b, 0x80, 0x02, 0, 0, 4, 0, 0]);
    let marker = resolved.len() + 12;
    resolved.resize(marker + 18, 0);
    resolved[marker - 12..marker - 8].copy_from_slice(&2u32.to_le_bytes());
    resolved[marker - 8..marker - 4].copy_from_slice(&[4, 2, 0, 0]);
    resolved[marker..marker + 16].copy_from_slice(&[
        0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2,
        0x54,
    ]);
    let entry = marker + 18;
    resolved.resize(entry + 32, 0);
    resolved[entry..entry + 2].copy_from_slice(&0x8c20u16.to_le_bytes());
    resolved[entry + 4..entry + 8].copy_from_slice(&[0x34, 0x80, 0x37, 0]);
    resolved[entry + 8..entry + 12].copy_from_slice(&137u32.to_le_bytes());
    resolved[entry + 12..entry + 16].copy_from_slice(&0x5edf_56e2u32.to_le_bytes());
    resolved[entry + 16..entry + 20].copy_from_slice(&7u32.to_le_bytes());
    resolved[entry + 28..entry + 32].copy_from_slice(&[0xf8, 0x2a, 0, 0]);
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(
        assert_sweep_path(decoded.ir(), "Surface-Sweep2", "Surface-Sweep1")
            .ends_with(&wrapper.to_string())
    );
}

#[test]
fn an_unresolved_sweep_profile_keeps_its_feature_dependency() {
    use cadmpeg_ir::design::{
        container::Container,
        feature::FeatureOperation,
        ops::swept::SweepSection,
        refs::Member,
        selection::{NativeOwner, PickTarget, Picks},
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Sweep Name="Sweep" Type="Sweep" id="9" Profile="8"/><Sketch Name="Profile" Type="Sketch" id="8"/></Keywords>"#));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let profile = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Profile"))
        .unwrap();
    let sweep = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sweep"))
        .unwrap();
    let FeatureOperation::Sweep(operation) = &sweep.definition.operation else {
        panic!("sweep")
    };
    let SweepSection::Profile(selection) = &operation.section else {
        panic!("profile")
    };
    assert!(
        matches!(&selection.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if match &pick.target {
            PickTarget::Native { within: Some(NativeOwner::Feature(id)) } => id == &profile.id,
            PickTarget::Sketch(id) => matches!(&profile.definition.operation, FeatureOperation::Sketch(sketch) if sketch == id),
            _ => false,
        })),
        "profile: {selection:?}"
    );
    assert!(ir.design.containers.iter().any(|container| match container {
        Container::Ordered { members, .. } => matches!((members.iter().position(|member| member == &Member::Feature(profile.id.clone())), members.iter().position(|member| member == &Member::Feature(sweep.id.clone()))), (Some(a), Some(b)) if a < b),
        _ => false,
    }));
    let report = cadmpeg_ir::validate_neutral(ir).unwrap();
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

#[test]
fn decode_retains_e1_feature_input_operands() {
    let mut payload = resolved_features_payload(&[0, 1, 2]);
    let mut replacements = 0;
    for index in 0..payload.len().saturating_sub(1) {
        if payload[index..index + 2] == [0xd6, 0x80] {
            payload[index] = 0xe1;
            replacements += 1;
        }
    }
    assert_eq!(replacements, 2);
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let native = sldprt_native(decoded.ir());
    let scalar = &native.feature_input_lanes[0].scalars[0];
    assert!(native.feature_input_lanes[0]
        .references
        .iter()
        .all(|reference| reference.kind == crate::records::FeatureInputOperandKind::E1));
    assert!(scalar.entity_indices().is_empty());
    assert_eq!(
        scalar
            .operands
            .iter()
            .map(|operand| (operand.kind, operand.entity_index))
            .collect::<Vec<_>>(),
        [
            (crate::records::FeatureInputOperandKind::E1, 0),
            (crate::records::FeatureInputOperandKind::E1, 2),
        ]
    );
}

#[test]
fn decode_resolves_feature_input_operands_by_compatible_ordinal() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload_with_names(&[0, 0, 2], &["Sketch1", "D1"]),
    ));

    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    let feature_ref = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .and_then(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .expect("native sketch feature");
    let native = sldprt_native(decoded.ir());
    let lane = &native.feature_input_lanes[0];
    let scalar = &lane.scalars[0];
    assert!(lane
        .references
        .iter()
        .all(|reference| reference.feature_ref.as_deref() == Some(feature_ref)));
    assert_eq!(scalar.operands[0].entity_index, 0);
    assert_eq!(
        scalar.operands[0].entity_ref.as_deref(),
        Some(lane.sketch_entities[0].id())
    );
    assert_eq!(scalar.operands[1].entity_index, 2);
    assert_eq!(scalar.operands[1].entity_ref, None);

    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut Vec::new(),
    )
    .unwrap();
}

#[test]
fn decode_projects_unambiguous_resolved_feature_parameter() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::shared::{Limit, Span},
        parameter::{ParameterOwner, ParameterValue},
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload(&[0]),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss-Extrude1"))
        .unwrap();
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner == Some(ParameterOwner::Feature(feature.id.clone()))
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "D1")
        })
        .unwrap();
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("extrude")
    };
    assert!(
        matches!(&extrude.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Amount(Dimension::Parameter(id)) if id == &parameter.id)),
        "span: {:?}; parameter: {parameter:?}",
        extrude.span
    );
    assert!(matches!(parameter.value, Some(ParameterValue::Number(value)) if value.get() == 25.0));
    assert!(parameter
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .is_some_and(|id| id.starts_with("sldprt:feature-input:scalar#")));
    let native = sldprt_native(decoded.ir());
    let scalar = native.feature_input_lanes[0]
        .scalars
        .iter()
        .find(|scalar| {
            Some(scalar.id.as_str())
                == parameter
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .expect("parameter scalar");
    assert_eq!(
        scalar.feature_ref.as_deref(),
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
    );
    assert_eq!(
        native.feature_input_lanes[0].relation_bindings[0].scalar_ref,
        scalar.id
    );
    assert_eq!(
        native.feature_input_lanes[0].relation_bindings[0]
            .feature_ref
            .as_deref(),
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
    );
}

#[test]
fn decode_does_not_project_ambiguous_resolved_feature_parameter() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude"/></Keywords>"#,
    ));
    let mut payload = resolved_features_payload(&[0]);
    payload.extend_from_slice(&[0x04, 0x80, 0xff, 0xfe, 0xff, 2]);
    payload.extend_from_slice(&[b'D', 0, b'1', 0]);
    payload.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00,
        0x00, 0xff, 0xfe, 0xff, 0x00, 0x00, 0x00,
    ]);
    payload.extend_from_slice(&0.050f64.to_le_bytes());
    payload.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00,
    ]);
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(!decoded
        .ir()
        .design
        .parameters
        .iter()
        .any(|parameter| parameter
            .name
            .as_ref()
            .is_some_and(|name| name.as_str() == "D1")));
}

#[test]
fn decode_projects_unambiguous_resolved_sketch_parameter() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        parameter::{ParameterOwner, ParameterValue},
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload_with_names(&[0], &["Sketch1", "D1"]),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .unwrap();
    assert!(matches!(
        &feature.definition.operation,
        FeatureOperation::Sketch(_) | FeatureOperation::Unresolved { .. }
    ));
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner == Some(ParameterOwner::Feature(feature.id.clone()))
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "D1")
        })
        .unwrap();
    assert!(matches!(parameter.value, Some(ParameterValue::Number(value)) if value.get() == 25.0));
    let native = sldprt_native(ir);
    let scalar = native.feature_input_lanes[0]
        .scalars
        .iter()
        .find(|scalar| {
            Some(scalar.id.as_str())
                == parameter
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .unwrap();
    assert_eq!(
        scalar.feature_ref.as_deref(),
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
    );
}

#[test]
fn pattern_seed_sources_keep_order_and_regeneration_dependencies() {
    use cadmpeg_ir::design::{
        container::Container,
        feature::FeatureOperation,
        ops::body::PatternSeeds,
        refs::Member,
        selection::{PickTarget, Picks},
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Feature Name="Pattern" Type="CirPattern" id="3" Seeds="2,1,99"><Dimension Name="D1">3</Dimension><Dimension Name="D3">360deg</Dimension></Feature><Extrusion Name="First" Type="Cut" id="1"/><Extrusion Name="Second" Type="Cut" id="2"/></Keywords>"#));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let feature = |name: &str| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    let pattern = feature("Pattern");
    let FeatureOperation::Pattern(operation) = &pattern.definition.operation else {
        panic!("pattern")
    };
    let PatternSeeds::Features { features, .. } = &operation.seeds else {
        panic!("seeds")
    };
    let Picks::Named(picks) = &features.picks else {
        panic!("seeds: {features:?}")
    };
    assert!(matches!(picks.as_slice(), [first, second, unknown]
        if matches!(&first.target, PickTarget::FeatureResult(id) if id == &feature("Second").id)
        && matches!(&second.target, PickTarget::FeatureResult(id) if id == &feature("First").id)
        && matches!(&unknown.target, PickTarget::Native { within: None })));
    assert!(ir.design.containers.iter().any(|container| match container {
        Container::Ordered { members, .. } => {
            let position = |id: &cadmpeg_ir::design::ids::FeatureId| members.iter().position(|member| matches!(member, Member::Feature(found) if found == id));
            matches!((position(&feature("First").id), position(&feature("Second").id), position(&pattern.id)), (Some(a), Some(b), Some(c)) if a < c && b < c)
        }
        _ => false,
    }));
    let report = cadmpeg_ir::validate_neutral(ir).unwrap();
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

#[test]
fn a_circular_pattern_reads_its_count_and_angle_from_the_dimensions_its_record_names() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        feature::FeatureOperation,
        ops::{
            body::PatternSeeds,
            shared::{PatternLayout, Spacing},
        },
        parameter::ParameterValue,
        selection::{PickTarget, Picks},
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Cut-Extrude2" Type="Cut" id="41"/><Feature Name="CirPattern1" Type="CirPattern" id="86" AxisOrigin="0mm,5mm,0mm" AxisDirection="0,0,1" Seeds="41" CountDimension="D1" AngleDimension="D3"><Dimension Name="D1">6</Dimension><Dimension Name="D3">360deg</Dimension></Feature></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let seed = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Cut-Extrude2"))
        .unwrap();
    let pattern = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("CirPattern1"))
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &pattern.definition.operation else {
        panic!("pattern")
    };
    let PatternSeeds::Features { features, .. } = &pattern.seeds else {
        panic!("seeds")
    };
    assert!(
        matches!(&features.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::FeatureResult(id) if id == &seed.id))),
        "seeds: {features:?}"
    );
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("circular")
    };
    let Spacing::Fit {
        count: Some(Dimension::Parameter(id)),
    } = &layout.angular.spacing
    else {
        panic!("spacing: {:?}", layout.angular.spacing)
    };
    let count = ir
        .design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == id)
        .unwrap();
    assert_eq!(count.name.as_ref().unwrap().as_str(), "D1");
    assert_eq!(count.value, Some(ParameterValue::Integer(6)));
    let angle = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "D3")
        })
        .unwrap();
    assert!(
        matches!(angle.value, Some(ParameterValue::Number(value)) if (value.get() - std::f64::consts::TAU).abs() < EPS_PATTERN_FULL_TURN)
    );
}

#[test]
fn source_operation_settings_are_typed_or_named_as_unread() {
    use cadmpeg_ir::design::{
        feature::FeatureOperation,
        options::{BodyForm, Boolean, BooleanOp},
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords>
        <Extrusion Name="Boss" Type="BossExtrude" id="1" Direction="1,0,0" Operation="NewBody"><Dimension Name="Depth">2mm</Dimension></Extrusion>
        <Revolution Name="Turn" Type="Revolution" id="2"><Dimension Name="Angle">90deg</Dimension><Dimension Name="Angle2">30deg</Dimension></Revolution>
        <Draft Name="Draft" Type="Draft" id="3" Outward="true"><Dimension Name="Angle">5deg</Dimension></Draft>
        <Feature Name="Move" Type="Body-Move/Copy" id="4" Copies="2"/>
        <Feature Name="MoveOnly" Type="Body-Move/Copy" id="8" Copies="0"/>
        <Feature Name="SheetSweep" Type="Surface-Sweep" id="5"/>
        <Feature Name="SheetLoft" Type="Surface-Loft" id="6"/>
        <Rib Name="Rib" Type="Rib" id="7" Operation="Cut"/>
    </Keywords>"#));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moExtrusion_c", "Boss", 1)]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let feature = |name: &str| {
        decoded
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    assert!(matches!(
        &feature("Boss").definition.operation,
        FeatureOperation::Extrude(extrude)
            if matches!(&extrude.direction, Some(cadmpeg_ir::design::ops::swept::ExtrudeDirection::Along { direction, .. })
                if direction.resolved.is_some())
    ));
    assert!(matches!(&feature("Boss").definition.operation,
        FeatureOperation::Extrude(extrude) if matches!(extrude.output.boolean, Some(Boolean::NewBody))));
    assert!(
        matches!(&feature("Turn").definition.operation, FeatureOperation::Revolve(revolve) if revolve.span.is_none())
    );
    assert!(matches!(
        &feature("MoveOnly").definition.operation,
        FeatureOperation::TransformBodies(transform)
            if matches!(transform.mode, Some(cadmpeg_ir::design::ops::body::TransformMode::Move))
    ));
    assert!(matches!(
        &feature("Move").definition.operation,
        FeatureOperation::TransformBodies(transform)
            if matches!(&transform.mode, Some(cadmpeg_ir::design::ops::body::TransformMode::Copy {
                count: Some(cadmpeg_ir::design::dimension::Dimension::Literal(2)),
                divisions: None,
            }))
    ));
    assert!(matches!(
        &feature("Draft").definition.operation,
        FeatureOperation::Draft(draft) if draft.sets[0].angle.is_none()
    ));
    assert!(
        matches!(&feature("SheetSweep").definition.operation, FeatureOperation::Sweep(sweep) if sweep.output.body == Some(BodyForm::Sheet))
    );
    assert!(
        matches!(&feature("SheetLoft").definition.operation, FeatureOperation::Loft(loft) if loft.output.body == Some(BodyForm::Sheet))
    );
    assert!(
        matches!(&feature("Rib").definition.operation, FeatureOperation::Rib(rib) if matches!(&rib.boolean, Some(Boolean::Apply { op: BooleanOp::Cut, .. })))
    );
    let note = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == crate::loss::SldprtLossCode::DesignOperandUnread.kind())
        .unwrap();
    for (name, operand) in [
        ("Turn", "the second direction of a revolve"),
        ("Draft", "the outward direction of a draft"),
        (
            "Move",
            "how the motion of a body move is divided over its copies",
        ),
    ] {
        assert!(
            note.message.contains(feature(name).id.as_str()) && note.message.contains(operand),
            "{}",
            note.message
        );
    }
}

#[test]
fn a_hole_without_a_stated_end_does_not_gain_a_blind_depth() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Hole" Type="HoleWizard" id="9"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moHoleWzd_c", "Hole", 9)]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Hole"))
        .unwrap();
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole")
    };
    assert_eq!(hole.extent, None);
    assert!(decoded.report().losses.iter().any(|loss| loss.code
        == crate::loss::SldprtLossCode::DesignOperandUnread.kind()
        && loss.message.contains("the end condition of a hole")
        && loss.message.contains(feature.id.as_str())));
}
