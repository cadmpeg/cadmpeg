// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::zones::{ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{GeometricToleranceKind, PmiDefinition, PresentationForm};
use cadmpeg_test_support::bytes::{push_fields, push_lp_utf16};

use super::super::records::{
    DATUM_DEFINITION, DATUM_FEATURE, DATUM_FRAME, DATUM_FRAME_ENTRY, DATUM_OWNER, FRAME_OWNER,
    FRAME_ROW, LEADER_BOX, LEADER_OWNER, PARAMETER, TEXT_TYPE,
};
use super::super::{project_segment, Label, Outcome, Selections};
use super::{
    annotation_header, annotation_header_v28, body_names, close, content_header, face_target,
    frame_fixture, has_note, push_i32, push_u16, push_u32, qref, run, run_with, Fixture,
    DATUM_FEATURE_AT, DATUM_FRAME_AT, DATUM_OWNER_AT, FRAME_OWNER_AT, INTENT_AT, MAGNITUDE_AT,
    PLANE_AT, ROW_AT, SECOND_DATUM_FEATURE_AT, SECOND_DATUM_OWNER_AT, ZERO_AT,
};
use crate::loss::InventorLossCode;
use crate::test_support::reference_list::push_reference_list;

const SECOND_VALUE_AT: u32 = 70;
const ENTRY_A_AT: u32 = 71;
const ENTRY_B_AT: u32 = 72;
const ENTRY_EMPTY_AT: u32 = 73;
const DEF_A_AT: u32 = 74;
const DEF_B_AT: u32 = 75;
const LEADER_OWNER_AT: u32 = 76;
const LEADER_BOX_AT: u32 = 77;
const LEADER_TEXT_AT: u32 = 78;

fn extended_frame_row(
    characteristic: u32,
    zone_modifiers: [u32; 3],
    secondary: [u32; 2],
    datums: [u32; 3],
    datum_modifiers: [u32; 3],
    compound_tail: [u8; 24],
) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 3);
    push_u16(&mut bytes, 0x32f0);
    push_u32(&mut bytes, characteristic);
    push_u32(&mut bytes, qref(MAGNITUDE_AT));
    for word in zone_modifiers {
        push_u32(&mut bytes, word);
    }
    push_u32(&mut bytes, qref(secondary[0]));
    push_u32(&mut bytes, qref(secondary[1]));
    for datum in datums {
        push_u32(&mut bytes, datum);
    }
    for word in datum_modifiers {
        push_u32(&mut bytes, word);
    }
    bytes.extend(compound_tail);
    bytes
}

#[test]
fn angularity_parallelism_zone_and_datum_modifiers_transfer() {
    for (code, expected) in [
        (6, GeometricToleranceKind::Angularity),
        (8, GeometricToleranceKind::Parallelism),
    ] {
        let fixture = frame_fixture(code, 0);
        let (annotations, outcome) = run(&fixture, FRAME_OWNER_AT);
        assert_eq!(outcome.frames, 1);
        assert_eq!(outcome.frames_native, 0);
        let found = annotations.iter().find_map(|a| match &a.definition {
            PmiDefinition::GeometricTolerance { tolerance, .. } => Some(tolerance.clone()),
            _ => None,
        });
        assert_eq!(found, Some(expected));
    }

    let mut fixture = frame_fixture(9, 0);
    fixture.put(SECOND_VALUE_AT, PARAMETER, Vec::new());
    fixture.parameters.insert(SECOND_VALUE_AT, 0.6604);
    fixture.put(
        ROW_AT,
        FRAME_ROW,
        extended_frame_row(
            9,
            [23, 16, 8],
            [SECOND_VALUE_AT, ZERO_AT],
            [qref(DATUM_FEATURE_AT), qref(SECOND_DATUM_FEATURE_AT), 0],
            [0, 15, 0],
            [0; 24],
        ),
    );
    let (annotations, outcome) = run(&fixture, FRAME_OWNER_AT);
    assert_eq!(outcome.frames, 1);
    assert_eq!(outcome.frames_native, 0);
    let (zones, modifiers) = annotations
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::GeometricTolerance {
                zones, modifiers, ..
            } => Some((zones.clone(), modifiers.clone())),
            _ => None,
        })
        .expect("geometric tolerance");
    assert_eq!(
        zones,
        vec![ToleranceZone {
            form: ToleranceZoneForm::CylindricalOrCircular,
            projections: Vec::new(),
        }]
    );
    assert_eq!(modifiers.len(), 2);
    assert_eq!(modifiers[0], ToleranceModifier::MaximumMaterialRequirement);
    let ToleranceModifier::ProjectedZone {
        length: Some(length),
    } = modifiers[1]
    else {
        panic!("expected projected zone length");
    };
    assert!(close(length.get(), 6.604));
    let refs = annotations
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::DatumSystem { references } => Some(references),
            _ => None,
        })
        .expect("datum system");
    assert!(refs[0].modifiers.is_empty());
    assert_eq!(
        refs[1].modifiers,
        vec![DatumModifier::LeastMaterialRequirement]
    );

    let mut spherical = frame_fixture(9, 0);
    spherical.put(
        ROW_AT,
        FRAME_ROW,
        extended_frame_row(
            9,
            [42, 15, 4],
            [ZERO_AT, ZERO_AT],
            [qref(DATUM_FEATURE_AT), 0, 0],
            [16, 0, 0],
            [0; 24],
        ),
    );
    let (annotations, outcome) = run(&spherical, FRAME_OWNER_AT);
    assert_eq!(outcome.frames, 1);
    let (zones, modifiers) = annotations
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::GeometricTolerance {
                zones, modifiers, ..
            } => Some((zones.clone(), modifiers.clone())),
            _ => None,
        })
        .expect("spherical tolerance");
    assert_eq!(
        zones,
        vec![ToleranceZone {
            form: ToleranceZoneForm::Spherical,
            projections: Vec::new(),
        }]
    );
    assert_eq!(
        modifiers,
        vec![
            ToleranceModifier::LeastMaterialRequirement,
            ToleranceModifier::StatisticalTolerance,
        ]
    );
}

#[test]
fn unsupported_zone_and_compound_datum_modifiers_stay_native() {
    let cases = [
        extended_frame_row(
            5,
            [0, 0, 32],
            [ZERO_AT, ZERO_AT],
            [qref(DATUM_FEATURE_AT), 0, 0],
            [0, 0, 0],
            [0; 24],
        ),
        extended_frame_row(
            9,
            [23, 0, 8],
            [ZERO_AT, ZERO_AT],
            [qref(DATUM_FEATURE_AT), 0, 0],
            [0, 0, 0],
            [0; 24],
        ),
        extended_frame_row(
            9,
            [0, 0, 0],
            [ZERO_AT, ZERO_AT],
            [qref(DATUM_FEATURE_AT), 0, 0],
            [0, 16, 0],
            [0; 24],
        ),
        extended_frame_row(
            9,
            [0, 0, 0],
            [ZERO_AT, ZERO_AT],
            [qref(DATUM_FEATURE_AT), 0, 0],
            [0, 0, 0],
            {
                let mut tail = [0; 24];
                tail[0] = 1;
                tail
            },
        ),
    ];
    for row in cases {
        let mut fixture = frame_fixture(9, 0);
        fixture.put(ROW_AT, FRAME_ROW, row);
        let (_, outcome) = run(&fixture, FRAME_OWNER_AT);
        assert_eq!(outcome.frames, 0);
        assert_eq!(outcome.frames_native, 1);
    }
}

fn content_header_v28(source: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "u32:3 u16:0x1234 u32:0 u32:0x200 u32:0 u32:0");
    push_u32(&mut bytes, source);
    push_i32(&mut bytes, -1);
    push_i32(&mut bytes, -1);
    bytes
}

fn datum_feature_v28(owner: u32, label: &str) -> Vec<u8> {
    let mut bytes = content_header_v28(905);
    push_reference_list(&mut bytes, &[qref(owner)]);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    push_lp_utf16(&mut bytes, label);
    push_reference_list(&mut bytes, &[]);
    bytes
}

fn datum_definition_v28(feature: u32) -> Vec<u8> {
    let mut bytes = annotation_header_v28(920);
    push_u32(&mut bytes, qref(DATUM_OWNER_AT));
    push_u32(&mut bytes, qref(feature));
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    bytes
}

fn datum_frame_entry(definition: Option<u32>, material_condition: u32, reserved: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 3);
    push_u16(&mut bytes, 0x3300);
    push_u32(&mut bytes, definition.map_or(0, qref));
    push_u32(&mut bytes, reserved);
    push_u32(&mut bytes, material_condition);
    push_u32(&mut bytes, 0);
    bytes
}

fn datum_frame_v28(entries: [u32; 3]) -> Vec<u8> {
    let mut bytes = annotation_header_v28(921);
    push_u32(&mut bytes, 1);
    push_lp_utf16(&mut bytes, "{00000000-0000-0000-0000-000000000000}");
    for entry in entries {
        push_u32(&mut bytes, qref(entry));
    }
    bytes.extend([0; 20]);
    bytes
}

fn tolerance_owner_v28(source: u32, trailing: Option<u32>) -> Vec<u8> {
    let mut bytes = annotation_header_v28(source);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, qref(PLANE_AT));
    push_fields(&mut bytes, "u32:1 u32:0 00*12");
    if let Some(value) = trailing {
        push_u32(&mut bytes, value);
    }
    bytes
}

#[test]
fn version_28_datum_frame_resolves_ordered_datums_and_refuses_unknown_modifier() {
    let build = |b_material: u32, b_reserved: u32| {
        let mut row = extended_frame_row(
            9,
            [23, 16, 0],
            [ZERO_AT, ZERO_AT],
            [0, 0, 0],
            [0, 0, 0],
            [0; 24],
        );
        row.extend([0; 16]);
        push_u32(&mut row, qref(DATUM_FRAME_AT));
        let mut fixture = frame_fixture(9, 0);
        fixture
            .put(ROW_AT, FRAME_ROW, row)
            .put(
                FRAME_OWNER_AT,
                FRAME_OWNER,
                tolerance_owner_v28(906, Some(ROW_AT + 1)),
            )
            .put(
                DATUM_FEATURE_AT,
                DATUM_FEATURE,
                datum_feature_v28(DATUM_OWNER_AT, "A"),
            )
            .put(DATUM_OWNER_AT, DATUM_OWNER, tolerance_owner_v28(907, None))
            .put(
                SECOND_DATUM_FEATURE_AT,
                DATUM_FEATURE,
                datum_feature_v28(SECOND_DATUM_OWNER_AT, "B"),
            )
            .put(
                SECOND_DATUM_OWNER_AT,
                DATUM_OWNER,
                tolerance_owner_v28(908, None),
            )
            .put(
                DEF_A_AT,
                DATUM_DEFINITION,
                datum_definition_v28(DATUM_FEATURE_AT),
            )
            .put(
                DEF_B_AT,
                DATUM_DEFINITION,
                datum_definition_v28(SECOND_DATUM_FEATURE_AT),
            )
            .put(
                ENTRY_A_AT,
                DATUM_FRAME_ENTRY,
                datum_frame_entry(Some(DEF_A_AT), 1, 0),
            )
            .put(
                ENTRY_B_AT,
                DATUM_FRAME_ENTRY,
                datum_frame_entry(Some(DEF_B_AT), b_material, b_reserved),
            )
            .put(
                ENTRY_EMPTY_AT,
                DATUM_FRAME_ENTRY,
                datum_frame_entry(None, 0, 0),
            )
            .put(
                DATUM_FRAME_AT,
                DATUM_FRAME,
                datum_frame_v28([ENTRY_A_AT, ENTRY_B_AT, ENTRY_EMPTY_AT]),
            );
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
        (annotations, outcome)
    };

    let (annotations, outcome) = build(2, 0);
    assert_eq!(outcome.frames, 1);
    assert_eq!(outcome.datum_systems_unresolved, 0);
    let system = annotations
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::DatumSystem { references } => Some(references),
            _ => None,
        })
        .expect("resolved datum system");
    assert_eq!(system.len(), 2);
    assert_eq!(system[0].precedence.get(), 1);
    assert!(system[0].modifiers.is_empty());
    assert_eq!(system[1].precedence.get(), 2);
    assert_eq!(
        system[1].modifiers,
        vec![DatumModifier::MaximumMaterialRequirement]
    );
    let unstated = annotations
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::GeometricTolerance { .. } => Some(a.unstated),
            _ => None,
        })
        .expect("geometric tolerance");
    assert_eq!(unstated, None);

    for (material, reserved) in [(3, 0), (2, 1)] {
        let (annotations, outcome) = build(material, reserved);
        assert!(has_note(
            &outcome,
            InventorLossCode::PmiDatumSystemUnresolved
        ));
        let unstated = annotations
            .iter()
            .find_map(|a| match &a.definition {
                PmiDefinition::GeometricTolerance { .. } => Some(a.unstated),
                _ => None,
            })
            .expect("geometric tolerance");
        assert_eq!(unstated, Some(cadmpeg_ir::topology::Unstated::Members));
    }
}

fn leader_owner_bytes(attached: Option<u32>, intent: Option<u32>) -> Vec<u8> {
    let mut bytes = annotation_header(930);
    push_u32(&mut bytes, attached.map_or(0, qref));
    push_u32(&mut bytes, qref(PLANE_AT));
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, intent.map_or(0, qref));
    push_u32(&mut bytes, qref(LEADER_BOX_AT));
    bytes.extend([0; 24]);
    bytes
}

fn leader_box_bytes(text_ordinal: u32) -> Vec<u8> {
    let mut bytes = content_header(931);
    bytes.extend([0; 95]);
    push_u32(&mut bytes, qref(text_ordinal));
    push_u32(&mut bytes, 0);
    bytes
}

fn leader_text_bytes(text: &str) -> Vec<u8> {
    let mut bytes = content_header(932);
    bytes.extend([0; 73]);
    push_lp_utf16(&mut bytes, text);
    bytes
}

#[test]
fn leader_notes_project_standalone_and_attached_and_refuse_blank_text() {
    let mut standalone = Fixture::dimension(0, 0, 0.0, 0.0);
    standalone
        .put(
            LEADER_OWNER_AT,
            LEADER_OWNER,
            leader_owner_bytes(None, Some(INTENT_AT)),
        )
        .put(LEADER_BOX_AT, LEADER_BOX, leader_box_bytes(LEADER_TEXT_AT))
        .put(
            LEADER_TEXT_AT,
            TEXT_TYPE,
            leader_text_bytes("LINE ONE\r\nLINE TWO"),
        );
    let (annotations, outcome) = run(&standalone, LEADER_OWNER_AT);
    assert_eq!(outcome.leaders_native, 0);
    assert_eq!(outcome.unresolved_targets, 0);
    assert_eq!(annotations.len(), 1);
    let PmiDefinition::Presentation(presentation) = &annotations[0].definition else {
        panic!("expected presentation");
    };
    assert_eq!(
        presentation.form,
        Some(PresentationForm::Leader { path: Vec::new() })
    );
    assert_eq!(presentation.text.as_deref(), Some("LINE ONE\nLINE TWO"));
    assert!(presentation.semantics.is_empty());
    assert_eq!(
        annotations[0]
            .targets
            .iter()
            .map(|t| t.entity.clone())
            .collect::<Vec<_>>(),
        vec![face_target()]
    );

    let mut attached = frame_fixture(9, 0);
    attached
        .put(
            LEADER_OWNER_AT,
            LEADER_OWNER,
            leader_owner_bytes(Some(FRAME_OWNER_AT), None),
        )
        .put(LEADER_BOX_AT, LEADER_BOX, leader_box_bytes(LEADER_TEXT_AT))
        .put(LEADER_TEXT_AT, TEXT_TYPE, leader_text_bytes("2 SURFACES"));
    let labels = [
        Label {
            owner: FRAME_OWNER_AT,
            name: None,
            participants: Vec::new(),
        },
        Label {
            owner: LEADER_OWNER_AT,
            name: Some("Leader".to_owned()),
            participants: Vec::new(),
        },
    ];
    let (annotations, outcome) = run_with(&attached, &labels, &Selections::default());
    assert_eq!(outcome.leaders_native, 0);
    assert_eq!(outcome.unresolved_targets, 0);
    let frame_id = annotations
        .iter()
        .find(|a| matches!(a.definition, PmiDefinition::GeometricTolerance { .. }))
        .expect("frame")
        .id
        .clone();
    let presentation = annotations
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::Presentation(presentation) => Some(presentation),
            _ => None,
        })
        .expect("leader");
    assert_eq!(presentation.semantics, vec![frame_id]);
    assert_eq!(presentation.text.as_deref(), Some("2 SURFACES"));

    let mut blank = frame_fixture(9, 0);
    blank
        .put(
            LEADER_OWNER_AT,
            LEADER_OWNER,
            leader_owner_bytes(None, None),
        )
        .put(LEADER_BOX_AT, LEADER_BOX, leader_box_bytes(LEADER_TEXT_AT))
        .put(LEADER_TEXT_AT, TEXT_TYPE, leader_text_bytes("   "));
    let (_, outcome) = run(&blank, LEADER_OWNER_AT);
    assert_eq!(outcome.leaders_native, 1);
    assert!(has_note(&outcome, InventorLossCode::PmiLeaderNative));
}
