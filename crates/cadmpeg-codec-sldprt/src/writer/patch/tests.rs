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
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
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
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::{CadIr, SourceFidelity};
use serde_json::Value;

use crate::test_support::cadir::round_trip;
use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
use crate::test_support::history::{resolved_feature_classes_with_ids, resolved_feature_objects};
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

/// The decode of a file of the repository.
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

/// Writes `ir`, and checks that the document read from its CADIR makes the
/// same part.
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

/// The records of `design` as JSON text, each native id without the numbers
/// that place its record in the file, and without what a write states anew.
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
                // The text of a literal that the record states in its unit,
                // and with its display sign.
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
                // The order of a timeline, which the decode derives.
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

/// Writes the edited document `ir` of `source`, checks that the part decodes
/// as `ir` and states no dropped edit, and returns it decoded.
fn carried(ir: &CadIr, source: &DecodeResult) -> (ExportReport, DecodeResult) {
    carried_as(ir, source, &ir.design)
}

/// [`carried`], with a part that decodes as `design`.
fn carried_as(ir: &CadIr, source: &DecodeResult, design: &Design) -> (ExportReport, DecodeResult) {
    let (report, bytes) = write(ir, source.source_fidelity());
    assert!(
        matches!(report.write_path(), WritePath::Patched { .. }),
        "{report:?}"
    );
    assert_eq!(dropped(&report), Vec::<&str>::new());
    let written = decode(bytes);
    let (expected, read) = (records(design), records(&written.ir().design));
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

/// The first length parameter of an extrusion of `ir`.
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

/// A part whose extrusion `Boss` has the lane flags `flags` in the
/// configurations `Default` (active), `Long` and `Odd`.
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

/// The lanes of `ir` in configuration order.
fn lanes_of(ir: &CadIr) -> Vec<crate::records::FeatureInputLane> {
    let mut lanes = crate::test_support::native::sldprt_native(ir).feature_input_lanes;
    lanes.sort_by_key(|lane| lane.configuration.clone());
    lanes
}

/// Writes the base suppression `flag` of `Boss` in `source`, and returns the
/// read-back of the written part, the flag of `Boss` that each lane gives in
/// configuration order, and whether its feature tree states `Boss`
/// suppressed. The unread lane is the same as in `source`.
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

/// The suppression that the configuration `name` of `ir` states of `Boss`.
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

/// Suppressing the base writes the active lane's flag and not the feature
/// tree. A lane that already suppresses the feature and an unread lane keep
/// their flags, and the configuration that suppressed it states no override.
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

/// Unsuppressing the base writes the active lane's flag. A lane that already
/// builds the feature and an unread lane keep their flags, and the
/// configuration that built it states no override.
#[test]
fn an_unsuppression_writes_the_lanes_that_follow_the_base() {
    let source = with_lane_suppression([1, 0, 2]);
    assert_eq!(own_suppression(source.ir(), "Long"), Some(false));
    let (written, flags, tree) = suppressed_as(&source, false);
    assert_eq!((flags, tree), (vec![Some(0), Some(0), None], false));
    assert_eq!(
        feature(written.ir(), "Boss").suppressed,
        Some(Dimension::Literal(false))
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
    let mut design = ir.design.clone();
    for container in &mut design.containers {
        if let Container::Ordered { rollback, .. } = container {
            assert_eq!(rollback.take(), Some(Rollback::End));
        }
    }
    let (report, written) = carried_as(&ir, source, &design);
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

/// A rename addressed by a sketch feature's name reaches the one feature
/// that holds the name, which a stored history record states.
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

/// A record of a value alone takes the value, though the decode binds the
/// parameter to no scalar.
#[test]
fn an_edit_of_a_parameter_without_a_bound_scalar_is_written() {
    let source = specimen("corpus/sldprt/Pair2/extrude_start_offset_flip.SLDPRT");
    let mut ir = source.ir().clone();
    let offset = owned_parameter(&ir, "Boss-Extrude1", "D19").clone();
    assert_eq!(offset.native_ref, None);
    set_parameter(&mut ir, &offset.id, number(&offset) + 1.0, UnitSymbol::Mm);
    carried(&ir, &source);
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

/// The reversal that an extrusion with unread operands does not state is not
/// the cleared one.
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

/// Source text that the document does not state, or not whole, is no text to
/// write.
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
            vec![ParameterRef {
                through: None,
                target: RefTarget::Parameter(depth.clone()),
            }],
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

/// A manifest lists the names of the configurations, so a rename beside it
/// is named, and the other edits are written.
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

/// A rename rewrites the references to the feature's parameters and no
/// other reference.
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

/// An edit of a driver changes the value of the parameter it drives, where the
/// folder of the driver is known by its token and where only its class says so.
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

/// Edits the `Width` of `source`, and checks that `Depth` is its double.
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

/// An edit of a driver keeps the stored value of a dimension whose text has
/// another kind of value.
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

/// The text `"wall"` of one dimension can be copied to another.
#[test]
fn a_copied_reference_text_is_written() {
    let source = part(
        r#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="wall">4mm</Dimension></Feature><Revolve Name="Turn" Type="Revolve" id="8"><Dimension Name="D1" Value="30deg">"wall"</Dimension></Revolve><Revolve Name="Back" Type="Revolve" id="9"><Dimension Name="D1" Value="45deg">45deg</Dimension></Revolve></Keywords>"#,
    );
    let mut ir = source.ir().clone();
    let ParameterDefinition::Expression(copied) =
        owned_parameter(&ir, "Turn", "D1").definition.clone()
    else {
        panic!("the dimension states an expression");
    };
    assert!(
        matches!(&copied, Expression::Source { unplaced, .. } if unplaced.len() == 1),
        "{copied:?}"
    );
    let back = owned_parameter(&ir, "Back", "D1").id.clone();
    ir.edit(&Strictness::default())
        .unwrap()
        .set_parameter_expression(&back, copied)
        .unwrap();
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert_eq!(dropped(&report), Vec::<&str>::new());
    let written = decode(bytes);
    let native = crate::test_support::native::sldprt_native(written.ir());
    let record = &native.feature_histories[0].features[2];
    assert_eq!(record.parameters["D1"], r#""wall""#);
}

/// A size whose edit makes it an expression stays the size of its feature.
#[test]
fn a_size_edited_to_an_expression_stays_the_operand_of_its_feature() {
    let source = part(
        r#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="7" EndCondition="Blind"><Dimension Name="Depth">8mm</Dimension></Extrusion><Fillet Name="Round" Type="Fillet" id="8"><Dimension Name="D1">2mm</Dimension></Fillet></Keywords>"#,
    );
    let mut ir = source.ir().clone();
    let depth = owned_parameter(&ir, "Boss", "Depth").id.clone();
    let radius = owned_parameter(&ir, "Round", "D1").id.clone();
    let edited = ir.design.parameters.iter_mut();
    let edited = edited
        .filter(|parameter| parameter.id == radius)
        .collect::<Vec<_>>();
    for parameter in edited {
        parameter.definition = ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::SolidWorks,
            tokens: vec![
                ExpressionToken::Reference(ParameterRef {
                    through: None,
                    target: RefTarget::Parameter(depth.clone()),
                }),
                ExpressionToken::Text(" / 4".to_owned()),
            ],
            unplaced: Vec::new(),
        });
    }
    let (report, bytes) = write(&ir, source.source_fidelity());
    assert_eq!(dropped(&report), Vec::<&str>::new());
    let written = decode(bytes);
    let radius = &owned_parameter(written.ir(), "Round", "D1").id;
    let FeatureOperation::Fillet(fillet) = &feature(written.ir(), "Round").definition.operation
    else {
        panic!("the feature stays a fillet");
    };
    assert!(matches!(&fillet.sets[..],
        [FilletSet::Edges { section, .. }]
            if section.size == Some(FilletSize::Radius(Dimension::Parameter(radius.clone())))));
}

/// A partial turn whose sense no record stores leaves the span of the revolve
/// unread, which does not refuse the edit that makes it.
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

/// A record that states its value in a unit takes the literal of the edit.
#[test]
fn an_edited_value_is_stated_in_the_unit_of_the_edit() {
    let source = part(
        r#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">1.5in</Dimension></Extrusion></Keywords>"#,
    );
    let mut ir = source.ir().clone();
    let depth = owned_parameter(&ir, "Boss", "Depth").id.clone();
    set_parameter(&mut ir, &depth, 2.0, UnitSymbol::In);
    let (_, written) = carried(&ir, &source);
    assert!((number(owned_parameter(written.ir(), "Boss", "Depth")) - 50.8).abs() < EPS_VALUE);
    let native = crate::test_support::native::sldprt_native(written.ir());
    assert_eq!(
        native.feature_histories[0].features[0].parameters["Depth"],
        "2in"
    );
}

/// The display sign of a dimension stays before the literal of its edit.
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

/// Where one design edit has no stored record, the write states it and
/// writes the others.
#[test]
fn an_edit_without_a_stored_record_is_named_beside_a_written_one() {
    let source = part(
        r#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">12mm</Dimension></Extrusion></Keywords>"#,
    );
    let mut ir = source.ir().clone();
    let depth = owned_parameter(&ir, "Boss", "Depth").id.clone();
    set_parameter(&mut ir, &depth, 20.0, UnitSymbol::Mm);
    ir.design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == depth)
        .unwrap()
        .comment = Some("edited".to_owned());
    let path = format!("design.parameters[{depth}].comment");
    let (report, bytes) = write(&ir, source.source_fidelity());
    let messages = dropped(&report);
    assert!(
        matches!(messages.as_slice(), [message] if message.contains(&path)),
        "{messages:?}"
    );
    let written = decode(bytes);
    assert!((number(owned_parameter(written.ir(), "Boss", "Depth")) - 20.0).abs() < EPS_VALUE);
}

/// A native edit is written where no design edit writes the same field, and
/// the design edit where one does.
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

/// A configuration rename reaches the record of the configuration, and the
/// part's document XML where it names the active one.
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
    ir.edit(&Strictness::default())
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
