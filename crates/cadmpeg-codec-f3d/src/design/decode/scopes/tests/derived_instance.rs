// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::derived_instance::{construction, occurrence_step};
use crate::test_support::optional_reference;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignDerivedInstanceConstruction,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use std::collections::{BTreeMap, BTreeSet};

const COMPONENT: &str = "11111111-2222-4333-8444-555555555555";
const OCCURRENCE: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const TRAILER: &str = "12345678-1234-4234-8234-123456789abc";
const IDENTITY: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn read(
    bytes: &[u8],
    scope: &DesignParameterScope,
    occurrences: &[DesignComponentOccurrence],
) -> Option<DesignDerivedInstanceConstruction> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
    construction(&ctx, bytes, &records, scope, occurrences).unwrap()
}

/// A relation stores the no-result and rolled-back flags of its item, after
/// the scope-member byte where the segment has one.
#[test]
fn a_suppressed_or_rolled_back_relation_names_the_same_carrier() {
    let (bytes, scope, occurrences) = fixture(&[(700, Some(IDENTITY))], None, false);
    let relation_at = usize::try_from(scope.paired_byte_offset()).unwrap() + 11;
    let flags_at = crate::layout::derived_instance_prefix::REFERENCE_MARKER
        + crate::layout::derived_instance_reference::LEN;
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    for member_byte in [false, true] {
        for flags in [[0, 0], [1, 0], [0, 1], [1, 1], [2, 0], [0, 2]] {
            let mut stored = bytes.clone();
            let mut length = 57;
            stored[relation_at + flags_at..relation_at + flags_at + 2].copy_from_slice(&flags);
            if member_byte {
                stored.insert(relation_at + flags_at, 1);
                length += 1;
            }
            let admitted = flags.iter().all(|flag| *flag < 2);
            let step = occurrence_step(
                &ctx,
                &stored[relation_at..relation_at + length],
                scope.record_index,
                "54F9ACE8-B5B8-4A6E-B582-64F629511DE4",
            )
            .unwrap()
            .map(|step| {
                let target = step.relation.carrier_reference.target;
                (target, step.member_byte, step.flags)
            });
            let stated = flags.map(|flag| flag == 1);
            assert_eq!(
                step,
                admitted.then_some((800, member_byte, stated)),
                "{flags:?}"
            );
            let construction = read(&stored, &scope, &occurrences).unwrap();
            let carrier = construction.sources[0]
                .relation
                .as_ref()
                .and_then(|relation| relation.carrier.as_ref());
            assert_eq!(carrier.is_some(), admitted, "{flags:?}");
        }
    }
}

fn fixture(
    placements: &[(u32, Option<[[f64; 4]; 4]>)],
    context: Option<[[f64; 4]; 4]>,
    extended: bool,
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignComponentOccurrence>,
) {
    reference_fixture(placements, context, extended, false)
}

fn reference_fixture(
    placements: &[(u32, Option<[[f64; 4]; 4]>)],
    context: Option<[[f64; 4]; 4]>,
    extended: bool,
    typed: bool,
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignComponentOccurrence>,
) {
    flagged_fixture(placements, context, extended, typed, false)
}

fn flagged_fixture(
    placements: &[(u32, Option<[[f64; 4]; 4]>)],
    context: Option<[[f64; 4]; 4]>,
    extended: bool,
    typed: bool,
    flagged: bool,
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignComponentOccurrence>,
) {
    let relation_type = typed.then_some("2D6E13A1-BBEF-4FB3-9277-00D99F634136");
    let mut bytes = Vec::new();
    header(&mut bytes, b"731", 900);
    if flagged {
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&[0; 4]);
    } else {
        bytes.extend_from_slice(&[0; 10]);
    }
    optional_reference(
        &mut bytes,
        305,
        typed.then_some("71BBEDD5-81F8-4585-816B-05908C207204"),
    );
    bytes.extend_from_slice(&u32::try_from(placements.len()).unwrap().to_le_bytes());
    for (relation, matrix) in placements {
        optional_reference(&mut bytes, u64::from(*relation), relation_type);
        placement(&mut bytes, *matrix);
    }
    let relations = if placements.len() == 2 {
        vec![700, 701]
    } else {
        vec![700]
    };
    let pairs = if placements.is_empty() {
        &[][..]
    } else {
        relations.as_slice()
    };
    bytes.extend_from_slice(&u32::try_from(pairs.len()).unwrap().to_le_bytes());
    for relation in pairs {
        optional_reference(
            &mut bytes,
            4_294_967_301,
            typed.then_some("2E3AC990-483D-4A55-8662-C064B976A957"),
        );
        optional_reference(&mut bytes, u64::from(*relation), relation_type);
    }
    bytes.extend_from_slice(&u32::try_from(pairs.len()).unwrap().to_le_bytes());
    for relation in pairs {
        optional_reference(&mut bytes, u64::from(*relation), relation_type);
    }
    bytes.extend_from_slice(&[0; 4]);
    optional_reference(&mut bytes, 700, relation_type);
    bytes.push(1);
    placement(&mut bytes, context);
    crate::test_support::lp_utf16(&mut bytes, TRAILER);
    bytes.extend_from_slice(&[0; 3]);
    let prefix_len = u64::try_from(bytes.len()).unwrap();
    bytes.extend_from_slice(&u32::try_from(relations.len()).unwrap().to_le_bytes());
    for relation in &relations {
        optional_reference(&mut bytes, u64::from(*relation), relation_type);
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    crate::test_support::lp_utf16(&mut bytes, "DerivedInstance");
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::DerivedInstance,
        900,
    )
    .unwrap();
    let stride = if typed { 51 } else { 11 };
    scope
        .try_edit(|draft| {
            draft.reference_count_offset = prefix_len;
            draft.reference_members = cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                relations
                    .iter()
                    .enumerate()
                    .map(
                        |(ordinal, value)| cadmpeg_f3d_native::records::identity::Located {
                            value: *value,
                            offset: prefix_len + 5 + stride * u64::try_from(ordinal).unwrap(),
                        },
                    )
                    .collect(),
            );
            draft.kind_offset = prefix_len + 12 + stride * u64::try_from(relations.len()).unwrap();
            draft.paired_byte_offset = draft.kind_offset + if typed { 252 } else { 128 };
            draft.frame_length = draft.paired_byte_offset;
            draft.layout_fixture_tail();
            if typed {
                draft.feature_ordinal_offset = draft.paired_byte_offset - 196;
            }
        })
        .unwrap();
    scope.class_tag = "731".to_owned().try_into().unwrap();
    scope.paired_class_tag = "732".to_owned().try_into().unwrap();
    bytes.resize(usize::try_from(scope.paired_byte_offset()).unwrap(), 0);
    let ordinal_at = usize::try_from(scope.feature_ordinal_offset()).unwrap();
    bytes[ordinal_at..ordinal_at + 4].copy_from_slice(&1u32.to_le_bytes());
    header(&mut bytes, b"732", 900);
    let mut occurrences = Vec::new();
    for (ordinal, relation) in relations.into_iter().enumerate() {
        let at = bytes.len();
        header(&mut bytes, b"733", relation);
        bytes.extend_from_slice(&[0; 10]);
        optional_reference(
            &mut bytes,
            800 + u64::try_from(ordinal).unwrap(),
            typed.then_some("CE2913AA-CFE0-4F04-9102-24424ED3BCFA"),
        );
        bytes.extend_from_slice(if extended {
            &[1, 0, 0][..]
        } else {
            &[0, 0][..]
        });
        optional_reference(
            &mut bytes,
            1000 + u64::try_from(ordinal).unwrap(),
            typed.then_some("6CCF41D5-40BE-48ED-A834-18F3EAED6C57"),
        );
        bytes.push(0);
        optional_reference(
            &mut bytes,
            900,
            typed.then_some("66E375EA-40F1-4115-8D83-0F23DD30593E"),
        );
        assert_eq!(
            bytes.len() - at,
            if typed {
                if extended {
                    178
                } else {
                    177
                }
            } else if extended {
                58
            } else {
                57
            }
        );
        header(&mut bytes, b"736", relation);
        let key = if ordinal == 0 {
            OCCURRENCE
        } else {
            "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff"
        };
        occurrences.push(DesignComponentOccurrence::try_new(cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrenceDraft {
            id:format!("f3d:Design/BulkStream.dat:design-component-occurrence#{}",800+ordinal),class_tag:"734".to_owned().try_into().unwrap(),record_index:800+u32::try_from(ordinal).unwrap(),byte_offset:0,component_record_index:305,component_guid:COMPONENT.to_owned().try_into().unwrap(),occurrence_guid:key.to_owned().try_into().unwrap(),placement:cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrencePlacement::Explicit {
                ordinal:std::num::NonZeroU32::MIN,transform:IDENTITY.try_into().unwrap(),
            },owner_entity:0,
        }).unwrap());
    }
    header(&mut bytes, b"735", 1002);
    (bytes, scope, occurrences)
}

fn header(bytes: &mut Vec<u8>, tag: &[u8; 3], record: u32) {
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(tag);
    bytes.extend_from_slice(&record.to_le_bytes());
}
fn placement(bytes: &mut Vec<u8>, matrix: Option<[[f64; 4]; 4]>) {
    match matrix {
        None => bytes.push(1),
        Some(matrix) => {
            bytes.push(0);
            for value in matrix.into_iter().flatten() {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
}

fn set_construction(
    scope: &mut DesignParameterScope,
    construction: DesignDerivedInstanceConstruction,
) {
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::DerivedInstance(
        slot,
    ) = scope.payload_mut()
    {
        *slot = Some(construction);
    }
}

fn local_paths(
    occurrences: &[DesignComponentOccurrence],
    projection: &crate::design::components::LocalComponentProjection,
    scopes: &[DesignParameterScope],
) -> crate::design::components::paths::LocalOccurrencePaths {
    crate::design::components::paths::LocalOccurrencePaths::new(
        occurrences,
        &[],
        &projection.definitions,
        &projection.occurrences,
        scopes,
    )
}

#[test]
fn a_reference_guid_budget_refusal_is_not_a_native_form_fallback() {
    let (bytes, scope, occurrences) = reference_fixture(&[(700, None)], None, false, true);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let error = construction(&ctx, &bytes, &records, &scope, &occurrences).unwrap_err();
    assert!(matches!(error, cadmpeg_core::CodecError::ResourceLimit(_)));
}

#[test]
fn centimetre_overflow_retains_native_membership_and_can_use_a_finite_carrier() {
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
    };
    let mut large = IDENTITY;
    large[0][3] = 1.0e308;
    for (carrier_matrix, count, current, code) in [
        (
            large,
            0,
            false,
            crate::loss::F3dLossCode::FeatureDerivedInstancePlacementUnrepresentable,
        ),
        (
            IDENTITY,
            1,
            false,
            crate::loss::F3dLossCode::FeatureDerivedInstanceCarrierPlacementAssumed,
        ),
        (
            large,
            2,
            true,
            crate::loss::F3dLossCode::FeatureDerivedInstancePlacementUnrepresentable,
        ),
    ] {
        let (bytes, mut scope, _) = fixture(&[(700, Some(large))], None, false);
        let mut occurrences =
            [
                DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
                    id: "f3d:Design/BulkStream.dat:design-component-occurrence#800".into(),
                    class_tag: "734".to_owned().try_into().unwrap(),
                    record_index: 800,
                    byte_offset: 0,
                    component_record_index: 305,
                    component_guid: COMPONENT.to_owned().try_into().unwrap(),
                    occurrence_guid: OCCURRENCE.to_owned().try_into().unwrap(),
                    placement: DesignComponentOccurrencePlacement::Explicit {
                        ordinal: std::num::NonZeroU32::MIN,
                        transform: carrier_matrix.try_into().unwrap(),
                    },
                    owner_entity: 0,
                })
                .unwrap(),
            ];
        if current {
            occurrences[0].current_pose = Some(
                json::from_value(cadmpeg_core::json!({
                    "carrier_record_index": 1200
                }))
                .unwrap(),
            );
        }
        let construction = read(&bytes, &scope, &occurrences).unwrap();
        assert_eq!(construction.placements[0].placement.value()[0][3], 1.0e308);
        set_construction(&mut scope, construction);
        let mut components = BTreeMap::new();
        if current {
            use crate::design::decode::components::{ComponentDefinition, StreamComponents};
            components.insert(
                "f3d:Design/BulkStream.dat".to_owned(),
                StreamComponents {
                    roots: BTreeMap::from([
                        (
                            305,
                            ComponentDefinition {
                                root_entity: 1,
                                context_uuid: COMPONENT.to_owned().try_into().unwrap(),
                                name: None,
                            },
                        ),
                        (
                            306,
                            ComponentDefinition {
                                root_entity: 0,
                                context_uuid: "99999999-2222-4333-8444-555555555555"
                                    .to_owned()
                                    .try_into()
                                    .unwrap(),
                                name: None,
                            },
                        ),
                    ]),
                    root_component: Some(306),
                    ..StreamComponents::default()
                },
            );
        }
        let projection = crate::design::components::project_local_components(
            &crate::design::components::LocalComponentSources {
                scopes: std::slice::from_ref(&scope),
                occurrences: &occurrences,
                paths: &[],
                components: &components,
                body_bindings: &[],
                bodies: Some(&BTreeSet::new()),
                hidden_bodies: None,
                limits: cadmpeg_core::decode::ResourceLimits::default(),
            },
        )
        .unwrap();
        assert_eq!(projection.occurrences.len(), count);
        assert!(projection
            .losses
            .iter()
            .any(|loss| loss.code == code.kind()));
        let paths = local_paths(&occurrences, &projection, &[]);
        let mut held = [scope.clone()];
        let losses = crate::design::components::placed::tests::placed(
            &mut held,
            &paths,
            &projection.occurrences,
        );
        let placed = held[0].placed_occurrences.as_ref().unwrap();
        if count == 0 {
            assert!(placed.occurrences.is_empty());
            assert!(!placed.complete());
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::FeatureDerivedInstanceSourcesUnresolved.kind()
            );
        } else {
            let selected = projection
                .occurrences
                .iter()
                .find(|occurrence| {
                    occurrence
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str)
                        == Some(occurrences[0].id.as_str())
                })
                .unwrap();
            assert_eq!(
                placed.occurrences.as_slice(),
                std::slice::from_ref(&selected.id)
            );
            assert!(placed.complete());
            assert!(losses.is_empty());
        }
    }
}
