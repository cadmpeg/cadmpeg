// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::EditableDecodeResult;

use super::super::{
    EvaluationParameter, HistoryRecord, HistoryValue, InstanceReference, ObjectReference,
    RecordType, SubdEdgeChain, Value, ANONYMOUS, HISTORY_CLASS,
};
use super::{project, Design, ObjectBodies, Source};
use crate::chunks::ArchiveVersion;
use crate::settings::{MillimeterScale, Point3, Xform};
use crate::test_support::test_dump::{
    anonymous_chunk, class_wrapper, crc_chunk, crc_table, fixed_attributes, long_chunk,
    minimal_document, nested_crc_chunk, point_payload, short_chunk, table, POINT_CLASS,
};
use crate::wire::Uuid;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Point3 as Position3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FiniteVector;

const ARCHIVE: ArchiveVersion = ArchiveVersion::V5;

fn id(value: u8) -> Uuid {
    let mut bytes = [0; 16];
    bytes[15] = value;
    Uuid::from_canonical(bytes)
}

fn point_object(object: Uuid, point: [f64; 3]) -> Vec<u8> {
    let object_type = short_chunk(ARCHIVE, 0x8200_0071, 1);
    let mut uuid_body = POINT_CLASS.to_vec();
    uuid_body.extend(crc32fast::hash(&POINT_CLASS).to_le_bytes());
    let class_uuid = long_chunk(ARCHIVE, 0x0002_fffb, &uuid_body);
    let class_data = crc_chunk(ARCHIVE, 0x0002_fffc, &point_payload(point));
    let class_end = short_chunk(ARCHIVE, 0x8002_7fff, 0);
    let class = long_chunk(
        ARCHIVE,
        0x0002_7ffa,
        &[class_uuid, class_data, class_end].concat(),
    );
    let mut attributes = fixed_attributes(0, 0, Some(true));
    attributes[1..17].copy_from_slice(&object.to_wire());
    let attributes = crc_chunk(ARCHIVE, 0x0200_8072, &attributes);
    let object_end = short_chunk(ARCHIVE, 0x8200_007f, 0);
    nested_crc_chunk(
        ARCHIVE,
        0x2000_8070 | crate::chunks::TCODE_CRC,
        &[object_type, class, attributes, object_end].concat(),
    )
}

fn versioned(minor: i32, body: &[u8]) -> Vec<u8> {
    let mut payload = 1_i32.to_le_bytes().to_vec();
    payload.extend(minor.to_le_bytes());
    payload.extend(body);
    crc_chunk(ARCHIVE, ANONYMOUS, &payload)
}

fn uuid_list(ids: &[Uuid]) -> Vec<u8> {
    let mut body = i32::try_from(ids.len())
        .expect("fixture count")
        .to_le_bytes()
        .to_vec();
    for id in ids {
        body.extend(id.to_wire());
    }
    anonymous_chunk(ARCHIVE, 0, &body)
}

fn integers_value(value_id: i32, values: &[i32]) -> Vec<u8> {
    let mut body = 2_i32.to_le_bytes().to_vec();
    body.extend(value_id.to_le_bytes());
    body.extend(i32::try_from(values.len()).expect("count").to_le_bytes());
    for value in values {
        body.extend(value.to_le_bytes());
    }
    versioned(0, &body)
}

fn history_record(
    record: Uuid,
    command: Uuid,
    descendants: &[Uuid],
    antecedents: &[Uuid],
    values: &[Vec<u8>],
) -> Vec<u8> {
    let mut values_body = i32::try_from(values.len())
        .expect("fixture count")
        .to_le_bytes()
        .to_vec();
    for value in values {
        values_body.extend(value);
    }
    let mut body = record.to_wire().to_vec();
    body.extend(1_i32.to_le_bytes());
    body.extend(command.to_wire());
    body.extend(uuid_list(descendants));
    body.extend(uuid_list(antecedents));
    body.extend(anonymous_chunk(ARCHIVE, 0, &values_body));
    body.extend(1_i32.to_le_bytes());
    body.push(0);
    let class = class_wrapper(ARCHIVE, HISTORY_CLASS.to_wire(), &versioned(2, &body));
    crc_chunk(ARCHIVE, 0x2000_807b, &class)
}

fn units() -> Vec<u8> {
    let mut body = 100_i32.to_le_bytes().to_vec();
    body.extend(2_i32.to_le_bytes());
    body.extend(0.01_f64.to_le_bytes());
    body.extend(0.1_f64.to_le_bytes());
    body.extend(0.001_f64.to_le_bytes());
    crc_chunk(ARCHIVE, 0x2000_8031, &body)
}

fn decode(objects: &[Vec<u8>], history: &[Vec<u8>]) -> EditableDecodeResult {
    let bytes = minimal_document(
        "50",
        &[
            table(ARCHIVE, 0x1000_0014, &[]),
            table(ARCHIVE, 0x1000_0015, &[units()]),
            table(ARCHIVE, 0x1000_0013, objects),
            crc_table(ARCHIVE, 0x1000_0026, history),
        ],
    );
    EditableDecodeResult::from(
        crate::RhinoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("history document"),
    )
}

fn bodies_of(ir: &CadIr, object: Uuid) -> Vec<BodyId> {
    let key = object.to_string();
    ir.geometry
        .bodies
        .iter()
        .filter(|body| body.id.as_str().contains(&key))
        .map(|body| body.id.clone())
        .collect()
}

fn design_errors(ir: &CadIr) -> Vec<String> {
    cadmpeg_ir::validate::validate_neutral(ir, Vec::new())
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design && finding.severity == Severity::Error)
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn a_document_without_history_states_no_design() {
    let result = decode(&[point_object(id(0x40), [1.0, 2.0, 3.0])], &[]);
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert!(ir.design.scopes.is_empty());
    assert!(ir.design.containers.is_empty());
    assert!(ir.design.features.is_empty());
    let [root] = ir.model.product_definitions.as_slice() else {
        panic!("one root definition");
    };
    assert!(root.is_root());
    assert_eq!(root.bodies, bodies_of(ir, id(0x40)));
}

#[test]
fn history_records_are_native_members_of_one_group_holding_their_descendants() {
    let produced = id(0x40);
    let plain = id(0x41);
    let result = decode(
        &[
            point_object(produced, [1.0, 2.0, 3.0]),
            point_object(plain, [4.0, 5.0, 6.0]),
        ],
        &[history_record(
            id(1),
            id(2),
            &[produced],
            &[plain],
            &[integers_value(9, &[2]), integers_value(100, &[1, 0])],
        )],
    );
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert!(ir.model.features.is_empty());

    let [root] = ir.model.product_definitions.as_slice() else {
        panic!("one root definition");
    };
    assert!(root.is_root());
    // The root lists every body the file holds at its top (§8.1).
    let mut listed = root.bodies.clone();
    listed.sort();
    let mut held = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    held.sort();
    assert_eq!(listed, held);

    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope");
    };
    assert_eq!(scope.definition, root.id);
    let [Container::Unordered {
        id: group,
        kind: UnorderedKind::Group,
        members,
        ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("one unordered group");
    };
    assert_eq!(scope.roots, std::slice::from_ref(group));

    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature");
    };
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("rhino:history:record#00000000-0000-0000-0000-000000000001")
    );
    assert_eq!(feature.suppressed, None);
    assert!(members.contains(&Member::Feature(feature.id.clone())));
    let FeatureOperation::Native {
        kind,
        native_options,
        source_settings,
    } = &feature.definition.operation
    else {
        panic!("a native operation");
    };
    assert_eq!(kind.as_str(), format!("rhino:{}", id(2)));
    assert_eq!(
        source_settings
            .keys()
            .map(|key| key.as_str().to_owned())
            .collect::<Vec<_>>(),
        [
            "rhino:copy_on_replace".to_owned(),
            "rhino:record_type".to_owned(),
            "rhino:record_version".to_owned(),
        ]
    );
    let option = |key: &str| {
        native_options
            .iter()
            .find(|(name, _)| name.as_str() == key)
            .map(|(_, value)| value.clone())
    };
    let integer = |value| {
        Some(NativeOption::Integer(
            cadmpeg_ir::design::dimension::Dimension::Literal(value),
        ))
    };
    // The antecedent no record produces is the plain object.
    assert_eq!(
        selection(native_options, "rhino:antecedents"),
        (
            Anchor::Current,
            vec![(
                plain.to_string(),
                Some(
                    bodies_of(ir, plain)
                        .into_iter()
                        .map(EntityRef::Body)
                        .collect()
                )
            )]
        )
    );
    assert_eq!(option("rhino:value_9.type"), integer(2));
    assert_eq!(
        option("rhino:value_9"),
        Some(NativeOption::List(vec![integer(2).expect("literal")]))
    );
    assert_eq!(
        option("rhino:value_100"),
        Some(NativeOption::List(vec![
            integer(1).expect("literal"),
            integer(0).expect("literal"),
        ]))
    );

    let [current] = scope.current.as_slice() else {
        panic!("one current state");
    };
    assert_eq!(
        current.at,
        Position::After(Member::Feature(feature.id.clone()))
    );
    let produced_bodies = bodies_of(ir, produced);
    assert_eq!(produced_bodies.len(), 1);
    assert_eq!(current.bodies, produced_bodies);
    assert!(bodies_of(ir, plain)
        .iter()
        .all(|body| !current.bodies.contains(body)));
    // No record produces the plain object: its body is unproduced (§5.5).
    assert_eq!(
        scope.unproduced.iter().cloned().collect::<Vec<_>>(),
        bodies_of(ir, plain)
    );

    assert_eq!(design_errors(ir), Vec::<String>::new());
}

fn record(record: u8, descendants: &[u8]) -> HistoryRecord {
    record_with_antecedents(record, descendants, &[])
}

fn record_with_antecedents(record: u8, descendants: &[u8], antecedents: &[u8]) -> HistoryRecord {
    HistoryRecord {
        source_range: usize::from(record)..usize::from(record) + 1,
        id: id(record),
        version: 1,
        command_id: id(0x20),
        descendants: descendants.iter().copied().map(id).collect(),
        antecedents: antecedents.iter().copied().map(id).collect(),
        values: vec![
            HistoryValue {
                id: 3,
                value: Value::Doubles(vec![2.5, f64::NAN]),
            },
            HistoryValue {
                id: 3,
                value: Value::Strings(vec![" ".to_owned()]),
            },
            HistoryValue {
                id: 4,
                value: Value::Booleans(vec![true]),
            },
        ],
        record_type: Some(RecordType::FeatureParameters),
        copy_on_replace: Some(false),
    }
}

fn body(key: u8) -> BodyId {
    BodyId::mint(format!("rhino:object:body#{key}")).expect("body id")
}

/// The design of `records` in a document whose unit is `scale`.
fn design(
    records: &[HistoryRecord],
    objects: &ObjectBodies,
    scale: Option<MillimeterScale>,
) -> Design {
    crate::decode::with_expand_bytes(&[], |expand| {
        project(
            expand.ctx(),
            records,
            objects,
            Source {
                expand,
                archive: ARCHIVE,
                scale,
            },
            ProductDefinitionId::mint("rhino:document:definition#root").expect("root id"),
            &[],
            &CadIr::empty(),
        )
        .expect("projection")
    })
}

fn options(design: &Design, feature: usize) -> &NativeOptions {
    let FeatureOperation::Native { native_options, .. } =
        &design.features[feature].definition.operation
    else {
        panic!("a native operation");
    };
    native_options
}

fn option<'o>(options: &'o NativeOptions, key: &str) -> Option<&'o NativeOption> {
    options
        .iter()
        .find(|(name, _)| name.as_str() == format!("rhino:{key}"))
        .map(|(_, value)| value)
}

/// The options of one record that stores `value` under the value id 7.
fn value_design(value: Value, scale: Option<MillimeterScale>) -> Design {
    let mut record = record(1, &[]);
    record.values = vec![HistoryValue { id: 7, value }];
    design(&[record], &ObjectBodies::new(), scale)
}

fn real(value: f64) -> NativeOption {
    NativeOption::Real(Dimension::Literal(FiniteReal::new(value).expect("finite")))
}

fn integer(value: i64) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(value))
}

fn unset() -> NativeOption {
    NativeOption::List(Vec::new())
}

/// `ON_UNSET_VALUE`, openNURBS `opennurbs_math.h`.
const UNSET: f64 = -1.234_321_012_343_21e308;
const INCHES: f64 = 25.4;
const METRES: f64 = 1000.0;

fn scale(millimetres: f64) -> MillimeterScale {
    crate::test_support::millimeter_scale(millimetres)
}

fn point(value: [f64; 3]) -> Point3 {
    Point3(FiniteVector::new(value).expect("finite point"))
}

fn stated_point(option: Option<&NativeOption>) -> Position3 {
    let Some(NativeOption::Point(point)) = option else {
        panic!("a point: {option:?}");
    };
    point.get()
}

#[test]
fn an_object_two_records_list_is_in_neither_current_state() {
    let objects: ObjectBodies =
        HashMap::from([(id(0x40), vec![body(0x40)]), (id(0x41), vec![body(0x41)])]);
    let records = [record(1, &[0x40, 0x41, 0x41]), record(2, &[0x40])];
    let design = design(&records, &objects, None);
    let bodies = design
        .scope
        .current
        .iter()
        .map(|current| current.bodies.clone())
        .collect::<Vec<_>>();
    assert_eq!(bodies, [vec![body(0x41)], Vec::new()]);
}

/// A pick's native name and its resolved entities.
type PickSummary = (String, Option<Vec<EntityRef>>);

fn selection(options: &NativeOptions, key: &str) -> (Anchor, Vec<PickSummary>) {
    let Some((_, NativeOption::Selection(selection))) =
        options.iter().find(|(name, _)| name.as_str() == key)
    else {
        panic!("selection {key}");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("named picks");
    };
    let picks = picks
        .as_slice()
        .iter()
        .map(|pick| {
            assert_eq!(pick.target, PickTarget::Native { within: None });
            let native = pick.native.as_ref().expect("native name");
            assert_eq!(native.codec.as_str(), "rhino");
            let NativeNameValue::Text(text) = &native.value else {
                panic!("text name");
            };
            (text.as_str().to_owned(), pick.resolved.clone())
        })
        .collect();
    (selection.at.clone(), picks)
}

#[test]
fn antecedents_are_picks_anchored_after_their_producer_or_current() {
    let objects: ObjectBodies = HashMap::from([
        (id(0x40), vec![body(0x40)]),
        (id(0x41), vec![body(0x41)]),
        (id(0x50), vec![body(0x50)]),
    ]);
    let records = [
        record(1, &[0x40]),
        record_with_antecedents(2, &[0x41], &[0x40, 0x50, 0x41, 0x40]),
    ];
    let design = design(&records, &objects, None);
    let producer = design.features[0].id.clone();
    let native_options = options(&design, 1);
    let keys = native_options
        .keys()
        .map(|key| key.as_str().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        [
            "rhino:antecedents".to_owned(),
            format!("rhino:antecedents.{}", id(1)),
            "rhino:value_3".to_owned(),
            "rhino:value_3.type".to_owned(),
            "rhino:value_3_1".to_owned(),
            "rhino:value_3_1.type".to_owned(),
            "rhino:value_4".to_owned(),
            "rhino:value_4.type".to_owned(),
        ]
    );
    assert_eq!(
        selection(native_options, &format!("rhino:antecedents.{}", id(1))),
        (
            Anchor::Pinned(Position::After(Member::Feature(producer))),
            vec![(
                id(0x40).to_string(),
                Some(vec![EntityRef::Body(body(0x40))])
            )],
        )
    );
    let (at, mut picks) = selection(native_options, "rhino:antecedents");
    picks.sort();
    assert_eq!(at, Anchor::Current);
    assert_eq!(
        picks,
        [
            (
                id(0x41).to_string(),
                Some(vec![EntityRef::Body(body(0x41))])
            ),
            (
                id(0x50).to_string(),
                Some(vec![EntityRef::Body(body(0x50))])
            ),
        ]
    );
}

#[test]
fn a_pick_of_an_object_two_records_produce_resolves_to_nothing() {
    let objects: ObjectBodies = HashMap::from([(id(0x40), vec![body(0x40)])]);
    let records = [
        record(1, &[0x40]),
        record(2, &[0x40]),
        record_with_antecedents(3, &[], &[0x40]),
    ];
    let design = design(&records, &objects, None);
    assert_eq!(
        selection(options(&design, 2), "rhino:antecedents"),
        (Anchor::Current, vec![(id(0x40).to_string(), None)])
    );
}

#[test]
fn an_array_is_a_list_of_its_elements_and_its_stored_type() {
    let design = design(&[record(1, &[])], &ObjectBodies::new(), None);
    let options = options(&design, 0);
    assert_eq!(option(options, "value_3.type"), Some(&integer(3)));
    assert_eq!(
        option(options, "value_3"),
        Some(&NativeOption::List(vec![
            real(2.5),
            NativeOption::Text(Dimension::Literal(
                cadmpeg_core::text::NonBlankString::new("NaN".to_owned()).expect("text")
            )),
        ]))
    );
    assert_eq!(option(options, "value_3_1.type"), Some(&integer(8)));
    assert!(matches!(
        option(options, "value_3_1"),
        Some(NativeOption::List(values)) if matches!(values.as_slice(), [NativeOption::Blank(_)])
    ));
    assert_eq!(
        option(options, "value_4"),
        Some(&NativeOption::List(vec![NativeOption::Bool(
            Dimension::Literal(true)
        )]))
    );
    assert!(design.features[0].unstated.is_none());
    assert!(design.losses.is_empty());
}

#[test]
fn an_empty_array_is_an_empty_list() {
    let design = value_design(Value::Uuids(Vec::new()), None);
    assert_eq!(option(options(&design, 0), "value_7"), Some(&unset()));
}

#[test]
fn an_unset_double_is_an_empty_list_element() {
    let design = value_design(Value::Doubles(vec![UNSET, 1.5, -UNSET]), None);
    assert_eq!(
        option(options(&design, 0), "value_7"),
        Some(&NativeOption::List(vec![unset(), real(1.5), unset()]))
    );
}

#[test]
fn points_are_in_millimetres_and_an_unset_point_is_no_position() {
    for unit in [INCHES, METRES] {
        let design = value_design(
            Value::Points(vec![point([1.0, 2.0, -3.0]), point([UNSET; 3])]),
            Some(scale(unit)),
        );
        let options = options(&design, 0);
        let Some(NativeOption::List(values)) = option(options, "value_7") else {
            panic!("a list");
        };
        assert_eq!(values.len(), 2);
        assert_eq!(
            stated_point(values.first()),
            Position3::new(unit, 2.0 * unit, -3.0 * unit)
        );
        assert_eq!(values[1], unset());
        assert_eq!(option(options, "value_7.file_units"), None);
    }
}

#[test]
fn points_with_no_unit_are_stated_in_file_units_only() {
    let design = value_design(Value::Points(vec![point([1.0, 2.0, 3.0])]), None);
    let options = options(&design, 0);
    assert_eq!(option(options, "value_7"), None);
    assert_eq!(
        option(options, "value_7.file_units"),
        Some(&NativeOption::List(vec![NativeOption::List(vec![
            real(1.0),
            real(2.0),
            real(3.0)
        ])]))
    );
}

#[test]
fn a_transform_maps_millimetres() {
    // The quarter turn about z and the translation (1, 2, 3) in file units.
    let rigid = [
        0.0, -1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 2.0, 0.0, 0.0, 1.0, 3.0, 0.0, 0.0, 0.0, 1.0,
    ];
    // A uniform scale by two has no frame.
    let scaled = [
        2.0, 0.0, 0.0, 1.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    for unit in [INCHES, METRES] {
        let design = value_design(
            Value::Transforms(
                [rigid, scaled, [UNSET; 16]]
                    .map(|value| Xform(FiniteVector::new(value).expect("finite")))
                    .to_vec(),
            ),
            Some(scale(unit)),
        );
        let Some(NativeOption::List(values)) = option(options(&design, 0), "value_7") else {
            panic!("a list");
        };
        let NativeOption::Frame(frame) = &values[0] else {
            panic!("a frame");
        };
        assert_eq!(
            frame.origin.get(),
            Position3::new(unit, 2.0 * unit, 3.0 * unit)
        );
        let NativeOption::List(entries) = &values[1] else {
            panic!("sixteen entries");
        };
        assert_eq!(entries.len(), 16);
        assert_eq!(entries[0], real(2.0));
        assert_eq!(entries[3], real(unit));
        assert_eq!(values[2], unset());
    }
}

fn object_reference(object: Uuid, value: Point3) -> ObjectReference {
    ObjectReference {
        object_id: object,
        component: [2, 17],
        geometry_type: 4,
        point: value,
        evaluation: EvaluationParameter {
            parameter_type: 1,
            component: [2, 17],
            parameters: [0.25, UNSET, UNSET, UNSET],
            intervals: [Some([0.0, 1.0]), Some([UNSET, UNSET]), None],
        },
        instance_path: vec![InstanceReference {
            reference_id: id(0x61),
            transform: Xform(
                FiniteVector::new([
                    1.0, 0.0, 0.0, 4.0, 0.0, 1.0, 0.0, 5.0, 0.0, 0.0, 1.0, 6.0, 0.0, 0.0, 0.0, 1.0,
                ])
                .expect("finite"),
            ),
            definition_id: id(0x62),
            geometry_index: 1,
            evaluation: None,
        }],
        osnap_mode: None,
    }
}

#[test]
fn an_object_reference_states_each_field_under_its_key() {
    let design = value_design(
        Value::ObjectReferences(vec![object_reference(id(0x50), point([1.0, 2.0, 3.0]))]),
        Some(scale(INCHES)),
    );
    let options = options(&design, 0);
    let keys = options
        .keys()
        .map(|key| key.as_str().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        [
            "rhino:value_7.0.component_index",
            "rhino:value_7.0.component_type",
            "rhino:value_7.0.evaluation.component_index",
            "rhino:value_7.0.evaluation.component_type",
            "rhino:value_7.0.evaluation.interval.0.end",
            "rhino:value_7.0.evaluation.interval.0.start",
            "rhino:value_7.0.evaluation.parameter.0",
            "rhino:value_7.0.evaluation.type",
            "rhino:value_7.0.geometry_type",
            "rhino:value_7.0.object",
            "rhino:value_7.0.path.0.definition_id",
            "rhino:value_7.0.path.0.geometry_index",
            "rhino:value_7.0.path.0.reference_id",
            "rhino:value_7.0.path.0.transform",
            "rhino:value_7.0.path.count",
            "rhino:value_7.0.point",
            "rhino:value_7.count",
            "rhino:value_7.type",
        ]
    );
    assert_eq!(
        stated_point(option(options, "value_7.0.point")),
        Position3::new(25.4, 50.8, 3.0 * 25.4)
    );
    let Some(NativeOption::Frame(frame)) = option(options, "value_7.0.path.0.transform") else {
        panic!("a frame");
    };
    assert_eq!(
        frame.origin.get(),
        Position3::new(4.0 * 25.4, 5.0 * 25.4, 6.0 * 25.4)
    );
    assert_eq!(
        option(options, "value_7.0.component_index"),
        Some(&integer(17))
    );
    assert_eq!(
        option(options, "value_7.0.evaluation.parameter.0"),
        Some(&real(0.25))
    );
}

#[test]
fn an_unset_point_and_a_nil_object_state_no_key() {
    let design = value_design(
        Value::ObjectReferences(vec![object_reference(Uuid::nil(), point([UNSET; 3]))]),
        Some(scale(INCHES)),
    );
    let options = options(&design, 0);
    assert_eq!(option(options, "value_7.0.object"), None);
    assert_eq!(option(options, "value_7.0.point"), None);
    assert_eq!(option(options, "value_7.0.point.file_units"), None);
    assert!(option(options, "value_7.0.geometry_type").is_some());
}

#[test]
fn a_value_picks_the_state_after_the_record_that_produces_its_object() {
    let objects: ObjectBodies = HashMap::from([(id(0x40), vec![body(0x40)])]);
    let mut consumer = record(2, &[]);
    consumer.values = vec![HistoryValue {
        id: 7,
        value: Value::ObjectReferences(
            [0x40, 0x50]
                .map(|object| object_reference(id(object), point([0.0; 3])))
                .to_vec(),
        ),
    }];
    let records = [record(1, &[0x40]), consumer];
    let design = design(&records, &objects, None);
    let producer = design.features[0].id.clone();
    assert_eq!(
        selection(options(&design, 1), "rhino:value_7.0.object"),
        (
            Anchor::Pinned(Position::After(Member::Feature(producer))),
            vec![(
                id(0x40).to_string(),
                Some(vec![EntityRef::Body(body(0x40))])
            )],
        )
    );
    assert_eq!(
        selection(options(&design, 1), "rhino:value_7.1.object"),
        (Anchor::Current, vec![(id(0x50).to_string(), None)])
    );
}

#[test]
fn a_chain_with_disagreeing_counts_marks_the_feature_unstated() {
    let design = value_design(
        Value::SubdEdgeChains(vec![SubdEdgeChain {
            subd_id: id(0x50),
            edges: None,
        }]),
        None,
    );
    assert!(design.features[0].unstated.is_some());
    assert_eq!(option(options(&design, 0), "value_7.0.edge.count"), None);
}

#[test]
fn an_opaque_value_states_its_type_and_marks_the_feature_unstated() {
    let design = value_design(Value::Opaque { type_code: 12 }, None);
    assert_eq!(
        option(options(&design, 0), "value_7.type"),
        Some(&integer(12))
    );
    assert!(design.features[0].unstated.is_some());
    assert_eq!(
        design.losses[0].code,
        crate::loss::RhinoLossCode::HistoryValueNotTransferred.kind()
    );
}

/// The design of one record that embeds one object of `class`.
fn embedded(class: [u8; 16], payload: &[u8], scale: Option<MillimeterScale>) -> Design {
    let mut record = record(1, &[]);
    record.values = vec![HistoryValue {
        id: 7,
        value: Value::Geometries(vec![super::super::EmbeddedGeometry {
            class_id: Uuid::from_wire(class),
            class_data_range: 0..payload.len(),
        }]),
    }];
    crate::decode::with_expand_bytes(payload, |expand| {
        project(
            expand.ctx(),
            &[record],
            &ObjectBodies::new(),
            Source {
                expand,
                archive: ARCHIVE,
                scale,
            },
            ProductDefinitionId::mint("rhino:document:definition#root").expect("root id"),
            &[],
            &CadIr::empty(),
        )
        .expect("projection")
    })
}

#[test]
fn embedded_points_and_curves_are_stated_in_millimetres() {
    let point = embedded(
        POINT_CLASS,
        &point_payload([1.0, 2.0, 3.0]),
        Some(scale(INCHES)),
    );
    assert_eq!(
        stated_point(option(options(&point, 0), "value_7.0.point")),
        Position3::new(25.4, 50.8, 3.0 * 25.4)
    );
    assert!(point.features[0].unstated.is_none());
    assert!(point.losses.is_empty());

    let line = embedded(
        crate::test_support::test_archive::LINE_CLASS,
        &crate::test_support::test_archive::line_payload(
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [0.0, 1.0],
        ),
        Some(scale(METRES)),
    );
    let line = options(&line, 0);
    assert_eq!(option(line, "value_7.0.degree"), Some(&integer(1)));
    let Some(NativeOption::List(poles)) = option(line, "value_7.0.control_points") else {
        panic!("control points");
    };
    assert_eq!(poles.len(), 2);
    assert_eq!(stated_point(poles.last()), Position3::new(2000.0, 0.0, 0.0));
}

#[test]
fn embedded_geometry_that_is_not_stated_marks_its_feature_with_its_loss() {
    use crate::loss::RhinoLossCode::{
        HistoryEmbeddedGeometryDropped, HistoryGeometryNotTransferred,
    };
    for (class, payload, scale, code) in [
        (
            crate::brep::ON_BREP.to_wire(),
            Vec::new(),
            Some(scale(1.0)),
            HistoryGeometryNotTransferred,
        ),
        (
            POINT_CLASS,
            point_payload([1.0, 2.0, 3.0]),
            None,
            HistoryGeometryNotTransferred,
        ),
        (
            POINT_CLASS,
            vec![0x10],
            Some(scale(1.0)),
            HistoryEmbeddedGeometryDropped,
        ),
    ] {
        let design = embedded(class, &payload, scale);
        assert!(design.features[0].unstated.is_some());
        assert_eq!(
            design
                .losses
                .iter()
                .map(|loss| &loss.code)
                .collect::<Vec<_>>(),
            [&code.kind()]
        );
        assert_eq!(
            option(options(&design, 0), "value_7.0.class"),
            Some(&NativeOption::Text(Dimension::Literal(
                cadmpeg_core::text::NonBlankString::new(Uuid::from_wire(class).to_string())
                    .expect("class")
            )))
        );
    }
}

#[test]
fn a_null_embedded_geometry_states_no_key_and_loses_nothing() {
    let design = embedded([0; 16], &[], Some(scale(1.0)));
    assert_eq!(
        option(options(&design, 0), "value_7.count"),
        Some(&integer(1))
    );
    assert_eq!(option(options(&design, 0), "value_7.0.class"), None);
    assert!(design.features[0].unstated.is_none());
    assert!(design.losses.is_empty());
}

#[test]
fn a_record_of_a_low_minor_states_no_setting_the_file_does_not_store() {
    let mut record = record(1, &[]);
    record.record_type = None;
    record.copy_on_replace = None;
    let design = design(&[record], &ObjectBodies::new(), None);
    let FeatureOperation::Native {
        source_settings, ..
    } = &design.features[0].definition.operation
    else {
        panic!("a native operation");
    };
    assert_eq!(
        source_settings
            .keys()
            .map(|key| key.as_str().to_owned())
            .collect::<Vec<_>>(),
        ["rhino:record_version"]
    );
}

/// The major-1 layouts of `rhino_3dm.md` §7.1.
#[test]
fn a_polyedge_states_each_segment_field_the_minor_stores() {
    let mut reference = id(9).to_wire().to_vec();
    for value in [2_i32, 17, 4] {
        reference.extend(value.to_le_bytes());
    }
    for value in [1.0_f64, 2.0, 3.0] {
        reference.extend(value.to_le_bytes());
    }
    for value in [0_i32, 2, 17] {
        reference.extend(value.to_le_bytes());
    }
    for value in [0.0_f64, 1.0, 2.0, 3.0] {
        reference.extend(value.to_le_bytes());
    }
    reference.extend(0_i32.to_le_bytes());
    let reference = versioned(0, &reference);

    for minor in [0, 1] {
        let mut proxy = reference.clone();
        proxy.push(1);
        for value in [10.0_f64, 20.0, 12.0, 18.0, 0.0, 1.0] {
            proxy.extend(value.to_le_bytes());
        }
        if minor >= 1 {
            for value in [2.0_f64, 6.0, 3.0, 5.0] {
                proxy.extend(value.to_le_bytes());
            }
        }
        let mut edge = 1_i32.to_le_bytes().to_vec();
        edge.extend(versioned(minor, &proxy));
        edge.extend(2_i32.to_le_bytes());
        for value in [0.0_f64, 1.0] {
            edge.extend(value.to_le_bytes());
        }
        edge.extend(3_i32.to_le_bytes());
        let bytes = versioned(0, &edge);
        let (edge, next) = super::super::poly_edge(&bytes, 0, bytes.len(), ARCHIVE)
            .expect("source-shaped history polyedge");
        assert_eq!(next, bytes.len());
        let design = value_design(Value::PolyEdges(vec![edge]), None);
        let options = options(&design, 0);
        for (key, value) in [
            ("parameters", NativeOption::List(vec![real(0.0), real(1.0)])),
            ("evaluation_mode", integer(3)),
            ("segment.count", integer(1)),
            (
                "segment.0.reversed",
                NativeOption::Bool(Dimension::Literal(true)),
            ),
            ("segment.0.curve.component_type", integer(2)),
            ("segment.0.curve.component_index", integer(17)),
            ("segment.0.domain.start", real(10.0)),
            ("segment.0.domain.end", real(20.0)),
            ("segment.0.sub_domain.start", real(12.0)),
            ("segment.0.sub_domain.end", real(18.0)),
            ("segment.0.proxy_domain.start", real(0.0)),
            ("segment.0.proxy_domain.end", real(1.0)),
        ] {
            assert_eq!(
                option(options, &format!("value_7.0.{key}")),
                Some(&value),
                "{key}"
            );
        }
        assert_eq!(
            selection(options, "rhino:value_7.0.segment.0.curve.object").1,
            [(id(9).to_string(), None)]
        );
        for (key, value) in [
            ("edge_domain.start", 2.0),
            ("edge_domain.end", 6.0),
            ("trim_domain.start", 3.0),
            ("trim_domain.end", 5.0),
        ] {
            assert_eq!(
                option(options, &format!("value_7.0.segment.0.{key}")).cloned(),
                (minor >= 1).then(|| real(value)),
                "{key}"
            );
        }
        assert_eq!(
            option(options, "value_7.0.segment.0.curve.osnap_mode"),
            None
        );
    }
}

fn list<const N: usize>(values: [NativeOption; N]) -> NativeOption {
    NativeOption::List(Vec::from(values))
}

fn reals<const N: usize>(values: [f64; N]) -> NativeOption {
    list(values.map(real))
}

fn position(x: f64, y: f64, z: f64) -> NativeOption {
    let [x, y, z] = [x, y, z].map(|value| FiniteReal::new(value).expect("finite"));
    NativeOption::Point(cadmpeg_ir::features::geometry::FinitePoint3::from_coordinates(x, y, z))
}

fn direction(x: f64, y: f64, z: f64) -> NativeOption {
    NativeOption::Vector(
        cadmpeg_ir::features::geometry::FiniteVector3::new(cadmpeg_ir::math::Vector3::new(x, y, z))
            .expect("finite"),
    )
}

fn weighted(point: NativeOption, weight: f64) -> NativeOption {
    list([point, real(weight)])
}

fn text(value: &str) -> NativeOption {
    crate::test_support::text_option(value)
}

fn boolean(value: bool) -> NativeOption {
    NativeOption::Bool(Dimension::Literal(value))
}

/// The keys of a NURBS curve of degree one under `prefix`.
fn line_keys(
    prefix: &str,
    knots: NativeOption,
    control_points: NativeOption,
) -> Vec<(String, NativeOption)> {
    vec![
        (format!("{prefix}form"), text("nurbs")),
        (format!("{prefix}degree"), integer(1)),
        (format!("{prefix}knots"), knots),
        (format!("{prefix}periodic"), boolean(false)),
        (format!("{prefix}control_points"), control_points),
    ]
}

/// The payload of a rational NURBS curve of degree one, whose poles the file
/// stores multiplied by their weights.
fn rational_curve_payload() -> Vec<u8> {
    let mut payload = vec![0x10];
    for value in [3_i32, 1, 2, 2, 0, 0] {
        payload.extend(value.to_le_bytes());
    }
    payload.extend([0; 48]);
    payload.extend(2_i32.to_le_bytes());
    for value in [3.0_f64, 5.0] {
        payload.extend(value.to_le_bytes());
    }
    payload.extend(2_i32.to_le_bytes());
    for value in [1.0_f64, 2.0, 3.0, 1.0, 4.0, 2.0, 6.0, 2.0] {
        payload.extend(value.to_le_bytes());
    }
    payload
}

/// A curve on a surface of `support`, with a parameter curve from (0, 0) to
/// (1, 1) and a model curve.
fn curve_on_surface_payload(support: [u8; 16], payload: &[u8]) -> Vec<u8> {
    use crate::test_support::test_archive as archive;
    let mut parameter_curve =
        archive::polyline_payload(&[[0.0, 0.0, 0.0], [1.0, 1.0, 0.0]], &[0.0, 1.0]);
    let end = parameter_curve.len();
    parameter_curve[end - 4..].copy_from_slice(&2_i32.to_le_bytes());
    let mut bytes = archive::class_wrapper(archive::POLYLINE_CLASS, &parameter_curve);
    bytes.extend(1_i32.to_le_bytes());
    bytes.extend(archive::class_wrapper(
        archive::LINE_CLASS,
        &archive::line_payload([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 1.0]),
    ));
    bytes.extend(archive::class_wrapper(support, payload));
    bytes
}

/// The keys of `surfaces::tests::plane_payload` in a file whose unit is ten
/// millimetres.
fn plane_keys(prefix: &str) -> Vec<(String, NativeOption)> {
    let length = crate::test_support::length_option;
    [
        ("form", text("plane")),
        ("origin", position(10.0, 20.0, 30.0)),
        ("normal", direction(0.0, 0.0, 1.0)),
        ("reference", direction(1.0, 0.0, 0.0)),
        ("u_domain.start", real(0.0)),
        ("u_domain.end", real(1.0)),
        ("u_extent.start", length(40.0)),
        ("u_extent.end", length(50.0)),
        ("v_domain.start", real(2.0)),
        ("v_domain.end", real(3.0)),
        ("v_extent.start", length(60.0)),
        ("v_extent.end", length(70.0)),
    ]
    .map(|(key, value)| (format!("{prefix}{key}"), value))
    .to_vec()
}

fn surface_keys(control_points: (&str, NativeOption)) -> Vec<(String, NativeOption)> {
    [
        ("form", text("nurbs")),
        ("u_degree", integer(1)),
        ("u_knots", reals([10.0, 11.0])),
        ("u_periodic", boolean(false)),
        ("v_degree", integer(1)),
        ("v_knots", reals([20.0, 21.0])),
        ("v_periodic", boolean(false)),
        control_points,
    ]
    .map(|(key, value)| (key.to_owned(), value))
    .to_vec()
}

#[test]
fn each_embedded_form_states_its_keys() {
    use crate::surfaces::tests as surfaces;
    use crate::test_support::test_archive as archive;
    use crate::test_support::test_dump as dump;

    let plane = surfaces::plane_payload(0x11, false, false);
    let plane_class = crate::surfaces::PLANE_SURFACE.to_wire();
    let surface_class = crate::surfaces::NURBS_SURFACE.to_wire();
    let owned = |keys: Vec<(&str, NativeOption)>| {
        keys.into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect::<Vec<_>>()
    };
    let on_x = |from: f64, to: f64| list([position(from, 0.0, 0.0), position(to, 0.0, 0.0)]);
    for (form, class, payload, keys) in [
        (
            "point",
            POINT_CLASS,
            point_payload([1.0, 2.0, 3.0]),
            owned(vec![
                ("form", text("point")),
                ("point", position(10.0, 20.0, 30.0)),
            ]),
        ),
        (
            "point cloud",
            archive::POINT_CLOUD_CLASS,
            archive::point_cloud_payload(&[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]),
            owned(vec![
                ("form", text("point_cloud")),
                (
                    "points",
                    list([position(10.0, 20.0, 30.0), position(40.0, 50.0, 60.0)]),
                ),
            ]),
        ),
        (
            "curve",
            dump::NURBS_CURVE_CLASS,
            dump::nurbs_curve_payload([[0.0; 3], [1.0, 0.0, 0.0]]),
            line_keys("", reals([0.0, 1.0]), on_x(0.0, 10.0)),
        ),
        (
            "rational curve",
            dump::NURBS_CURVE_CLASS,
            rational_curve_payload(),
            owned(vec![
                ("form", text("nurbs")),
                ("degree", integer(1)),
                ("knots", reals([3.0, 5.0])),
                ("periodic", boolean(false)),
                (
                    "weighted_control_points",
                    list([
                        weighted(position(10.0, 20.0, 30.0), 1.0),
                        weighted(position(20.0, 10.0, 30.0), 2.0),
                    ]),
                ),
            ]),
        ),
        (
            "circle",
            dump::ARC_CURVE_CLASS,
            dump::circle_payload(),
            owned(vec![
                ("form", text("circle")),
                ("center", position(0.0, 0.0, 0.0)),
                ("axis", direction(0.0, 0.0, 1.0)),
                ("reference", direction(1.0, 0.0, 0.0)),
                ("radius", crate::test_support::length_option(10.0)),
            ]),
        ),
        (
            "compound",
            archive::POLYCURVE_CLASS,
            archive::polycurve_payload(
                &[3.0, 4.0, 6.0],
                &[
                    (
                        archive::LINE_CLASS,
                        archive::line_payload([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0]),
                    ),
                    (
                        archive::LINE_CLASS,
                        archive::line_payload([1.0, 0.0, 0.0], [3.0, 0.0, 0.0], [7.0, 9.0]),
                    ),
                ],
            ),
            [
                owned(vec![
                    ("form", text("compound")),
                    ("piece.count", integer(2)),
                    ("piece.0.start_parameter", real(3.0)),
                    ("piece.1.start_parameter", real(4.0)),
                    ("end_parameter", real(6.0)),
                ]),
                line_keys("piece.0.", reals([0.0, 1.0]), on_x(0.0, 10.0)),
                line_keys("piece.1.", reals([7.0, 9.0]), on_x(10.0, 30.0)),
            ]
            .concat(),
        ),
        ("plane", plane_class, plane.clone(), plane_keys("")),
        (
            "surface",
            surface_class,
            surfaces::surface_payload(2, 2, 2, 2, false, &[10.0, 11.0], &[20.0, 21.0]),
            surface_keys((
                "control_points",
                list([
                    list([position(0.0, 0.0, 0.0), position(0.0, 10.0, 0.0)]),
                    list([position(10.0, 0.0, 0.0), position(10.0, 10.0, 0.0)]),
                ]),
            )),
        ),
        (
            "rational surface",
            surface_class,
            surfaces::surface_payload(2, 2, 2, 2, true, &[10.0, 11.0], &[20.0, 21.0]),
            surface_keys((
                "weighted_control_points",
                list([
                    list([
                        weighted(position(0.0, 0.0, 0.0), 1.0),
                        weighted(position(0.0, 5.0, 0.0), 2.0),
                    ]),
                    list([
                        weighted(position(5.0, 0.0, 0.0), 2.0),
                        weighted(position(10.0 / 3.0, 10.0 / 3.0, 0.0), 3.0),
                    ]),
                ]),
            )),
        ),
        (
            "curve on surface",
            crate::curve_on_surface::CLASS.to_wire(),
            curve_on_surface_payload(plane_class, &plane),
            [
                owned(vec![("form", text("curve_on_surface"))]),
                line_keys(
                    "parameter_curve.",
                    reals([0.0, 1.0]),
                    list([reals([0.0, 0.0]), reals([1.0, 1.0])]),
                ),
                line_keys("model_curve.", reals([0.0, 1.0]), on_x(0.0, 20.0)),
                plane_keys("support_surface."),
            ]
            .concat(),
        ),
    ] {
        let design = embedded(class, &payload, Some(scale(10.0)));
        assert!(design.features[0].unstated.is_none(), "{form}");
        assert!(design.losses.is_empty(), "{form}");
        let mut stated = options(&design, 0)
            .iter()
            .filter_map(|(key, value)| {
                Some((
                    key.as_str().strip_prefix("rhino:value_7.0.")?.to_owned(),
                    value.clone(),
                ))
            })
            .collect::<HashMap<_, _>>();
        assert_eq!(
            stated.remove("class"),
            Some(text(&Uuid::from_wire(class).to_string())),
            "{form}"
        );
        assert_eq!(stated, HashMap::from_iter(keys), "{form}");
    }
}

#[test]
fn an_embedded_geometry_stated_in_part_marks_its_feature_and_charges_a_loss() {
    use crate::surfaces::tests as surfaces;
    use crate::test_support::test_archive as archive;

    let cloud = |minor: u8, normals: i32, colors: i32, values: i32| {
        let mut payload = archive::point_cloud_payload(&[[1.0, 2.0, 3.0]]);
        payload[0] = 0x10 | minor;
        payload.extend(normals.to_le_bytes());
        if normals == 1 {
            payload.extend([0.0_f64, 0.0, 1.0].into_iter().flat_map(f64::to_le_bytes));
        }
        payload.extend(colors.to_le_bytes());
        if colors == 1 {
            payload.extend([1, 2, 3, 0]);
        }
        payload.extend(values.to_le_bytes());
        if values == 1 {
            payload.extend(2.5_f64.to_le_bytes());
        }
        payload
    };
    let clipping_class = crate::surfaces::CLIPPING_PLANE_SURFACE.to_wire();
    let clipping = surfaces::clipping_plane_payload(true);
    for (name, class, payload, key, whole) in [
        (
            "no channel",
            archive::POINT_CLOUD_CLASS,
            cloud(2, 0, 0, 0),
            "points",
            true,
        ),
        (
            "normals",
            archive::POINT_CLOUD_CLASS,
            cloud(1, 1, 0, 0),
            "points",
            false,
        ),
        (
            "colors",
            archive::POINT_CLOUD_CLASS,
            cloud(1, 0, 1, 0),
            "points",
            false,
        ),
        (
            "values",
            archive::POINT_CLOUD_CLASS,
            cloud(2, 0, 0, 1),
            "points",
            false,
        ),
        (
            "clipping plane",
            clipping_class,
            clipping.clone(),
            "u_extent.end",
            false,
        ),
        (
            "curve on a clipping plane",
            crate::curve_on_surface::CLASS.to_wire(),
            curve_on_surface_payload(clipping_class, &clipping),
            "support_surface.u_extent.end",
            false,
        ),
        (
            "surface of revolution",
            crate::test_support::test_dump::REV_SURFACE_CLASS,
            surfaces::valid_revolution_payload(0x20),
            "u_knots",
            false,
        ),
        (
            "sum surface",
            crate::surfaces::SUM_SURFACE.to_wire(),
            surfaces::valid_sum_payload(),
            "u_knots",
            false,
        ),
    ] {
        let design = embedded(class, &payload, Some(scale(10.0)));
        assert!(
            option(options(&design, 0), &format!("value_7.0.{key}")).is_some(),
            "{name}"
        );
        assert_eq!(design.features[0].unstated.is_none(), whole, "{name}");
        let losses = design.losses.iter().map(|loss| &loss.code);
        let charged = crate::loss::RhinoLossCode::HistoryGeometryNotTransferred.kind();
        assert_eq!(
            losses.collect::<Vec<_>>(),
            (!whole).then_some(&charged).into_iter().collect::<Vec<_>>(),
            "{name}"
        );
    }
}
