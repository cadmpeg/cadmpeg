// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::bytes::push_lp_utf16;
use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::FitZone;
use cadmpeg_ir::design::parameter::{Deviations, Tolerance as DimensionTolerance};
use cadmpeg_ir::pmi::{
    DimensionModifier, GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiTarget,
};

use super::names::HOLE_NAME;
use super::names::{AttributeName, BodyNames, EntityKind, NameFamily};
use super::records::{
    frame_row, Record, RowDatums, Segment, ATTACHMENT, BODY, DATUM_DEFINITION, DATUM_FEATURE,
    DATUM_FRAME, DATUM_OWNER, DIAMETER_LAYOUT, DIAMETER_OWNER, EDGE_ITEM, FACE_SELECTOR,
    FEATURE_FACE_SELECTOR, FRAME_OWNER, FRAME_ROW, GEOMETRY, GEOMETRY_LINK, HOLE_NOTE_OWNER,
    HOLE_VALUE, INTENT, NAMING_TABLE, PARAMETER, PLANE, SIZE_RELATION, STYLE, TOLERANCE_FEATURE,
    VALUE,
};
use super::{fit, losses, project_segment, Label, NeedsParameter, Outcome, Selections};
use crate::loss::InventorLossCode;
use crate::test_support::reference_list::push_reference_list;
use crate::test_support::test_fixtures::{push_i32, push_u16, push_u32};

mod frame_rows;
mod frames_and_leaders;
mod recess_notes;
mod targets;
mod thread_notes;

const VALUE_TOLERANCE: f64 = 1.0e-12;
const FACE: &str = "inventor:brep:entity#10";
const OTHER_FACE: &str = "inventor:brep:entity#11";

const PLANE_AT: u32 = 1;
const LAYOUT_AT: u32 = 2;
const VALUE_AT: u32 = 3;
const INTENT_AT: u32 = 4;
const STYLE_AT: u32 = 5;
const SECOND_STYLE_AT: u32 = 6;
const NOMINAL_AT: u32 = 7;
const REFERENCE_AT: u32 = 8;
const OWNER_AT: u32 = 9;
const RELATION_AT: u32 = 10;
const ITEM_AT: u32 = 11;
const LINK_AT: u32 = 12;
const GEOMETRY_AT: u32 = 13;
const SELECTOR_AT: u32 = 14;
const TABLE_AT: u32 = 15;
const BODY_AT: u32 = 16;
const NAME_AT: u32 = 17;
const SECOND_SELECTOR_AT: u32 = 18;
const SECOND_NAME_AT: u32 = 19;
const KEY: u32 = 100;
const SECOND_KEY: u32 = 101;

const fn qref(ordinal: u32) -> u32 {
    0x8000_0000 | (ordinal + 1)
}

fn state_header(source: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "u32:3 u16:0x1234 u32:0 u32:0x200 u32:0");
    push_u32(&mut bytes, source);
    bytes
}

fn content_header(source: u32) -> Vec<u8> {
    let mut bytes = state_header(source);
    push_i32(&mut bytes, -1);
    push_i32(&mut bytes, -1);
    bytes
}

fn annotation_header(source: u32) -> Vec<u8> {
    let mut bytes = state_header(source);
    push_i32(&mut bytes, -1);
    bytes
}

fn diameter_owner(references: [u32; 5]) -> Vec<u8> {
    let mut bytes = annotation_header(900);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, qref(PLANE_AT));
    push_u32(&mut bytes, 1);
    for reference in references {
        push_u32(&mut bytes, reference);
    }
    bytes
}

fn value_record(measure: u32, tolerance: u32, display: u32, upper: f64, lower: f64) -> Vec<u8> {
    let mut bytes = content_header(902);
    for word in [0, 0, 0, measure, tolerance, 0, 0, 0, 0, 0, 0, display, 0, 0] {
        push_u32(&mut bytes, word);
    }
    bytes.extend(upper.to_le_bytes());
    bytes.extend(lower.to_le_bytes());
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    push_lp_utf16(&mut bytes, "");
    push_lp_utf16(&mut bytes, "");
    bytes.extend([0; 76]);
    push_u32(&mut bytes, qref(NOMINAL_AT));
    push_u32(&mut bytes, qref(REFERENCE_AT));
    bytes
}

fn relation(intent: u32, items: &[u32]) -> Vec<u8> {
    let mut bytes = annotation_header(903);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, qref(intent));
    for item in items {
        push_u32(&mut bytes, qref(*item));
    }
    bytes
}

fn geometry_link() -> Vec<u8> {
    let mut bytes = annotation_header(904);
    push_u32(&mut bytes, qref(GEOMETRY_AT));
    push_u32(&mut bytes, qref(PLANE_AT));
    push_u32(&mut bytes, qref(ITEM_AT));
    bytes
}

fn face_selector(source: u32, state: i32, key: u32) -> Vec<u8> {
    bounded_face_selector(source, state, key, &[55])
}

fn bounded_face_selector(source: u32, state: i32, key: u32, entities: &[u32]) -> Vec<u8> {
    let mut bytes = state_header(source);
    push_i32(&mut bytes, state);
    bytes.push(1);
    bytes.push(5);
    push_u32(&mut bytes, qref(BODY_AT));
    push_fields(
        &mut bytes,
        "u32:77 u32:0 u32:77 u16:8 u16:0x3000 u32:1 u16:1 u16:0 u32:210 u16:8 u16:0x3000 \
             u32:0",
    );
    bytes.push(0);
    push_u32(&mut bytes, qref(TABLE_AT));
    push_u32(&mut bytes, key);
    push_u32(
        &mut bytes,
        u32::try_from(entities.len()).expect("entity count"),
    );
    for entity in entities {
        push_u32(&mut bytes, qref(TABLE_AT));
        push_u32(&mut bytes, *entity);
    }
    push_u32(&mut bytes, qref(GEOMETRY_AT));
    bytes
}

fn naming_table_record(entries: &[(u32, u32)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "u32:0 u16:0x1e u32:0 u32:999");
    push_u32(
        &mut bytes,
        u32::try_from(entries.len()).expect("entry count"),
    );
    for (id, ordinal) in entries {
        push_u32(&mut bytes, *id);
        push_u32(&mut bytes, qref(*ordinal));
    }
    bytes
}

fn name_prefix(form: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0);
    push_u16(&mut bytes, 0x1234);
    push_u32(&mut bytes, form);
    push_fields(&mut bytes, "u32:0x30000002 00*24 u32:0xb4 u32:0");
    bytes
}

fn generated_name_record(pairs: &[(u32, i32)], tail: &[u8]) -> Vec<u8> {
    let mut bytes = name_prefix(5);
    push_u16(&mut bytes, 2);
    push_u16(&mut bytes, 0x3000);
    push_u32(&mut bytes, u32::try_from(pairs.len()).expect("pair count"));
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 0x1000_0000);
    for (source, value) in pairs {
        push_u32(&mut bytes, *source);
        push_i32(&mut bytes, *value);
    }
    bytes.extend(tail);
    bytes
}

fn hole_name(pairs: &[(u32, i32)], first: u32, role: u16) -> Vec<u8> {
    let mut tail = Vec::new();
    push_u32(&mut tail, 0);
    push_u32(&mut tail, first);
    push_u16(&mut tail, role);
    generated_name_record(pairs, &tail)
}

#[derive(Default)]
struct Fixture {
    records: Vec<(u32, [u8; 16], Vec<u8>)>,
    parameters: HashMap<u32, f64>,
}

impl Fixture {
    fn put(&mut self, ordinal: u32, type_id: [u8; 16], payload: Vec<u8>) -> &mut Self {
        self.records.retain(|(existing, ..)| *existing != ordinal);
        self.records.push((ordinal, type_id, payload));
        self
    }

    fn dimension(tolerance: u32, display: u32, upper: f64, lower: f64) -> Self {
        let mut fixture = Self::default();
        fixture
            .put(PLANE_AT, PLANE, Vec::new())
            .put(LAYOUT_AT, DIAMETER_LAYOUT, Vec::new())
            .put(
                VALUE_AT,
                VALUE,
                value_record(1, tolerance, display, upper, lower),
            )
            .put(INTENT_AT, INTENT, Vec::new())
            .put(STYLE_AT, STYLE, Vec::new())
            .put(SECOND_STYLE_AT, STYLE, Vec::new())
            .put(NOMINAL_AT, PARAMETER, Vec::new())
            .put(REFERENCE_AT, PARAMETER, Vec::new())
            .put(
                OWNER_AT,
                DIAMETER_OWNER,
                diameter_owner([
                    qref(LAYOUT_AT),
                    qref(VALUE_AT),
                    qref(INTENT_AT),
                    qref(STYLE_AT),
                    qref(SECOND_STYLE_AT),
                ]),
            )
            .put(RELATION_AT, SIZE_RELATION, relation(INTENT_AT, &[ITEM_AT]))
            .put(ITEM_AT, EDGE_ITEM, Vec::new())
            .put(LINK_AT, GEOMETRY_LINK, geometry_link())
            .put(GEOMETRY_AT, GEOMETRY, Vec::new())
            .put(SELECTOR_AT, FACE_SELECTOR, face_selector(3809, 2, KEY))
            .put(
                TABLE_AT,
                NAMING_TABLE,
                naming_table_record(&[(KEY, NAME_AT), (SECOND_KEY, SECOND_NAME_AT)]),
            )
            .put(BODY_AT, BODY, state_header(77))
            .put(NAME_AT, HOLE_NAME, hole_name(&[(945, -1)], 1, 7))
            .put(SECOND_NAME_AT, HOLE_NAME, hole_name(&[(818, -1)], 1, 7));
        fixture.parameters.insert(NOMINAL_AT, 3.5);
        fixture
    }

    fn segment(&self) -> Segment<'_> {
        Segment {
            token: "segment".to_owned(),
            version: 25,
            records: self
                .records
                .iter()
                .map(|(ordinal, type_id, payload)| {
                    (
                        *ordinal,
                        Record {
                            type_id: *type_id,
                            payload: View::over_retained(payload),
                        },
                    )
                })
                .collect(),
        }
    }
}

fn hole_attribute(entity: &str, source: i64) -> (Vec<(i64, i64)>, AttributeName<'_>) {
    (
        vec![(source, -1)],
        AttributeName {
            kind: EntityKind::Face,
            entity,
            family: NameFamily::Hole,
            tail: vec![1, 7],
        },
    )
}

fn body_names<'m>() -> BodyNames<'m> {
    let mut names = BodyNames::default();
    for (pairs, attribute) in [hole_attribute(FACE, 945), hole_attribute(OTHER_FACE, 818)] {
        names.by_pairs.entry(pairs).or_default().push(attribute);
    }
    names
}

fn run(fixture: &Fixture, owner: u32) -> (Vec<PmiAnnotation>, Outcome) {
    let labels = [Label {
        owner,
        name: Some("Dimension".to_owned()),
        participants: Vec::new(),
    }];
    run_with(fixture, &labels, &Selections::default())
}

fn run_with(
    fixture: &Fixture,
    labels: &[Label],
    selections: &Selections,
) -> (Vec<PmiAnnotation>, Outcome) {
    run_on(fixture, labels, selections, &body_names())
}

fn run_on(
    fixture: &Fixture,
    labels: &[Label],
    selections: &Selections,
    names: &BodyNames<'_>,
) -> (Vec<PmiAnnotation>, Outcome) {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let segment = fixture.segment();
    let mut outcome = Outcome::default();
    let annotations = project_segment(
        &ctx,
        &segment,
        labels,
        (&fixture.parameters, selections),
        names,
        &mut outcome,
    )
    .expect("projection");
    (annotations, outcome)
}

fn refused(outcome: &Outcome) -> Vec<(u32, Option<&str>)> {
    outcome
        .malformed
        .iter()
        .map(|record| {
            assert_eq!(record.segment_token, "segment");
            (
                record.record_ordinal,
                record
                    .annotation
                    .as_ref()
                    .map(cadmpeg_ir::ids::PmiId::as_str),
            )
        })
        .collect()
}

fn pmi(owner: u32) -> String {
    format!("inventor:annotation:pmi#segment-{owner}")
}

fn has_note(outcome: &Outcome, code: InventorLossCode) -> bool {
    losses(outcome)
        .iter()
        .any(|note| note.code.local_code() == code.code())
}

fn dimension_of(annotation: &PmiAnnotation) -> &PmiDimension {
    match &annotation.definition {
        PmiDefinition::Dimension(dimension) => dimension,
        other => panic!("expected a dimension, got {other:?}"),
    }
}

fn length_option(millimetres: f64) -> NativeOption {
    NativeOption::measured(
        cadmpeg_ir::pmi::PmiValue::new(millimetres, cadmpeg_ir::pmi::PmiQuantity::Length)
            .expect("length"),
    )
}

fn close(left: f64, right: f64) -> bool {
    (left - right).abs() < VALUE_TOLERANCE
}

#[test]
fn diameter_transfers_symmetric_tolerance_basic_modifier_and_face() {
    let fixture = Fixture::dimension(6, 1, 0.015, -0.015);
    let (annotations, outcome) = run(&fixture, OWNER_AT);
    let [annotation] = annotations.as_slice() else {
        panic!("one annotation, got {annotations:?}");
    };
    let dimension = dimension_of(annotation);
    assert!(close(
        dimension.literal_nominal().expect("nominal").value.get(),
        35.0
    ));
    let Some(DimensionTolerance::Deviations(Deviations { lower, upper })) =
        dimension.tolerance.as_ref()
    else {
        panic!("plus-minus tolerance");
    };
    assert!(close(lower.get(), -0.15) && close(upper.get(), 0.15));
    assert_eq!(
        dimension.modifiers,
        [DimensionModifier::TheoreticallyExact].into()
    );
    assert_eq!(
        annotation.targets,
        [PmiTarget::Face {
            face: cadmpeg_ir::ids::FaceId::mint(FACE).expect("face id")
        }
        .into()]
    );
    assert!(losses(&outcome).is_empty());
}

#[test]
fn display_one_is_basic_only_where_the_record_stores_no_tolerance() {
    let none = Fixture::dimension(0, 1, 0.0, 0.0);
    let (annotations, _) = run(&none, OWNER_AT);
    let dimension = dimension_of(&annotations[0]);
    assert_eq!(dimension.tolerance, Some(DimensionTolerance::Basic));
    assert!(dimension.modifiers.is_empty());
    assert!(annotations[0].native_options.is_empty());

    let reversed_limits = Fixture::dimension(3, 1, -0.015, 0.015);
    let (annotations, outcome) = run(&reversed_limits, OWNER_AT);
    let dimension = dimension_of(&annotations[0]);
    assert_eq!(dimension.tolerance, None);
    assert!(dimension.modifiers.is_empty());
    assert_eq!(
        annotations[0]
            .native_options
            .get(&cadmpeg_ir::codec_name!("inventor:display")),
        Some(&NativeOption::Integer(Dimension::Literal(1)))
    );
    assert!(!losses(&outcome).is_empty());
}

#[test]
fn a_dimension_without_a_decoded_nominal_leaves_with_its_parameter_record() {
    let mut fixture = Fixture::dimension(6, 0, 0.015, -0.015);
    fixture.parameters.remove(&NOMINAL_AT);
    let (annotations, outcome) = run(&fixture, OWNER_AT);
    assert!(annotations.is_empty());
    assert!(refused(&outcome).is_empty());
    assert_eq!(
        outcome.needs_parameter,
        [NeedsParameter {
            segment_token: "segment".to_owned(),
            parameter: NOMINAL_AT,
            annotation: cadmpeg_ir::ids::PmiId::try_from(pmi(OWNER_AT)).expect("annotation id"),
        }]
    );
}

#[test]
fn reversed_limits_keep_the_dimension_without_tolerance() {
    let fixture = Fixture::dimension(3, 0, -0.02, 0.02);
    let (annotations, outcome) = run(&fixture, OWNER_AT);
    let dimension = dimension_of(&annotations[0]);
    assert!(dimension.tolerance.as_ref().is_none());
    assert!(close(
        dimension.literal_nominal().expect("nominal").value.get(),
        35.0
    ));
    assert!(has_note(&outcome, InventorLossCode::PmiToleranceUnresolved));
}

#[test]
fn selectors_of_one_item_that_disagree_give_no_target() {
    let mut fixture = Fixture::dimension(6, 0, 0.015, -0.015);
    fixture.put(
        SECOND_SELECTOR_AT,
        FACE_SELECTOR,
        face_selector(3810, 2, SECOND_KEY),
    );
    let (annotations, outcome) = run(&fixture, OWNER_AT);
    assert!(annotations[0].targets.is_empty());
    assert!(has_note(&outcome, InventorLossCode::PmiTargetUnresolved));
}

#[test]
fn fit_classes_split_letters_and_grade() {
    let (hole, mate) = fit("G6", "").expect("hole class");
    assert_eq!(
        (hole.form_variance.as_str(), hole.zone, hole.grade.as_str()),
        ("G", FitZone::Hole, "6")
    );
    assert!(mate.is_none() && hole.source.is_none());
    let (shaft, _) = fit("", "h7").expect("shaft class");
    assert_eq!(
        (shaft.form_variance.as_str(), shaft.zone),
        ("H", FitZone::Shaft)
    );
    let (own, mate) = fit("H7", "h7").expect("a stored pair");
    assert_eq!(own.zone, FitZone::Hole);
    assert_eq!(mate.map(|mate| mate.zone), Some(FitZone::Shaft));
    assert!(fit("g6", "").is_none());
}

const FRAME_OWNER_AT: u32 = 30;
const ROW_AT: u32 = 31;
const MAGNITUDE_AT: u32 = 32;
const ZERO_AT: u32 = 33;
const DATUM_FEATURE_AT: u32 = 34;
const DATUM_OWNER_AT: u32 = 35;
const SECOND_DATUM_FEATURE_AT: u32 = 36;
const SECOND_DATUM_OWNER_AT: u32 = 37;
const DATUM_FRAME_AT: u32 = 40;

fn frame_owner_record(intent: Option<u32>, rows: &[u32]) -> Vec<u8> {
    let mut bytes = annotation_header(906);
    push_frame_owner_body(&mut bytes, intent, rows, 76);
    bytes
}

fn push_frame_owner_body(bytes: &mut Vec<u8>, intent: Option<u32>, rows: &[u32], placement: usize) {
    push_u32(bytes, 0);
    push_u32(bytes, qref(PLANE_AT));
    push_u32(bytes, 1);
    push_u32(bytes, intent.map_or(0, qref));
    push_u32(bytes, 0);
    push_reference_list(bytes, &[]);
    bytes.resize(bytes.len() + placement, 0);
    let rows: Vec<_> = rows.iter().map(|row| row + 1).collect();
    push_reference_list(bytes, &rows);
}

fn datum_owner_record(source: u32) -> Vec<u8> {
    let mut bytes = annotation_header(source);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, qref(PLANE_AT));
    push_fields(&mut bytes, "u32:1 u32:0 00*12");
    bytes
}

fn frame_row_record(characteristic: u32, datums: [u32; 3], zone: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 3);
    push_u16(&mut bytes, 0x32f0);
    push_u32(&mut bytes, characteristic);
    push_u32(&mut bytes, qref(MAGNITUDE_AT));
    for word in [zone, 0, 0] {
        push_u32(&mut bytes, word);
    }
    push_u32(&mut bytes, qref(ZERO_AT));
    push_u32(&mut bytes, qref(ZERO_AT));
    for datum in datums {
        push_u32(&mut bytes, datum);
    }
    bytes.extend([0; 36]);
    bytes
}

fn datum_feature_record(owner: u32, label: &str) -> Vec<u8> {
    let mut bytes = content_header(905);
    push_reference_list(&mut bytes, &[qref(owner)]);
    push_reference_list(&mut bytes, &[]);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    push_lp_utf16(&mut bytes, label);
    bytes
}

fn frame_fixture(characteristic: u32, zone: u32) -> Fixture {
    let mut fixture = Fixture::default();
    fixture
        .put(PLANE_AT, PLANE, Vec::new())
        .put(MAGNITUDE_AT, PARAMETER, Vec::new())
        .put(ZERO_AT, PARAMETER, Vec::new())
        .put(
            FRAME_OWNER_AT,
            FRAME_OWNER,
            frame_owner_record(None, &[ROW_AT]),
        )
        .put(
            ROW_AT,
            FRAME_ROW,
            frame_row_record(
                characteristic,
                [qref(DATUM_FEATURE_AT), qref(SECOND_DATUM_FEATURE_AT), 0],
                zone,
            ),
        )
        .put(
            DATUM_FEATURE_AT,
            DATUM_FEATURE,
            datum_feature_record(DATUM_OWNER_AT, "A"),
        )
        .put(DATUM_OWNER_AT, DATUM_OWNER, datum_owner_record(907))
        .put(
            SECOND_DATUM_FEATURE_AT,
            DATUM_FEATURE,
            datum_feature_record(SECOND_DATUM_OWNER_AT, "B"),
        )
        .put(SECOND_DATUM_OWNER_AT, DATUM_OWNER, datum_owner_record(908));
    fixture.parameters.insert(MAGNITUDE_AT, 0.075);
    fixture.parameters.insert(ZERO_AT, 0.0);
    fixture
}

#[test]
fn plain_frame_transfers_with_ordered_datum_system() {
    let fixture = frame_fixture(9, 0);
    let (annotations, outcome) = run(&fixture, FRAME_OWNER_AT);
    let labels: Vec<_> = annotations
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::Datum {
                identification: Some(identification),
            } => Some((annotation.id.clone(), identification.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(labels.len(), 2);
    let system = annotations
        .iter()
        .find_map(|annotation| match &annotation.definition {
            PmiDefinition::DatumSystem { references } => Some(references),
            _ => None,
        })
        .expect("datum system");
    let order: Vec<_> = system
        .as_slice()
        .iter()
        .map(|reference| {
            let label = labels
                .iter()
                .find(|(id, _)| *id == reference.datum)
                .map(|(_, label)| *label);
            (reference.precedence.get(), label)
        })
        .collect();
    assert_eq!(order, [(1, Some("A")), (2, Some("B"))]);
    let (kind, magnitude) = annotations
        .iter()
        .find_map(|annotation| match &annotation.definition {
            PmiDefinition::GeometricTolerance {
                tolerance,
                magnitude,
                ..
            } => Some((tolerance.clone(), magnitude.as_ref()?.get().value.get())),
            _ => None,
        })
        .expect("geometric tolerance");
    assert_eq!(kind, GeometricToleranceKind::Position);
    assert!(close(magnitude, 0.75));
    assert_eq!(outcome.frames, 1);
}

#[test]
fn version_28_frame_reference_withholds_the_datum_system() {
    let mut row = frame_row_record(9, [0, 0, 0], 0);
    row.extend([0; 16]);
    push_u32(&mut row, qref(DATUM_FRAME_AT));
    let mut fixture = frame_fixture(9, 0);
    fixture.put(DATUM_FRAME_AT, DATUM_FRAME, Vec::new());
    let mut segment = fixture.segment();
    segment.version = 28;
    let frame = frame_row(&segment, View::over_retained(&row)).expect("version-28 row");
    assert_eq!(frame.frame_reference, Some(DATUM_FRAME_AT));
    assert_eq!(frame.datums, RowDatums::Compartments(Vec::new()));
    drop(segment);
    fixture.put(ROW_AT, FRAME_ROW, row);
    let mut owner = annotation_header_v28(906);
    push_frame_owner_body(&mut owner, None, &[ROW_AT], 80);
    fixture.put(FRAME_OWNER_AT, FRAME_OWNER, owner);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let mut segment = fixture.segment();
    segment.version = 28;
    let labels = [Label {
        owner: FRAME_OWNER_AT,
        name: None,
        participants: Vec::new(),
    }];
    let mut outcome = Outcome::default();
    let annotations = project_segment(
        &ctx,
        &segment,
        &labels,
        (&fixture.parameters, &Selections::default()),
        &body_names(),
        &mut outcome,
    )
    .expect("projection");
    let (datum_system, unstated) = annotations
        .iter()
        .find_map(|annotation| match &annotation.definition {
            PmiDefinition::GeometricTolerance { datum_system, .. } => {
                Some((datum_system.clone(), annotation.unstated))
            }
            _ => None,
        })
        .expect("geometric tolerance");
    assert_eq!(datum_system, None);
    assert_eq!(unstated, Some(cadmpeg_ir::topology::Unstated::Members));
    assert!(has_note(
        &outcome,
        InventorLossCode::PmiDatumSystemUnresolved
    ));
}

fn annotation_header_v28(source: u32) -> Vec<u8> {
    let header = annotation_header(source);
    let (flags, rest) = header.split_at(14);
    [flags, &[0; 4], rest].concat()
}

fn hole_value(flags: [u32; 4], text: &str) -> Vec<u8> {
    hole_value_after(&[], flags, text)
}

fn hole_value_after(between: &[u8], flags: [u32; 4], text: &str) -> Vec<u8> {
    let mut bytes = value_record(1, 0, 0, 0.0, 0.0);
    push_hole_note(&mut bytes, between, [REFERENCE_AT; 4], flags, text);
    bytes
}

fn push_hole_note(
    bytes: &mut Vec<u8>,
    between: &[u8],
    parameters: [u32; 4],
    flags: [u32; 4],
    text: &str,
) {
    bytes.extend(between);
    for parameter in parameters {
        push_u32(bytes, qref(parameter));
    }
    for flag in flags {
        push_u32(bytes, flag);
    }
    push_lp_utf16(bytes, text);
    push_u32(bytes, 4);
    push_fields(
        bytes,
        "u32:3 u32:0 u32:0 f64:0.0 f64:-0.02 f64:0.03 f64:-0.03 00*32",
    );
}

fn hole_fixture(flags: [u32; 4], text: &str) -> Fixture {
    let mut fixture = Fixture::dimension(0, 0, 0.0, 0.0);
    let mut owner = annotation_header(909);
    for word in [
        0,
        qref(PLANE_AT),
        1,
        0,
        0,
        qref(LAYOUT_AT),
        qref(VALUE_AT),
        qref(INTENT_AT),
        qref(STYLE_AT),
        qref(SECOND_STYLE_AT),
    ] {
        push_u32(&mut owner, word);
    }
    push_u16(&mut owner, 0x0401);
    push_u32(&mut owner, 0);
    fixture.put(OWNER_AT, HOLE_NOTE_OWNER, owner).put(
        VALUE_AT,
        HOLE_VALUE,
        hole_value(flags, text),
    );
    fixture
}

const PLAIN_FLAGS: [u32; 4] = [1, 0, 0x0100_0000, 0];

#[test]
fn plain_hole_note_transfers_its_diameter_deviations() {
    let fixture = hole_fixture(PLAIN_FLAGS, "\\F2;n\\F1;<HDIA> THRU");
    let (annotations, _) = run(&fixture, OWNER_AT);
    let dimension = dimension_of(&annotations[0]);
    let Some(DimensionTolerance::Deviations(Deviations { lower, upper })) =
        dimension.tolerance.as_ref()
    else {
        panic!("deviation tolerance");
    };
    assert!(close(lower.get(), -0.2) && close(upper.get(), 0.0));
}

fn structured_prefix(kind: u32, extended: bool) -> Vec<u8> {
    let mut prefix = Vec::new();
    for word in [0_u32, 2, 1, 0x027f_0ef6, 0, 0] {
        push_u32(&mut prefix, word);
    }
    push_u32(&mut prefix, qref(STYLE_AT));
    push_lp_utf16(&mut prefix, "\\Q");
    push_fields(&mut prefix, "u32:0 u32:0 00");
    push_reference_list(&mut prefix, &[]);
    push_u32(&mut prefix, 2);
    prefix.extend_from_slice(&0.5_f32.to_le_bytes());
    for _ in 0..4 {
        prefix.extend_from_slice(&(-1.0_f32).to_le_bytes());
    }
    if extended {
        push_u32(&mut prefix, 0);
        push_reference_list(&mut prefix, &[]);
    }
    push_u32(&mut prefix, kind);
    push_fields(&mut prefix, "00*13");
    prefix
}

#[test]
fn plain_hole_note_structured_prefix_avoids_assumed_parameter_scan() {
    // Unaligned view of four `-1.0_f32` bytes (`00 00 80 bf`) shifted by 3
    // bytes yields `bf 00 00 80` (`qref(0xbe)`). Place a PARAMETER record at
    // ordinal `0xbe` so the raw scanner would see an earlier candidate run.
    const ALIAS_PARAM_AT: u32 = 0xbe;
    let prefix = structured_prefix(0, false);
    let mut fixture = hole_fixture(PLAIN_FLAGS, "\\F2;n\\F1;<HDIA> THRU");
    fixture.put(ALIAS_PARAM_AT, PARAMETER, Vec::new()).put(
        VALUE_AT,
        HOLE_VALUE,
        hole_value_after(&prefix, PLAIN_FLAGS, "\\F2;n\\F1;<HDIA> THRU"),
    );
    let (annotations, outcome) = run(&fixture, OWNER_AT);
    assert!(!has_note(
        &outcome,
        InventorLossCode::PmiHoleParametersAssumed
    ));
    let dimension = dimension_of(&annotations[0]);
    let Some(DimensionTolerance::Deviations(Deviations { lower, upper })) =
        dimension.tolerance.as_ref()
    else {
        panic!("deviation tolerance");
    };
    assert!(close(lower.get(), -0.2) && close(upper.get(), 0.0));
}

const FEATURE_AT: u32 = 50;
const FEATURE_LABEL_AT: u32 = 51;
const PARAMETER_TABLE_AT: u32 = 52;
const ATTACHMENT_AT: u32 = 53;
const COLLECTION_AT: u32 = 54;
const FACE_ITEM_AT: u32 = 55;
const FEATURE_SELECTOR_AT: u32 = 56;
const SECOND_FEATURE_AT: u32 = 58;
const DEFINITION_AT: u32 = 59;
const FEATURE_SOURCE: u32 = 4000;

#[derive(Clone)]
struct FeatureRecord {
    flags: u32,
    next: u32,
    context: u32,
    members: Vec<u32>,
    collection: u32,
    definition: u32,
}

impl FeatureRecord {
    fn new(members: &[u32], collection: Option<u32>) -> Self {
        Self {
            flags: 0x200,
            next: qref(FEATURE_LABEL_AT),
            context: qref(PARAMETER_TABLE_AT),
            members: members.iter().map(|member| qref(*member)).collect(),
            collection: collection.map_or(0, qref),
            definition: 0,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 3);
        push_u16(&mut bytes, 0x1234);
        push_u32(&mut bytes, self.next);
        push_u32(&mut bytes, self.flags);
        push_u32(&mut bytes, self.context);
        push_u32(&mut bytes, 905);
        push_i32(&mut bytes, -1);
        push_reference_list(&mut bytes, &self.members);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        push_lp_utf16(&mut bytes, "Feature");
        push_u32(&mut bytes, self.collection);
        push_u32(&mut bytes, self.definition);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        bytes
    }
}

fn feature_face_selector() -> Vec<u8> {
    let mut bytes = face_selector(FEATURE_SOURCE, 2, KEY);
    let item_at = bytes.len() - 4;
    bytes[item_at..].copy_from_slice(&qref(FACE_ITEM_AT).to_le_bytes());
    bytes
}

fn feature_fixture(top: &FeatureRecord) -> Fixture {
    let mut fixture = frame_fixture(9, 0);
    fixture
        .put(FEATURE_AT, TOLERANCE_FEATURE, top.bytes())
        .put(
            FEATURE_LABEL_AT,
            crate::pmdc::class_offsets::FEATURE_LABEL_TYPE,
            Vec::new(),
        )
        .put(
            PARAMETER_TABLE_AT,
            crate::design::scope::PARAMETER_TABLE_TYPE,
            Vec::new(),
        )
        .put(ATTACHMENT_AT, ATTACHMENT, Vec::new())
        .put(
            COLLECTION_AT,
            crate::feature::FACE_COLLECTION_TYPE,
            Vec::new(),
        )
        .put(
            FACE_ITEM_AT,
            crate::pmdc::class_offsets::FACE_ITEM_TYPE,
            Vec::new(),
        )
        .put(
            FEATURE_SELECTOR_AT,
            FEATURE_FACE_SELECTOR,
            feature_face_selector(),
        )
        .put(DEFINITION_AT, DATUM_DEFINITION, Vec::new())
        .put(
            TABLE_AT,
            NAMING_TABLE,
            naming_table_record(&[(KEY, NAME_AT)]),
        )
        .put(BODY_AT, BODY, state_header(77))
        .put(NAME_AT, HOLE_NAME, hole_name(&[(945, -1)], 1, 7));
    fixture
}

fn feature_selections() -> Selections {
    Selections {
        collections: HashMap::from([(COLLECTION_AT, vec![FACE_ITEM_AT])]),
        face_items: HashMap::from([(FACE_ITEM_AT, vec![FEATURE_SOURCE])]),
        ..Selections::default()
    }
}

fn feature_labels(features: &[u32]) -> Vec<Label> {
    let mut labels = vec![Label {
        owner: FRAME_OWNER_AT,
        name: Some("Frame".to_owned()),
        participants: Vec::new(),
    }];
    for feature in features {
        labels.push(Label {
            owner: *feature,
            name: Some("Feature".to_owned()),
            participants: vec![FRAME_OWNER_AT],
        });
    }
    labels
}

fn run_features(fixture: &Fixture, features: &[u32]) -> (Vec<PmiTarget>, Outcome) {
    let (annotations, outcome) =
        run_with(fixture, &feature_labels(features), &feature_selections());
    let targets = annotations
        .into_iter()
        .find(|annotation| {
            matches!(
                annotation.definition,
                PmiDefinition::GeometricTolerance { .. }
            )
        })
        .expect("geometric tolerance")
        .targets
        .into_iter()
        .map(|target| target.entity)
        .collect();
    (targets, outcome)
}

fn face_target() -> PmiTarget {
    PmiTarget::Face {
        face: cadmpeg_ir::ids::FaceId::mint(FACE).expect("face id"),
    }
}

fn resolved_feature_outcome() -> Outcome {
    let fixture = feature_fixture(&FeatureRecord::new(&[ATTACHMENT_AT], Some(COLLECTION_AT)));
    let (targets, outcome) = run_features(&fixture, &[FEATURE_AT]);
    assert_eq!(targets, [face_target()]);
    outcome
}

#[test]
fn tolerance_feature_faces_target_an_owner_without_intent_targets() {
    let outcome = resolved_feature_outcome();
    assert!(outcome.malformed.is_empty());
}

#[test]
fn owner_listed_by_two_tolerance_features_gives_no_target() {
    let top = FeatureRecord::new(&[ATTACHMENT_AT], Some(COLLECTION_AT));
    let mut fixture = feature_fixture(&top);
    fixture.put(SECOND_FEATURE_AT, TOLERANCE_FEATURE, top.bytes());
    let (targets, outcome) = run_features(&fixture, &[FEATURE_AT, SECOND_FEATURE_AT]);
    assert!(targets.is_empty());
    assert_eq!(
        outcome.unresolved_targets,
        resolved_feature_outcome().unresolved_targets + 1
    );
    assert!(has_note(&outcome, InventorLossCode::PmiTargetUnresolved));
}

#[test]
fn malformed_annotation_relation_records_ordinal_and_error_detail() {
    let mut fixture = feature_fixture(&FeatureRecord::new(&[ATTACHMENT_AT], Some(COLLECTION_AT)));
    let bad_ordinal = 999_u32;
    fixture.put(bad_ordinal, SIZE_RELATION, vec![0_u8; 2]);
    let (_targets, outcome) = run_features(&fixture, &[FEATURE_AT]);
    let malformed = outcome
        .malformed
        .iter()
        .find(|entry| entry.record_ordinal == bad_ordinal)
        .expect("expected malformed entry for bad SIZE_RELATION");
    let static_only = "annotation relation is outside the established grammar";
    assert!(
        malformed.detail.starts_with(static_only) && malformed.detail.len() > static_only.len(),
        "expected underlying CodecError detail appended, got {:?}",
        malformed.detail
    );
}
