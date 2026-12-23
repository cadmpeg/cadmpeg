// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::tests::{reference, reference_list, test_feature, test_property};
use crate::pmdc::PmDcU32List;

pub(crate) fn fixture() -> (PmDcFeature, Vec<PmDcFeatureProperty>) {
    (
        test_feature(100, 16, &[(0, 2), (11, 1)]),
        vec![
            test_property(
                1,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Fillet,
                    type_value: 2,
                    value: 0,
                },
            ),
            test_property(
                2,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::FilletEdgeSets,
                    items: reference_list(&[4]),
                },
            ),
            test_property(
                3,
                PmDcFeaturePropertyKind::FilletEdgeSet {
                    edges: reference(5),
                    radius: reference(50),
                    selection: reference(6),
                    continuity: reference(7),
                    option: None,
                },
            ),
            test_property(
                4,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::EdgeCollection,
                    items: reference_list(&[8]),
                },
            ),
            test_property(
                5,
                PmDcFeaturePropertyKind::WideEnumeration {
                    type_value: 4,
                    value: 0,
                },
            ),
            test_property(
                6,
                PmDcFeaturePropertyKind::Boolean {
                    name: String::new(),
                    name_value: 0,
                    value: false,
                },
            ),
            test_property(
                7,
                PmDcFeaturePropertyKind::EdgeItem {
                    index_references: PmDcU32List::new(
                        2,
                        Some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                        vec![9],
                    )
                    .expect("index list"),
                    index_reference_value: -1,
                    value: 0,
                },
            ),
        ],
    )
}

fn read<'a>(
    source: &PmDcFeature,
    properties: &'a [PmDcFeatureProperty],
    length: f64,
    corner: bool,
) -> Result<Vec<Operand<'a>>, NativeReason> {
    operands(
        source,
        corner,
        |r| {
            properties
                .iter()
                .find(|p| Some(p.identity.record_ordinal) == r.record_ordinal())
        },
        |_| Length::new(length),
    )
}

#[test]
fn fillet_operands_keep_each_constant_radius_edge_set() {
    let (source, mut properties) = fixture();
    change(&mut properties[1], |kind| {
        if let PmDcFeaturePropertyKind::References { items, .. } = kind {
            *items = reference_list(&[4, 9]);
        }
    });
    let mut second = properties[2].clone();
    second.identity.record_ordinal = 8;
    change(&mut second, |kind| {
        if let PmDcFeaturePropertyKind::FilletEdgeSet { radius, .. } = kind {
            *radius = reference(51);
        }
    });
    properties.push(second);
    let expected = operands(
        &source,
        false,
        |r| {
            properties
                .iter()
                .find(|p| Some(p.identity.record_ordinal) == r.record_ordinal())
        },
        |r| Length::new(if r.index() == 50 { 2.0 } else { 3.0 }),
    )
    .expect("two sets");
    assert_eq!(
        expected
            .iter()
            .map(|set| set.radius.get())
            .collect::<Vec<_>>(),
        vec![2.0, 3.0]
    );
    assert_eq!(expected.len(), 2);
}

#[test]
fn fillet_first_refusal_and_loss_cover_each_operand_check() {
    for reason in [
        NativeReason::Slots,
        NativeReason::Law,
        NativeReason::Slot(1),
        NativeReason::Slot(10),
        NativeReason::Sets,
        NativeReason::Set,
        NativeReason::Selection,
        NativeReason::Continuity,
        NativeReason::Option,
        NativeReason::Edges,
        NativeReason::EmptyItems,
        NativeReason::Radius,
    ] {
        let (mut source, mut properties) = fixture();
        let mut radius = 2.0;
        match reason {
            NativeReason::Slots => source = test_feature(100, 0, &[]),
            NativeReason::Law => {
                change(&mut properties[0], |kind| {
                    if let PmDcFeaturePropertyKind::Enumeration { value, .. } = kind {
                        *value = 1;
                    }
                });
            }
            NativeReason::Slot(slot) => {
                source = test_feature(100, 16, &[(0, 2), (11, 1), (slot, 6)]);
            }
            NativeReason::Sets => {
                change(&mut properties[1], |kind| {
                    if let PmDcFeaturePropertyKind::References { items, .. } = kind {
                        *items = reference_list(&[]);
                    }
                });
            }
            NativeReason::Set => {
                properties.remove(2);
            }
            NativeReason::Selection => {
                change(&mut properties[4], |kind| {
                    if let PmDcFeaturePropertyKind::WideEnumeration { value, .. } = kind {
                        *value = 1;
                    }
                });
            }
            NativeReason::Continuity => {
                change(&mut properties[2], |kind| {
                    if let PmDcFeaturePropertyKind::FilletEdgeSet { continuity, .. } = kind {
                        *continuity = reference(0);
                    }
                });
            }
            NativeReason::Option => {
                change(&mut properties[2], |kind| {
                    if let PmDcFeaturePropertyKind::FilletEdgeSet { option, .. } = kind {
                        *option = Some(reference(6));
                    }
                });
            }
            NativeReason::Edges => {
                properties.remove(3);
            }
            NativeReason::EmptyItems => {
                change(&mut properties[6], |kind| {
                    if let PmDcFeaturePropertyKind::EdgeItem {
                        index_references, ..
                    } = kind
                    {
                        *index_references = PmDcU32List::new(2, None, vec![]).expect("empty list");
                    }
                });
            }
            NativeReason::Radius => radius = 0.0,
            NativeReason::Result
            | NativeReason::VariableSets
            | NativeReason::VariableSet
            | NativeReason::VariableControl
            | NativeReason::VariableControls
            | NativeReason::VariableEmptyEdge
            | NativeReason::StationCount
            | NativeReason::StationPoint
            | NativeReason::StationRadius
            | NativeReason::StationEdge
            | NativeReason::ChainOrder => panic!("unexpected branch"),
        }
        assert_eq!(
            read(&source, &properties, radius, false).err(),
            Some(reason)
        );
        assert_eq!(
            reason.note().code.local_code(),
            "feature.fillet-operands-native"
        );
        assert!(reason
            .note()
            .message
            .starts_with("Retained Inventor fillet natively:"));
    }
    assert!(NativeReason::Result.note().message.contains("result-body"));
    let messages = [
        NativeReason::VariableSets,
        NativeReason::VariableSet,
        NativeReason::VariableControl,
        NativeReason::VariableControls,
        NativeReason::VariableEmptyEdge,
        NativeReason::StationCount,
        NativeReason::StationPoint,
        NativeReason::StationRadius,
        NativeReason::StationEdge,
        NativeReason::ChainOrder,
    ]
    .map(|reason| reason.note().message);
    assert!(messages
        .iter()
        .all(|message| message.contains("variable-radius")));
    assert_eq!(
        messages
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        messages.len()
    );
}

#[test]
fn fillet_fifth_reference_and_continuity_require_the_exact_controls() {
    let (source, mut properties) = fixture();
    for option in [
        None,
        Some(reference(0)),
        Some(reference(7)),
        Some(reference(6)),
    ] {
        change(&mut properties[2], |kind| {
            if let PmDcFeaturePropertyKind::FilletEdgeSet { option: actual, .. } = kind {
                *actual = option;
            }
        });
        assert_eq!(
            read(&source, &properties, 2.0, false).is_ok(),
            option != Some(reference(6))
        );
    }
    properties.push(test_property(
        9,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: true,
        },
    ));
    change(&mut properties[2], |kind| {
        if let PmDcFeaturePropertyKind::FilletEdgeSet { option, .. } = kind {
            *option = Some(reference(10));
        }
    });
    assert_eq!(
        read(&source, &properties, 2.0, false).err(),
        Some(NativeReason::Option)
    );
    change(&mut properties[2], |kind| {
        if let PmDcFeaturePropertyKind::FilletEdgeSet {
            option, continuity, ..
        } = kind
        {
            *option = None;
            *continuity = reference(0);
        }
    });
    assert_eq!(
        read(&source, &properties, 2.0, false).err(),
        Some(NativeReason::Continuity)
    );
    assert!(read(&source, &properties, 2.0, true).is_ok());
}

/// Fixture with a second edge set. Its collection holds one item for each given
/// index-reference list.
fn two_set_fixture(second_items: &[Vec<u32>]) -> (PmDcFeature, Vec<PmDcFeatureProperty>) {
    let (source, mut properties) = fixture();
    change(&mut properties[1], |kind| {
        if let PmDcFeaturePropertyKind::References { items, .. } = kind {
            *items = reference_list(&[4, 9]);
        }
    });
    let mut second = properties[2].clone();
    second.identity.record_ordinal = 8;
    change(&mut second, |kind| {
        if let PmDcFeaturePropertyKind::FilletEdgeSet { radius, edges, .. } = kind {
            *radius = reference(51);
            *edges = reference(10);
        }
    });
    properties.push(second);
    let members = (0..second_items.len())
        .map(|n| u32::try_from(12 + n).expect("small"))
        .collect::<Vec<_>>();
    properties.push(test_property(
        9,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::EdgeCollection,
            items: reference_list(&members),
        },
    ));
    for (n, values) in second_items.iter().enumerate() {
        properties.push(test_property(
            u32::try_from(11 + n).expect("small"),
            PmDcFeaturePropertyKind::EdgeItem {
                index_references: PmDcU32List::new(
                    2,
                    if values.is_empty() {
                        None
                    } else {
                        Some(crate::pmdc::PmDcListMetadata::U32([1, 0]))
                    },
                    values.clone(),
                )
                .expect("index list"),
                index_reference_value: -1,
                value: 0,
            },
        ));
    }
    (source, properties)
}

fn read_two<'a>(
    source: &PmDcFeature,
    properties: &'a [PmDcFeatureProperty],
) -> Result<Vec<Operand<'a>>, NativeReason> {
    operands(
        source,
        false,
        |r| {
            properties
                .iter()
                .find(|p| Some(p.identity.record_ordinal) == r.record_ordinal())
        },
        |r| Length::new(if r.index() == 50 { 2.0 } else { 3.0 }),
    )
}

fn property_at<'a>(
    properties: &'a [PmDcFeatureProperty],
) -> impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty> {
    move |r| {
        properties
            .iter()
            .find(|p| Some(p.identity.record_ordinal) == r.record_ordinal())
    }
}

#[test]
fn fillet_operands_omit_an_edge_set_whose_items_are_all_empty() {
    let (source, properties) = two_set_fixture(&[vec![], vec![]]);
    let read = read_two(&source, &properties).expect("the first set closes the fillet");
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].radius.get(), 2.0);
    assert_eq!(empty_sets(&source, property_at(&properties)), 1);
}

#[test]
fn fillet_operands_keep_an_edge_set_with_listed_items() {
    let (source, properties) = two_set_fixture(&[vec![9]]);
    let read = read_two(&source, &properties).expect("two listed sets");
    assert_eq!(read.len(), 2);
    assert_eq!(empty_sets(&source, property_at(&properties)), 0);
}

#[test]
fn fillet_operands_keep_the_listed_items_of_a_partly_empty_set() {
    // One empty and one listed item in the same set: the empty item selects no edge.
    let (source, properties) = two_set_fixture(&[vec![9], vec![]]);
    let read = read_two(&source, &properties).expect("partly empty set");
    assert_eq!(read.len(), 2);
    assert_eq!(empty_sets(&source, property_at(&properties)), 0);
    assert_eq!(
        listed_set_forms(&source, property_at(&properties)),
        vec![false, true]
    );
    let collection = property_at(&properties)(reference(10)).expect("second edge collection");
    assert_eq!(
        crate::feature::edge_selection::historical::listed_sources(
            collection,
            property_at(&properties)
        ),
        Some(vec![(11, 9)])
    );
    assert_eq!(
        crate::feature::edge_selection::historical::selection_sources(
            collection,
            property_at(&properties)
        ),
        None
    );
}

#[test]
fn fillet_operands_refuse_a_fillet_without_listed_edges() {
    // Every set is empty.
    let (source, mut properties) = two_set_fixture(&[vec![]]);
    change(&mut properties[6], |kind| {
        if let PmDcFeaturePropertyKind::EdgeItem {
            index_references, ..
        } = kind
        {
            *index_references = PmDcU32List::new(2, None, vec![]).expect("empty list");
        }
    });
    assert_eq!(
        read_two(&source, &properties).err(),
        Some(NativeReason::EmptyItems)
    );
    assert_eq!(empty_sets(&source, property_at(&properties)), 2);
    assert!(listed_set_forms(&source, property_at(&properties)).is_empty());
}

#[test]
fn fillet_empty_edge_set_keeps_the_selection_and_radius_checks() {
    let (source, mut properties) = two_set_fixture(&[vec![]]);
    change(&mut properties[7], |kind| {
        if let PmDcFeaturePropertyKind::FilletEdgeSet { selection, .. } = kind {
            *selection = reference(8);
        }
    });
    assert_eq!(
        read_two(&source, &properties).err(),
        Some(NativeReason::Selection)
    );
    let (source, properties) = two_set_fixture(&[vec![]]);
    let zero = operands(&source, false, property_at(&properties), |r| {
        Length::new(if r.index() == 50 { 2.0 } else { 0.0 })
    });
    assert_eq!(zero.err(), Some(NativeReason::Radius));
}

fn change(property: &mut PmDcFeatureProperty, edit: impl FnOnce(&mut PmDcFeaturePropertyKind)) {
    let mut kind = property.kind.clone();
    edit(&mut kind);
    *property = test_property(property.identity.record_ordinal, kind);
}

pub(crate) fn parameter(
    ordinal: u32,
    value: crate::design::ParameterValue,
) -> (crate::design::PmDcParameter, crate::design::ReadParameter) {
    let raw = crate::feature::tests::raw_parameter(ordinal);
    let neutral = crate::feature::tests::neutral_parameter(&raw, value);
    (raw, neutral)
}

pub(crate) fn label(chamfer: bool) -> crate::feature::PmDcFeatureLabel {
    crate::feature::tests::test_label(
        100,
        1,
        if chamfer {
            crate::feature::CHAMFER_CLASS_ID
        } else {
            crate::feature::FILLET_CLASS_ID
        },
        &[],
    )
}

#[test]
fn fillet_first_refusal_diagnostics_keep_the_existing_empty_item_charge() {
    assert!(native_loss(NativeReason::EmptyItems, false).is_none());
    let corner = native_loss(NativeReason::EmptyItems, true).expect("corner first refusal");
    assert_eq!(corner.code.local_code(), "feature.fillet-operands-native");
    assert!(corner.message.contains("index-reference list is empty"));
    assert!(native_loss(NativeReason::Result, false)
        .expect("result refusal")
        .message
        .contains("result-body"));
}

pub(crate) fn project_native_fixture(
    source: PmDcFeature,
    properties: Vec<PmDcFeatureProperty>,
    chamfer: bool,
) -> crate::feature::FeatureProjection {
    let inventory = crate::feature::FeatureInventory {
        features: vec![source],
        properties,
        labels: vec![label(chamfer)],
        ..Default::default()
    };
    project_inventory_fixture(inventory, Vec::new(), &[])
}

/// Projects an inventory through the whole feature projection. The raw
/// parameters join the document, and the neutral parameters carry their values.
pub(crate) fn project_inventory_fixture(
    mut inventory: crate::feature::FeatureInventory,
    raw_parameters: Vec<crate::design::PmDcParameter>,
    parameters: &[crate::design::ReadParameter],
) -> crate::feature::FeatureProjection {
    let source = inventory.features[0].clone();
    let root = crate::record_identity::Located::new(
        crate::design::scope::PmDcModelRootPayload {
            save_version_major: 19,
            header_value: 0,
            header_id: 0,
            next: reference(0),
            flags: 0x40,
            flags_extension: None,
            identifier: "0".repeat(32),
            name: String::new(),
            members: reference_list(&[]),
            values: vec![0; 15],
            identifiers: Vec::new(),
            parameter_table: reference(0),
            brep_segment: "PmBRepSegment".into(),
            scale: cadmpeg_ir::scalar::FiniteReal::ZERO,
            terminal_value: 0,
            trailing_value: None,
        },
        crate::record_identity::RecordTypeId::from_bytes(crate::design::scope::MODEL_ROOT_TYPE),
        source.identity.segment_token.clone(),
        0,
    );
    inventory.labels.push(crate::feature::tests::test_label(
        0,
        0,
        crate::feature::ClassId::try_from("0".repeat(32)).expect("root class"),
        &[101],
    ));
    let design = crate::design::DesignInventory {
        parameters: raw_parameters,
        expressions: Vec::new(),
        units: Vec::new(),
        parameter_tables: Vec::new(),
        model_roots: vec![root],
        brep_segments: vec![crate::design::scope::BrepSegmentName {
            display_name: "PmBRepSegment".into(),
            role: crate::design::scope::BrepSegmentRole::Document,
        }],
        issues: Vec::new(),
        opaque_base_units: std::collections::HashMap::default(),
        assembly: crate::design::AssemblyDesignRecords::default(),
        display_units: crate::design::DocumentDisplayUnits::default(),
    };
    let sketch = crate::sketch::SketchInventory {
        projection_links: Vec::new(),
        edge_items: Vec::new(),
        selector_sources: Vec::new(),
        sketches: Vec::new(),
        entities: Vec::new(),
        transforms: Vec::new(),
        directions: Vec::new(),
        constraints: Vec::new(),
        text_members: Vec::new(),
        issues: Vec::new(),
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("projection context");
    crate::feature::project(
        &ctx,
        &inventory,
        &design,
        &sketch,
        &crate::sketch::spatial::Inventory::default(),
        parameters,
        &crate::feature::ProjectedSketches {
            sketches: &[],
            entities: &[],
            open_sketches: &[],
            open_entities: &[],
            profile_bodies: &[],
            result_model: None,
            result_states: None,
        },
    )
    .expect("native feature projection")
}

#[test]
fn fillet_projection_emits_the_first_refusal_loss() {
    let (source, mut properties) = fixture();
    change(&mut properties[0], |kind| {
        if let PmDcFeaturePropertyKind::Enumeration { value, .. } = kind {
            *value = 1;
        }
    });
    let projected = project_native_fixture(source, properties, false);
    assert_eq!(projected.nodes.len(), 1);
    let [loss] = projected.edge_treatment_losses.as_slice() else {
        panic!("one fillet refusal loss")
    };
    assert_eq!(
        loss.code,
        crate::loss::InventorLossCode::FeatureFilletOperandsNative
            .note("refusal")
            .code
    );
    assert_eq!(loss.code.local_code(), "feature.fillet-operands-native");
    assert!(loss.message.contains("slot 11"));
}

#[test]
fn explicit_edge_controls_require_each_pinned_boolean_and_qualified_reference() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("context");
    for coupled in [false, true] {
        let (mut inventory, _) =
            crate::feature::edge_selection::historical::tests::fixture(&ctx, false);
        for ordinal in [80, 83] {
            inventory
                .properties
                .iter_mut()
                .find(|p| p.identity.record_ordinal == ordinal)
                .expect("control")
                .edit(|payload| {
                    if let PmDcFeaturePropertyKind::Boolean { value, .. } = &mut payload.kind {
                        *value = coupled;
                    }
                });
        }
        assert!(explicit_selection_controls(
            &inventory.features[0],
            !coupled,
            |r| {
                inventory
                    .properties
                    .iter()
                    .find(|p| Some(p.identity.record_ordinal) == r.record_ordinal())
            }
        ));
    }
    for position in [0, 1, 2, 4] {
        let (mut inventory, _) =
            crate::feature::edge_selection::historical::tests::fixture(&ctx, false);
        inventory
            .properties
            .iter_mut()
            .find(|p| p.identity.record_ordinal == 80 + position)
            .expect("control")
            .edit(|payload| {
                if let PmDcFeaturePropertyKind::Boolean { value, .. } = &mut payload.kind {
                    *value = !*value;
                }
            });
        assert!(!explicit_selection_controls(
            &inventory.features[0],
            false,
            |r| {
                inventory
                    .properties
                    .iter()
                    .find(|p| Some(p.identity.record_ordinal) == r.record_ordinal())
            }
        ));
    }
    let (mut inventory, _) =
        crate::feature::edge_selection::historical::tests::fixture(&ctx, false);
    inventory.features[0].edit(|payload| {
        let mut references = payload.properties.references().to_vec();
        references[2] =
            PmDcReference::new(references[2].index(), false).expect("unqualified reference");
        payload.properties = crate::pmdc::PmDcReferenceList::new(
            2,
            Some(crate::pmdc::PmDcListMetadata::U32([16, 0])),
            references,
        )
        .expect("slots");
    });
    assert!(!explicit_selection_controls(
        &inventory.features[0],
        false,
        |r| {
            inventory
                .properties
                .iter()
                .find(|p| Some(p.identity.record_ordinal) == r.record_ordinal())
        }
    ));
}

#[test]
fn legacy_normal_fillet_accepts_its_false_fifth_control() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("context");
    let (mut inventory, _) =
        crate::feature::edge_selection::historical::tests::fixture(&ctx, false);
    inventory
        .properties
        .iter_mut()
        .find(|p| p.identity.record_ordinal == 83)
        .expect("fifth control")
        .edit(|payload| {
            if let PmDcFeaturePropertyKind::Boolean { value, .. } = &mut payload.kind {
                *value = false;
            }
        });
    assert!(explicit_selection_controls(
        &inventory.features[0],
        false,
        |r| inventory
            .properties
            .iter()
            .find(|p| Some(p.identity.record_ordinal) == r.record_ordinal())
    ));
}

/// A segment-major-10 fillet: ten slots, the edge sets in slot 0, no fillet
/// form, and an edge set without a continuity reference.
fn formless_fixture() -> (PmDcFeature, Vec<PmDcFeatureProperty>) {
    let (_, mut properties) = fixture();
    change(&mut properties[2], |kind| {
        if let PmDcFeaturePropertyKind::FilletEdgeSet { continuity, .. } = kind {
            *continuity = reference(0);
        }
    });
    (
        crate::feature::tests::test_feature_at(10, 100, 10, &[(0, 2)]),
        properties,
    )
}

#[test]
fn a_segment_major_10_fillet_reads_its_constant_radius_without_a_form_slot() {
    let (source, properties) = formless_fixture();
    let sets = read(&source, &properties, 2.5, false).expect("segment-major-10 fillet");
    assert_eq!(sets.len(), 1);
    assert!(sets[0].direct);
    assert!((sets[0].radius.get() - 2.5).abs() < f64::EPSILON);
}

#[test]
fn a_segment_major_10_fillet_requires_ten_slots_and_null_slots_1_and_9() {
    let (_, properties) = formless_fixture();
    let long = crate::feature::tests::test_feature_at(10, 100, 15, &[(0, 2)]);
    assert_eq!(
        read(&long, &properties, 2.5, false).err(),
        Some(NativeReason::Slots)
    );
    let filled = crate::feature::tests::test_feature_at(10, 100, 10, &[(0, 2), (9, 3)]);
    assert_eq!(
        read(&filled, &properties, 2.5, false).err(),
        Some(NativeReason::Slot(9))
    );
    // Other segment major versions keep the continuity check.
    let (_, properties) = formless_fixture();
    let (source, _) = fixture();
    assert_eq!(
        read(&source, &properties, 2.5, false).err(),
        Some(NativeReason::Continuity)
    );
}
