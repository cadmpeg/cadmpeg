// SPDX-License-Identifier: Apache-2.0

use crate::test_support::design::feature;
use crate::test_support::design::owned_parameter;
use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::nonblank_literal;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken, Neutral, Node};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, SpatialCurve};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::export::{ExportReport, WritePath};
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::{CadIr, SourceFidelity};
use serde_json::Value;

use crate::test_support::cadir::round_trip;
use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
use crate::test_support::history::{
    resolved_feature_classes_with_ids, resolved_feature_objects,
    resolved_features_payload_with_names_relation_and_scalar,
};
use crate::test_support::nist::{ftc_06, ftc_08};
use crate::test_support::parasolid::triangle_body;
use crate::test_support::{is_edit_dropped, set_parameter};
use crate::SldprtCodec;

const EPS_VALUE: f64 = 1.0e-9;
const EPS_ANGLE: f64 = 1.0e-9;

fn decode(bytes: Vec<u8>) -> DecodeResult {
    SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

fn specimen(path: &str) -> DecodeResult {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");
    decode(std::fs::read(format!("{root}{path}")).unwrap())
}

fn part(keywords: &str) -> DecodeResult {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        keywords.as_bytes(),
    ));
    decode(native_envelope_fixture(&source))
}

fn write(ir: &CadIr, fidelity: &SourceFidelity) -> (ExportReport, Vec<u8>) {
    let write = |ir: &CadIr| {
        let mut bytes = Vec::new();
        let report = SldprtCodec
            .plan(EncodeInput::new(ir, Some(fidelity)))
            .unwrap()
            .write_to(&mut bytes)
            .unwrap();
        (report, bytes)
    };
    let (report, bytes) = write(ir);
    assert!(
        write(&round_trip(ir)).1 == bytes,
        "CADIR makes another part"
    );
    (report, bytes)
}

fn dropped(report: &ExportReport) -> Vec<&str> {
    report
        .losses
        .iter()
        .filter(|loss| is_edit_dropped(&loss.code))
        .map(|loss| loss.message.as_str())
        .collect()
}

fn records(design: &Design) -> BTreeSet<String> {
    fn place_free(value: &mut Value) {
        match value {
            Value::String(text) if text.starts_with("sldprt:") => {
                text.retain(|character| !character.is_ascii_digit());
            }
            Value::Array(items) => items.iter_mut().for_each(place_free),
            Value::Object(fields) => {
                for name in ["native_ref", "resolved", "resolved_in", "status", "current"] {
                    fields.remove(name);
                }
                let text = fields
                    .get("definition")
                    .and_then(|definition| definition.pointer("/value/value"));
                let literal = text.is_some_and(|text| {
                    text.get("refs") == Some(&cadmpeg_core::json!([]))
                        || text
                            .pointer("/tokens/0/value")
                            .and_then(Value::as_str)
                            .is_some_and(|text| text.starts_with(['R', '<']))
                });
                if literal && fields.contains_key("value") {
                    fields.remove("definition");
                }
                if let Some(Value::Array(members)) = fields.get_mut("members") {
                    members.sort_by_key(Value::to_string);
                }
                *fields = std::mem::take(fields)
                    .into_iter()
                    .map(|(mut key, mut value)| {
                        if key.starts_with("sldprt:") {
                            key.retain(|character| !character.is_ascii_digit());
                        }
                        place_free(&mut value);
                        (key, value)
                    })
                    .collect();
            }
            _ => {}
        }
    }
    let mut design = json::to_value(design).unwrap();
    let mut records = BTreeSet::new();
    for (arena, value) in design.as_object_mut().unwrap() {
        if arena == "evaluations" || arena == "bodies" {
            continue;
        }
        for record in value.as_array_mut().into_iter().flatten() {
            place_free(record);
            records.insert(format!("{arena} {record}"));
        }
    }
    records
}

fn carried(ir: &CadIr, source: &DecodeResult) -> (ExportReport, DecodeResult) {
    let (report, bytes) = write(ir, source.source_fidelity());
    assert!(
        matches!(report.write_path(), WritePath::Patched { .. }),
        "{report:?}"
    );
    assert_eq!(dropped(&report), Vec::<&str>::new());
    let written = decode(bytes);
    let (expected, read) = (records(&ir.design), records(&written.ir().design));
    assert_eq!(
        read.difference(&expected).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "in place of {:#?}",
        expected.difference(&read).collect::<Vec<_>>()
    );
    assert!(expected.is_subset(&read));
    (report, written)
}

fn number(parameter: &DesignParameter) -> f64 {
    match parameter.value {
        Some(ParameterValue::Number(number)) => number.get(),
        ref other => panic!("{other:?}"),
    }
}

fn extrusion_length(ir: &CadIr) -> &DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            matches!(&parameter.owner, Some(ParameterOwner::Feature(owner))
                if ir.design.features.iter().any(|feature| feature.id == *owner
                    && matches!(feature.definition.operation, FeatureOperation::Extrude(_))))
                && matches!(&parameter.definition, ParameterDefinition::Expression(_))
                && matches!(parameter.value, Some(ParameterValue::Number(_)))
        })
        .unwrap()
}

#[test]
fn a_parameter_edit_of_a_nist_part_is_written_and_nothing_else_changes() {
    for source in [ftc_06(), ftc_08()] {
        let mut ir = source.ir().clone();
        let edited = extrusion_length(&ir).clone();
        set_parameter(&mut ir, &edited.id, number(&edited) + 1.0, UnitSymbol::Mm);
        let (report, _) = carried(&ir, source);
        assert!(
            report
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "evaluation.stale"
                    && loss.message.contains(edited.id.as_str())),
            "{:?}",
            report.losses
        );
    }
}

#[test]
fn a_feature_rename_of_a_nist_part_is_written_and_nothing_else_changes() {
    for source in [ftc_06(), ftc_08()] {
        let mut ir = source.ir().clone();
        let renamed = ir
            .design
            .features
            .iter_mut()
            .find(|feature| matches!(feature.definition.operation, FeatureOperation::Fillet(_)))
            .unwrap();
        renamed.name = Some("Renamed fillet".to_owned());
        let (report, _) = carried(&ir, source);
        assert!(
            !report
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "evaluation.stale"),
            "{:?}",
            report.losses
        );
    }
}

fn with_lane_suppression(flags: [u16; 3]) -> DecodeResult {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default" SourceIndex="0"/><Configuration Name="Long" SourceIndex="1"/><Configuration Name="Odd" SourceIndex="2"/><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">8mm</Dimension></Extrusion></Keywords>"#,
    ));
    for (lane, flag) in flags.into_iter().enumerate() {
        source.extend(make_block(
            0x45,
            &format!("Contents/Config-{lane}-ResolvedFeatures"),
            &resolved_feature_objects(&[("moExtrusion_c", "Boss", 7, flag)]),
        ));
    }
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Default"/></swSolidWorks>"#,
    ));
    decode(native_envelope_fixture(&source))
}

fn lanes_of(ir: &CadIr) -> Vec<crate::records::FeatureInputLane> {
    let mut lanes = crate::test_support::native::sldprt_native(ir).feature_input_lanes;
    lanes.sort_by_key(|lane| lane.configuration.clone());
    lanes
}

fn suppressed_as(source: &DecodeResult, flag: bool) -> (DecodeResult, Vec<Option<u16>>, bool) {
    let mut ir = source.ir().clone();
    ir.design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap()
        .suppressed = Some(Dimension::Literal(flag));
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert!(
        matches!(report.write_path(), WritePath::Patched { .. }),
        "{report:?}"
    );
    assert_eq!(dropped(&report), Vec::<&str>::new());
    let written = decode(bytes);
    let lanes = lanes_of(written.ir());
    assert_eq!(
        *lanes[2].native_payload,
        *lanes_of(source.ir())[2].native_payload
    );
    let flags = lanes
        .iter()
        .map(|lane| {
            crate::resolved_features::suppression::fields(lane, None)[&7].map(|at| {
                u16::from_le_bytes([lane.native_payload[at], lane.native_payload[at + 1]])
            })
        })
        .collect();
    let native = crate::test_support::native::sldprt_native(written.ir());
    let tree = native.feature_histories[0]
        .features
        .iter()
        .any(|feature| feature.name == "Boss" && feature.suppressed);
    (written, flags, tree)
}

fn own_suppression(ir: &CadIr, name: &str) -> Option<bool> {
    let boss = &feature(ir, "Boss").id;
    ir.design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|stated| stated == name)
        })
        .unwrap()
        .overrides
        .features
        .get(boss)
        .and_then(|own| own.suppressed)
}

#[test]
fn a_suppression_writes_the_lanes_that_follow_the_base() {
    let source = with_lane_suppression([0, 1, 2]);
    assert_eq!(own_suppression(source.ir(), "Long"), Some(true));
    let (written, flags, tree) = suppressed_as(&source, true);
    assert_eq!((flags, tree), (vec![Some(1), Some(1), None], false));
    assert_eq!(
        feature(written.ir(), "Boss").suppressed,
        Some(Dimension::Literal(true))
    );
    assert_eq!(own_suppression(written.ir(), "Long"), None);
    assert_eq!(own_suppression(written.ir(), "Odd"), None);
}

#[test]
fn a_suppression_of_a_nist_part_is_written_and_marks_the_solid_stale() {
    let source = ftc_06();
    let mut ir = source.ir().clone();
    let id = extrusion_length(&ir).owner.clone();
    let suppressed = ir
        .design
        .features
        .iter_mut()
        .find(|feature| Some(ParameterOwner::Feature(feature.id.clone())) == id)
        .unwrap();
    suppressed.suppressed = Some(Dimension::Literal(true));
    let id = suppressed.id.clone();
    let (report, written) = carried(&ir, source);
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "evaluation.stale"
                && loss.message.contains(id.as_str())),
        "{:?}",
        report.losses
    );
    assert!(written.ir().design.scopes[0]
        .current
        .iter()
        .any(|current| current.status == EvaluationStatus::Stale));
}

#[test]
fn a_rename_of_a_sketch_feature_is_written() {
    let source = ftc_08();
    let mut ir = source.ir().clone();
    let name = ir
        .design
        .features
        .iter()
        .find(|feature| {
            matches!(feature.definition.operation, FeatureOperation::Sketch(_))
                && feature.native_ref.is_some()
        })
        .and_then(|feature| feature.name.clone())
        .expect("a named sketch feature with a stored history record");
    let mut named = ir
        .design
        .features
        .iter_mut()
        .filter(|feature| feature.name.as_deref() == Some(name.as_str()));
    let (Some(feature), None) = (named.next(), named.next()) else {
        panic!("one feature holds the name {name}");
    };
    assert!(feature.native_ref.is_some());
    feature.name = Some("Profile".to_owned());
    carried(&ir, source);
}

#[test]
fn an_edit_of_a_start_offset_reaches_the_scalar_that_holds_it() {
    let source = specimen("corpus/sldprt/Pair2/extrude_start_offset_flip.SLDPRT");
    let mut ir = source.ir().clone();
    let offset = owned_parameter(&ir, "Boss-Extrude1", "D19").clone();
    let stored_mm = |ir: &CadIr| {
        let offset = owned_parameter(ir, "Boss-Extrude1", "D19");
        let scalar = offset.native_ref.as_ref().unwrap().to_string();
        let lanes = lanes_of(ir);
        let mut scalars = lanes.iter().flat_map(|lane| &lane.scalars);
        let scalar = scalars.find(|stored| stored.id == scalar).unwrap();
        scalar.value.unwrap().get() * 1000.0
    };
    let edited = number(&offset) + 1.0;
    assert!((stored_mm(&ir) - number(&offset)).abs() < 1.0e-9);
    set_parameter(&mut ir, &offset.id, edited, UnitSymbol::Mm);
    let (_, written) = carried(&ir, &source);
    assert!((stored_mm(written.ir()) - edited).abs() < 1.0e-9);

    let parameters = &mut ir.design.parameters;
    let unbound = parameters.iter_mut().find(|stated| stated.id == offset.id);
    unbound.unwrap().native_ref = None;
    let (report, bytes) = write(&ir, source.source_fidelity());
    let messages = dropped(&report);
    let reference = format!("design.parameters[{}].native_ref", offset.id);
    assert!(
        matches!(messages.as_slice(), [message] if message.ends_with(&reference)),
        "{messages:?}"
    );
    assert!((stored_mm(decode(bytes).ir()) - edited).abs() < 1.0e-9);
}

#[test]
fn a_spatial_point_edit_of_a_nist_part_is_written_and_nothing_else_changes() {
    let source = ftc_06();
    let mut ir = source.ir().clone();
    let moved = ir
        .design
        .spatial_sketch_entities
        .iter_mut()
        .find_map(|entity| match &mut entity.definition {
            EntityDefinition::Free(SpatialCurve::Point(point)) => Some(point),
            _ => None,
        })
        .unwrap();
    let Point3 { x, y, z } = moved.get();
    *moved = FinitePoint3::new(Point3::new(x + 0.5, y, z)).unwrap();
    carried(&ir, source);
}

#[test]
fn an_unread_reversal_is_no_cleared_reversal() {
    let source = specimen("corpus/sldprt/Pair1/plane_front_flip.SLDPRT");
    let mut ir = source.ir().clone();
    let boss = ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Boss-Extrude1"))
        .unwrap();
    let FeatureOperation::Extrude(extrude) = &mut boss.definition.operation else {
        panic!("{boss:?}");
    };
    let Some(ExtrudeDirection::ProfileNormal { reversed }) = &mut extrude.direction else {
        panic!("{extrude:?}");
    };
    assert_eq!(*reversed, Some(Dimension::Literal(true)));
    *reversed = None;
    boss.unstated = Some(Unstated::Members);
    let path = format!("design.features[{}].definition", boss.id);
    let (report, bytes) = write(&ir, source.source_fidelity());
    let messages = dropped(&report);
    assert!(
        matches!(messages.as_slice(), [message] if message.contains(&path)),
        "{messages:?}"
    );
    assert_eq!(
        records(&source.ir().design),
        records(&decode(bytes).ir().design)
    );
}

#[test]
fn an_unread_expression_is_not_written() {
    let source = part(
        r#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">12mm</Dimension></Extrusion></Keywords>"#,
    );
    let depth = owned_parameter(source.ir(), "Boss", "Depth").id.clone();
    for (tokens, unplaced) in [
        (Vec::new(), Vec::new()),
        (
            vec![ExpressionToken::Text("2 * ".to_owned())],
            vec![ParameterRef::new(RefTarget::Parameter(depth.clone()))],
        ),
    ] {
        let mut ir = source.ir().clone();
        ir.design
            .parameters
            .iter_mut()
            .find(|parameter| parameter.id == depth)
            .unwrap()
            .definition = ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::SolidWorks,
            tokens,
            unplaced,
        });
        let (report, bytes) = write(&ir, source.source_fidelity());
        let messages = dropped(&report);
        assert!(
            matches!(messages.as_slice(), [message] if message.contains(depth.as_str())),
            "{messages:?}"
        );
        assert_eq!(
            records(&source.ir().design),
            records(&decode(bytes).ir().design)
        );
    }
}

#[test]
fn a_configuration_rename_beside_a_manifest_is_named() {
    let source = specimen("corpus/sldprt/Pair1/plane_front_blind.SLDPRT");
    let mut ir = source.ir().clone();
    let depth = owned_parameter(&ir, "Boss-Extrude1", "D1").id.clone();
    set_parameter(&mut ir, &depth, 12.0, UnitSymbol::Mm);
    let edited = ir.clone();
    ir.design.configurations[0].name = Some(nonblank_literal!("Renamed"));
    let path = format!(
        "design.configurations[{}].name",
        ir.design.configurations[0].id
    );
    let (report, bytes) = write(&ir, source.source_fidelity());
    let messages = dropped(&report);
    assert!(
        matches!(messages.as_slice(), [message] if message.contains(&path)),
        "{messages:?}"
    );
    assert!(records(&edited.design).is_subset(&records(&decode(bytes).ir().design)));
}

#[test]
fn a_feature_rename_rewrites_the_references_to_its_parameters() {
    let source = part(
        r#"<Keywords><Feature Name="Sketch1" Type="Sketch" id="10"><Dimension Name="D1">2mm</Dimension></Feature><Feature Name="Sketch2" Type="Sketch" id="11"><Dimension Name="D1">3mm</Dimension></Feature><Feature Name="Equations" Type="EquationDriven" id="12"><Dimension Name="Result">D1@Sketch1 + D1@Sketch2</Dimension></Feature></Keywords>"#,
    );
    let mut ir = source.ir().clone();
    ir.design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .unwrap()
        .name = Some("Profile".to_owned());
    let (_, written) = carried(&ir, &source);
    let native = crate::test_support::native::sldprt_native(written.ir());
    let equations = &native.feature_histories[0].features[2];
    assert_eq!(equations.parameters["Result"], "D1@Profile + D1@Sketch2");
}

#[test]
fn a_feature_rename_rewrites_a_reference_that_differs_in_case() {
    let source = part(
        r#"<Keywords><Feature Name="Sketch1" Type="Sketch" id="10"><Dimension Name="D1">2mm</Dimension></Feature><Feature Name="Equations" Type="EquationDriven" id="12"><Dimension Name="Result">D1@sketch1 * 2</Dimension></Feature></Keywords>"#,
    );
    let mut ir = source.ir().clone();
    ir.design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .unwrap()
        .name = Some("Profile".to_owned());
    let (_, written) = carried(&ir, &source);
    let native = crate::test_support::native::sldprt_native(written.ir());
    let equations = &native.feature_histories[0].features[1];
    assert_eq!(equations.parameters["Result"], "D1@Profile * 2");
}

#[test]
fn a_feature_rename_rewrites_a_reference_to_a_name_that_two_features_hold() {
    let source = part(
        r#"<Keywords><Feature Name="Sketch1" Type="Sketch" id="10"><Dimension Name="D1">2mm</Dimension></Feature><Feature Name="Sketch1" Type="Sketch" id="11"><Dimension Name="D2">3mm</Dimension></Feature><Feature Name="Equations" Type="EquationDriven" id="12"><Dimension Name="Result">D1@Sketch1 * 2</Dimension></Feature></Keywords>"#,
    );
    let mut ir = source.ir().clone();
    ir.design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Sketch1"))
        .unwrap()
        .name = Some("Profile".to_owned());
    let (_, written) = carried(&ir, &source);
    let native = crate::test_support::native::sldprt_native(written.ir());
    let equations = &native.feature_histories[0].features[2];
    assert_eq!(equations.parameters["Result"], "D1@Profile * 2");
}

#[test]
fn a_driver_edit_changes_the_driven_value() {
    let by_token = r#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="Width">4mm</Dimension></Feature><Extrusion Name="Boss" Type="BossExtrude" id="8" Operation="Join" EndCondition="Blind"><Dimension Name="Depth" Value="8mm">Width * 2</Dimension></Extrusion></Keywords>"#;
    let by_class = r#"<Keywords><Feature Name="Ecuaciones" Type="Ecuaciones" id="102"><Dimension Name="Width">4mm</Dimension></Feature><Extrusion Name="Boss" Type="BossExtrude" id="8" Operation="Join" EndCondition="Blind"><Dimension Name="Depth" Value="8mm">Width * 2</Dimension></Extrusion></Keywords>"#;
    let mut folder = sldprt_with_body(&triangle_body());
    for (section, payload) in [
        ("swXmlContents/KeyWords", by_class.as_bytes().to_vec()),
        (
            "Contents/Config-0-ResolvedFeatures",
            resolved_feature_classes_with_ids(&[("moEqnFolder_c", "Ecuaciones", 102)]),
        ),
    ] {
        folder.extend(make_block(0x42, section, &payload));
    }
    for source in [part(by_token), decode(native_envelope_fixture(&folder))] {
        edits_its_driver(&source);
    }
}

fn edits_its_driver(source: &DecodeResult) {
    let mut ir = source.ir().clone();
    let width = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|stated| *stated == "Width")
        })
        .unwrap()
        .id
        .clone();
    set_parameter(&mut ir, &width, 6.0, UnitSymbol::Mm);
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert_eq!(dropped(&report), Vec::<&str>::new());
    let written = decode(bytes);
    let depth = owned_parameter(written.ir(), "Boss", "Depth");
    assert!((number(depth) - 12.0).abs() < EPS_VALUE, "{depth:?}");
    let native = crate::test_support::native::sldprt_native(written.ir());
    let record = &native.feature_histories[0].features[1];
    assert_eq!(record.parameters["Depth"], "Width * 2");
    assert_eq!(record.dimension_properties["Depth"]["Value"], "12mm");
}

#[test]
fn a_driver_edit_keeps_an_angle_whose_text_is_a_length() {
    for text in [r#""wall""#, r#""wall" * 2"#] {
        let source = part(&format!(
            r#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="wall">4mm</Dimension></Feature><Revolve Name="Turn" Type="Revolve" id="8"><Dimension Name="D1" Value="30deg">{text}</Dimension></Revolve></Keywords>"#
        ));
        let mut ir = source.ir().clone();
        let turn = owned_parameter(&ir, "Turn", "D1");
        assert_eq!(turn.kind, Some(ValueKind::Quantity(Quantity::ANGLE)));
        let ParameterDefinition::Expression(expression) = &turn.definition else {
            panic!("{turn:?}");
        };
        let [ParameterRef {
            target: RefTarget::Parameter(wall),
            ..
        }] = expression.references()[..]
        else {
            panic!("{expression:?}");
        };
        let wall = wall.clone();
        set_parameter(&mut ir, &wall, 6.0, UnitSymbol::Mm);
        assert_eq!(owned_parameter(&ir, "Turn", "D1").value, None);
        let (report, bytes) = write(&ir, source.source_fidelity());
        assert_eq!(dropped(&report), Vec::<&str>::new());
        let written = decode(bytes);
        let native = crate::test_support::native::sldprt_native(written.ir());
        let record = &native.feature_histories[0].features[1];
        assert_eq!(record.parameters["D1"], text);
        assert_eq!(record.dimension_properties["D1"]["Value"], "30deg");
    }
}

#[test]
fn a_full_revolve_made_partial_is_written() {
    let source = part(
        r#"<Keywords><Revolve Name="Turn" Type="Revolve" id="7"><Dimension Name="D1">360°</Dimension></Revolve></Keywords>"#,
    );
    let mut ir = source.ir().clone();
    let angle = owned_parameter(&ir, "Turn", "D1").id.clone();
    set_parameter(&mut ir, &angle, 172.0, UnitSymbol::Deg);
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert_eq!(dropped(&report), Vec::<&str>::new());
    let written = decode(bytes);
    let read = number(owned_parameter(written.ir(), "Turn", "D1"));
    assert!((read - 172f64.to_radians()).abs() < EPS_ANGLE, "{read}");
    let turn = feature(written.ir(), "Turn");
    let FeatureOperation::Revolve(revolve) = &turn.definition.operation else {
        panic!("the feature stays a revolve");
    };
    assert_eq!(revolve.span, None);
    assert_eq!(turn.unstated, Some(Unstated::Members));
}

#[test]
fn an_edited_value_keeps_the_display_sign_of_its_record() {
    let source = part(
        r#"<Keywords><Feature Name="Sketch1" Type="Sketch" id="7"><Dimension Name="Radius">R0.5</Dimension><Dimension Name="Diameter">&lt;MOD-DIAM&gt;3.18</Dimension></Feature></Keywords>"#,
    );
    let mut ir = source.ir().clone();
    for (name, value) in [("Radius", 2.0), ("Diameter", 4.0)] {
        let id = owned_parameter(&ir, "Sketch1", name).id.clone();
        set_parameter(&mut ir, &id, value, UnitSymbol::Mm);
    }
    let (_, written) = carried(&ir, &source);
    let native = crate::test_support::native::sldprt_native(written.ir());
    let parameters = &native.feature_histories[0].features[0].parameters;
    assert_eq!(parameters["Radius"], "R2mm");
    assert_eq!(parameters["Diameter"], "<MOD-DIAM>4mm");
}

#[test]
fn a_design_edit_precedes_a_native_edit_of_the_same_field() {
    let source = part(
        r#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">12mm</Dimension></Extrusion><Extrusion Name="Tab" Type="BossExtrude" id="8"><Dimension Name="Depth">3mm</Dimension></Extrusion></Keywords>"#,
    );
    let mut ir = source.ir().clone();
    crate::test_support::native::update_sldprt_native(&mut ir, |native| {
        for feature in &mut native.feature_histories[0].features {
            feature
                .parameters
                .insert(cadmpeg_core::nonblank_literal!("Depth"), "7mm".into());
        }
    });
    let depth = owned_parameter(&ir, "Boss", "Depth").id.clone();
    set_parameter(&mut ir, &depth, 20.0, UnitSymbol::Mm);
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert!(
        matches!(report.write_path(), WritePath::Patched { .. }),
        "{:?}",
        report.losses
    );
    let written = decode(bytes);
    assert!((number(owned_parameter(written.ir(), "Boss", "Depth")) - 20.0).abs() < EPS_VALUE);
    assert!((number(owned_parameter(written.ir(), "Tab", "Depth")) - 7.0).abs() < EPS_VALUE);
}

#[test]
fn a_configuration_rename_and_a_new_active_configuration_are_written() {
    let mut bytes = sldprt_with_body(&triangle_body());
    bytes.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default" id="0" SourceIndex="0"/><Configuration Name="Large" id="1" SourceIndex="1"/><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">12mm</Dimension></Extrusion></Keywords>"#,
    ));
    bytes.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<?xml version="1.0"?><swSolidWorks swVersion="13100"><swModel swName="part" swConfigurationName="Default"/></swSolidWorks>"#,
    ));
    let source = decode(native_envelope_fixture(&bytes));
    let mut ir = source.ir().clone();
    for configuration in &mut ir.design.configurations {
        let name = configuration.name.as_ref().unwrap();
        configuration.name = NonBlankString::new(format!("{name} renamed"));
    }
    let (_, written) = carried(&ir, &source);
    let names = written
        .ir()
        .design
        .configurations
        .iter()
        .map(|configuration| configuration.name.as_ref().unwrap().as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(names, BTreeSet::from(["Default renamed", "Large renamed"]));

    let mut ir = source.ir().clone();
    let large = ir
        .design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|name| *name == "Large")
        })
        .unwrap()
        .id
        .clone();
    let scope = ir.design.scopes[0].definition.clone();
    cadmpeg_check::edit::Editor::new(&mut ir, &Strictness::default())
        .unwrap()
        .set_active_configuration(&scope, &large)
        .unwrap();
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert_eq!(dropped(&report), Vec::<&str>::new());
    let written = decode(bytes);
    let active = written.ir().design.scopes[0]
        .active_configuration
        .as_ref()
        .unwrap();
    let active = written
        .ir()
        .design
        .configurations
        .iter()
        .find(|configuration| configuration.id == *active)
        .unwrap();
    assert_eq!(active.name, Some(nonblank_literal!("Large")));
}

fn dimension_lane(names: &[&str], metres: f64) -> Vec<u8> {
    resolved_features_payload_with_names_relation_and_scalar(
        &[0, 1, 1, 1],
        names,
        "sgPntPntDist",
        metres,
    )
}

/// A stream of the dimension D1 and of a second one, each with a distance.
fn dimension_pair(name: &str, [first, second]: [f64; 2]) -> Vec<u8> {
    let mut payload = dimension_lane(&["Sketch1", "D1", "D1"], first);
    let mut put = |old: &[u8], new: &[u8]| {
        let at = memchr::memmem::rfind(&payload, old).unwrap();
        payload[at..at + old.len()].copy_from_slice(new);
    };
    let utf16 =
        |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    put(&first.to_le_bytes(), &second.to_le_bytes());
    put(&utf16("D1"), &utf16(name));
    payload
}

fn with_dimension_lanes(display: &str, lanes: &[(&[&str], f64)]) -> DecodeResult {
    let lanes = lanes
        .iter()
        .map(|(names, metres)| dimension_lane(names, *metres));
    with_dimension_payloads(&[display], &lanes.collect::<Vec<_>>())
}

fn with_dimension_payloads(display: &[&str], lanes: &[Vec<u8>]) -> DecodeResult {
    let mut source = sldprt_with_body(&triangle_body());
    let configurations = (0..lanes.len())
        .map(|at| format!(r#"<Configuration Name="Size {at}" SourceIndex="{at}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    let dimensions = (1..)
        .zip(display)
        .map(|(at, display)| format!(r#"<Dimension Name="D{at}">{display}</Dimension>"#))
        .collect::<Vec<_>>()
        .concat();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        format!(
            r#"<Keywords>{configurations}<Feature Name="Sketch1" Type="Sketch" id="7">{dimensions}</Feature></Keywords>"#
        )
        .as_bytes(),
    ));
    for (at, lane) in lanes.iter().enumerate() {
        let section = format!("Contents/Config-{at}-ResolvedFeatures");
        source.extend(make_block(0x45, &section, lane));
    }
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Size 0"/></swSolidWorks>"#,
    ));
    decode(native_envelope_fixture(&source))
}

fn scalar_values(ir: &CadIr) -> Vec<Vec<f64>> {
    lanes_of(ir)
        .iter()
        .map(|lane| {
            let values = lane.scalars.iter().filter_map(|scalar| scalar.value);
            values.map(FiniteReal::get).collect()
        })
        .collect()
}

/// Sets the dimension `D1` of the sketch to 30 mm.
fn with_d1_at_30_mm(source: &DecodeResult) -> (ExportReport, CadIr) {
    let mut ir = source.ir().clone();
    let id = owned_parameter(&ir, "Sketch1", "D1").id.clone();
    set_parameter(&mut ir, &id, 30.0, UnitSymbol::Mm);
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert!(
        matches!(report.write_path(), WritePath::Patched { .. }),
        "{:?}",
        report.write_path()
    );
    let written = decode(bytes).ir().clone();
    let value = owned_parameter(&written, "Sketch1", "D1").value.clone();
    assert_eq!(
        value,
        Some(ParameterValue::Number(FiniteReal::new(30.0).unwrap()))
    );
    (report, written)
}

fn unwritable(report: &ExportReport) -> Vec<&str> {
    let losses = report.losses.iter();
    losses
        .filter(|loss| loss.code.local_code() == "value.unwritable")
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn a_dimension_that_every_configuration_shares_is_written_in_each_stream() {
    let source = with_dimension_lanes("25mm", &[(&["Sketch1", "D1"][..], 0.025); 2]);
    let (report, written) = with_d1_at_30_mm(&source);
    assert_eq!(scalar_values(&written), [[0.03], [0.03]]);
    assert_eq!(unwritable(&report), Vec::<&str>::new());
    assert_eq!(dropped(&report), Vec::<&str>::new());
}

#[test]
fn a_value_that_the_parent_of_a_configuration_states_is_written_for_the_child() {
    let lanes: [(&[&str], f64); 4] = [
        (&["Sketch1", "D1"], 0.025),
        (&["Sketch1", "D1"], 0.040),
        (&["Sketch1", "D1"], 0.030),
        (&["Sketch1", "D1"], 0.035),
    ];
    let source = with_dimension_lanes("25mm", &lanes);
    let mut ir = source.ir().clone();
    let id = owned_parameter(&ir, "Sketch1", "D1").id.clone();
    // The fourth configuration inherits through the third, which states nothing.
    for child in [2, 3] {
        let parent = ir.design.configurations[child - 1].id.clone();
        let child = &mut ir.design.configurations[child];
        child.parent = Some(parent);
        child.overrides.parameters.remove(&id).unwrap();
    }
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert!(
        matches!(report.write_path(), WritePath::Patched { .. }),
        "{:?}",
        report.write_path()
    );
    assert_eq!(
        scalar_values(decode(bytes).ir()),
        [[0.025], [0.040], [0.040], [0.040]]
    );
}

#[test]
fn a_dimension_with_two_stored_numbers_is_reported_as_kept() {
    let source = with_dimension_lanes("25mm", &[(&["Sketch1", "D1", "D1"], 0.025)]);
    let (report, written) = with_d1_at_30_mm(&source);
    assert_eq!(scalar_values(&written), [[0.025, 0.025]]);
    let id = owned_parameter(source.ir(), "Sketch1", "D1").id.as_str();
    assert!(matches!(unwritable(&report)[..], [text] if text.contains(id)));
}

/// The number of another configuration is not the one of the active
/// configuration, also where it alone has the value of the parameter.
#[test]
fn a_dimension_that_only_another_configuration_stores_is_reported_as_kept() {
    let lanes = [
        dimension_pair("D1", [0.040, 0.050]),
        dimension_lane(&["Sketch1", "D1"], 0.025),
    ];
    let source = with_dimension_payloads(&["25mm"], &lanes);
    let (report, written) = with_d1_at_30_mm(&source);
    assert_eq!(scalar_values(&written), [vec![0.040, 0.050], vec![0.03]]);
    let id = owned_parameter(source.ir(), "Sketch1", "D1").id.as_str();
    assert!(matches!(unwritable(&report)[..], [text] if text.contains(id)));
}

#[test]
fn a_configuration_with_two_stored_numbers_is_reported_as_kept() {
    let lanes: [(&[&str], f64); 2] = [
        (&["Sketch1", "D1"], 0.025),
        (&["Sketch1", "D1", "D1"], 0.025),
    ];
    let source = with_dimension_lanes("25mm", &lanes);
    let (report, written) = with_d1_at_30_mm(&source);
    assert_eq!(scalar_values(&written), [vec![0.03], vec![0.025, 0.025]]);
    let other = source.ir().design.configurations[1].id.as_str();
    assert!(matches!(dropped(&report)[..], [text] if text.contains(other)));
}

/// The configuration changes the parameter that the new formula of the base
/// uses, so its own stored number is not the one of the base.
#[test]
fn a_configuration_that_keeps_its_number_under_a_new_formula_is_reported() {
    let lanes = [[0.025, 0.025], [0.010, 0.025]];
    let lanes = lanes.map(|metres| dimension_pair("D2", metres));
    let source = with_dimension_payloads(&["25mm", "25mm"], &lanes);
    let mut ir = source.ir().clone();
    let own = &ir.design.configurations[1].overrides.parameters;
    assert!(own.contains_key(&owned_parameter(&ir, "Sketch1", "D1").id));
    let used = ParameterRef::new(RefTarget::Parameter(
        owned_parameter(&ir, "Sketch1", "D1").id.clone(),
    ));
    let formula = Expression::Neutral(Neutral(Node::Reference(used)));
    let id = owned_parameter(&ir, "Sketch1", "D2").id.clone();
    let mut parameters = ir.design.parameters.iter_mut();
    parameters.find(|row| row.id == id).unwrap().definition =
        ParameterDefinition::Expression(formula);
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert_eq!(report.synthesis_cause(), None);
    assert!(matches!(report.write_path(), WritePath::Patched { .. }));
    let other = ir.design.configurations[1].id.as_str();
    assert!(
        matches!(dropped(&report)[..], [text] if text.contains(other) && text.contains(id.as_str())),
        "{:?}",
        dropped(&report)
    );
    let written = decode(bytes);
    assert_eq!(
        scalar_values(written.ir()),
        [[0.025, 0.025], [0.010, 0.025]]
    );
}

/// Of two stored numbers of one name, the one that differs from zero by
/// rounding is the number of a dimension of zero.
#[test]
fn a_zero_dimension_takes_the_stored_number_that_is_zero_but_for_rounding() {
    const NOISE: f64 = 1.0e-17;
    let payload = dimension_pair("D1", [NOISE, 0.025]);
    let source = with_dimension_payloads(&["0mm"], &[payload]);
    let (report, written) = with_d1_at_30_mm(&source);
    assert_eq!(scalar_values(&written), [[0.03, 0.025]]);
    assert_eq!(unwritable(&report), Vec::<&str>::new());
}

#[test]
fn a_rename_reaches_the_object_name_of_every_configuration() {
    let source = with_lane_suppression([0, 0, 0]);
    let mut ir = source.ir().clone();
    ir.design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap()
        .name = Some("Case".to_owned());
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert_eq!(dropped(&report), Vec::<&str>::new());
    for lane in lanes_of(decode(bytes).ir()) {
        let names = lane.names.iter().map(|name| name.value.as_str());
        assert_eq!(
            names.collect::<Vec<_>>(),
            ["Case"],
            "{:?}",
            lane.configuration
        );
    }
}

#[test]
fn a_parameter_edit_excuses_the_relations_of_its_own_sketch_only() {
    use super::difference::{json, Expected};
    use cadmpeg_ir::design::ops::sketch::{RadialMeasure, SketchRelation};

    let stored = cadmpeg_test_support::design::cube_with_constrained_sketches();
    let turn = cadmpeg_test_support::design::parameter_named(&stored, "Turn")
        .id
        .clone();
    let mut replayed = stored.clone();
    set_parameter(&mut replayed, &turn, 2.0, UnitSymbol::Mm);
    let expected = Expected::new(
        &json(&stored.design).unwrap(),
        &json(&replayed.design).unwrap(),
        &[super::Edit::Parameter(turn)],
        true,
    );
    let unmet = |key: &str, change: &dyn Fn(&mut SketchRelation<_>)| {
        let mut read = replayed.design.clone();
        let constraint = read
            .sketch_constraints
            .iter_mut()
            .find(|constraint| constraint.id.as_str().ends_with(key))
            .unwrap();
        change(&mut constraint.relation);
        expected.unmet(&read).unwrap().len()
    };
    assert_eq!(unmet("#turn", &|_| ()), 0);
    let measured = |relation: &mut SketchRelation<_>| {
        let SketchRelation::Radial { measure, .. } = relation else {
            panic!("a radial relation: {relation:?}");
        };
        *measure = RadialMeasure::Diameter;
    };
    assert_eq!(unmet("#turn", &measured), 0);
    let turned = |relation: &mut SketchRelation<_>| {
        let SketchRelation::Horizontal { a, .. } = relation.clone() else {
            panic!("a horizontal relation: {relation:?}");
        };
        *relation = SketchRelation::Vertical { a, b: None };
    };
    assert_ne!(unmet("#horizontal", &turned), 0);
}

#[test]
fn stating_scalars_keeps_a_thin_revolve_value_only_scalar() {
    use crate::design_read::nodes::Role;
    use crate::design_read::parameters::Parameter;
    use crate::design_read::DesignRead;
    use crate::records::{
        Feature as NativeFeature, FeatureHistory, FeatureInputLane, FeatureInputName,
        FeatureInputScalar, FeatureInputScalarRole, FeatureSource, ObjectId,
    };
    use crate::test_support::records::feature_node;

    let build = |input_class: &str, expression: &str| {
        let mut payload = vec![0x00, 0x00, 0xff, 0xfe, 0xff, 0x02];
        payload.extend("D1".encode_utf16().flat_map(u16::to_le_bytes));
        let header_at = payload.len();
        assert_eq!(header_at, 10);
        payload.extend([
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00,
        ]);
        let value_at = payload.len();
        payload.extend((90.0_f64.to_radians()).to_le_bytes());
        assert_eq!(value_at, header_at + 14);
        let mut feature = NativeFeature {
            id: "feat".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(1),
            ordinal: 0,
            name: "RevThin".into(),
            kind: "Feature".into(),
            input_class: Some(input_class.into()),
            suppressed: false,
            parameters: std::collections::BTreeMap::new(),
            dimension_properties: std::collections::BTreeMap::new(),
            properties: std::collections::BTreeMap::new(),
            text: None,
            content: Vec::new(),
        };
        feature
            .parameters
            .insert(nonblank_literal!("D1"), expression.into());
        let param_id =
            cadmpeg_ir::design::ids::ParameterId::mint("sldprt:model:parameter#d1").unwrap();
        let node_id = cadmpeg_ir::design::ids::FeatureId::mint("sldprt:model:feature#1").unwrap();
        let native = crate::native::SldprtNative {
            feature_histories: vec![FeatureHistory {
                id: "history".into(),
                part_name: None,
                properties: std::collections::BTreeMap::new(),
                content: Vec::new(),
                configurations: Vec::new(),
                features: vec![feature],
            }],
            feature_input_lanes: vec![FeatureInputLane {
                id: "lane".into(),
                configuration: None,
                native_payload: payload.into(),
                classes: Vec::new(),
                names: vec![FeatureInputName {
                    id: "name".into(),
                    parent: "lane".into(),
                    ordinal: 0,
                    offset: 0,
                    value: "D1".into(),
                    object_id: ObjectId::from_value(2),
                }],
                scalars: vec![FeatureInputScalar {
                    id: "scalar".into(),
                    parent: "lane".into(),
                    feature_ref: Some("feat".into()),
                    ordinal: 0,
                    offset: u64::try_from(value_at).unwrap(),
                    object_id: Some(2),
                    name: "name".into(),
                    value: FiniteReal::new(90.0_f64.to_radians()),
                    role: FeatureInputScalarRole::Driving,
                    operands: Vec::new(),
                    archive_class: None,
                    archive_object_id: None,
                }],
                relation_bindings: Vec::new(),
                relation_instances: Vec::new(),
                body_selections: Vec::new(),
                edge_selections: Vec::new(),
                surface_selections: Vec::new(),
                generated_surface_identities: Vec::new(),
                references: Vec::new(),
                sketch_entities: Vec::new(),
            }],
            ..Default::default()
        };
        let mut read = DesignRead::default();
        read.nodes.push(feature_node(
            node_id.clone(),
            Some("RevThin"),
            "feat",
            Role::Other,
        ));
        read.parameters.push(Parameter {
            id: param_id.clone(),
            owner: Some(node_id),
            ordinal: 0,
            name: "D1".into(),
            expression: expression.into(),
            display: None,
            value: None,
            dependencies: Vec::new(),
            properties: std::collections::BTreeMap::new(),
            pmi: None,
            native_ref: None,
        });
        (super::carriers::stating_scalars(&native, &read), param_id)
    };
    let (thin, thin_id) = build("moRevolutionThin_c", "90°");
    assert_eq!(thin[0].get(&thin_id), Some(&vec![0]));
    let (ordinary, ordinary_id) = build("moExtrusion_c", "90°");
    assert_eq!(ordinary[0].get(&ordinary_id), None);
}

/// A text of zero beside a stored number that differs from zero by rounding
/// takes the new value.
#[test]
fn a_text_of_zero_takes_the_new_value_beside_a_number_that_rounding_left() {
    let number = |value| ParameterValue::Number(FiniteReal::new(value).unwrap());
    let scaled = super::text::stored_scale("0", Some(&number(1.0e-14)), Some(&number(30.0)));
    assert_eq!(scaled.as_deref(), Some("30"));
}

/// A stream declares a class at its first object only, so a later object of the
/// class is found by its name.
#[test]
fn a_rename_reaches_a_stream_that_declares_the_class_before_another_object() {
    use crate::records::{FeatureInputClass, FeatureInputName, ObjectId};
    let lane = |id: &str, names: &[(&str, u64)]| {
        let mut lane = crate::test_support::history::bare_lane(id);
        lane.classes = vec![FeatureInputClass {
            id: format!("{id}:class"),
            parent: id.to_owned(),
            ordinal: 0,
            offset: 0,
            name: "moExtrusion_c".to_owned(),
        }];
        lane.names = (0..)
            .zip(names)
            .map(|(ordinal, (value, offset))| FeatureInputName {
                id: format!("{id}:name#{ordinal}"),
                parent: id.to_owned(),
                ordinal,
                offset: *offset,
                object_id: ObjectId::from_value(ordinal),
                value: (*value).to_owned(),
            })
            .collect();
        lane
    };
    let behind_class = 6 + cadmpeg_core::decode::u64_from_index("moExtrusion_c".len());
    let native = crate::native::SldprtNative {
        feature_input_lanes: vec![
            lane("first", &[("Boss", behind_class)]),
            lane("second", &[("Base", behind_class), ("Boss", 100)]),
        ],
        ..Default::default()
    };
    let record = crate::records::Feature {
        id: "boss".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: crate::records::FeatureSource::from_value(1),
        ordinal: 1,
        name: "Boss".into(),
        kind: "Extrusion".into(),
        input_class: Some("moExtrusion_c".into()),
        suppressed: false,
        parameters: std::collections::BTreeMap::new(),
        dimension_properties: std::collections::BTreeMap::new(),
        properties: std::collections::BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let renames =
        super::carriers::feature_input_renames(&native, &record, &nonblank_literal!("Case"))
            .ok()
            .expect("a rename");
    let renamed = renames
        .iter()
        .map(|rename| (rename.lane.as_str(), rename.name_index))
        .collect::<Vec<_>>();
    assert_eq!(renamed, [("first", 0), ("second", 1)]);
}
