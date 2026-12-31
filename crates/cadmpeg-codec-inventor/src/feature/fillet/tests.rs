// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::tests::{reference, reference_list, test_feature, test_property};
use crate::pmdc::PmDcU32List;
use crate::test_support::property_by_reference;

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
    operands(source, corner, property_by_reference(properties), |_| {
        Length::new(length)
    })
}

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
    operands(source, false, property_by_reference(properties), |r| {
        Length::new(if r.index() == 50 { 2.0 } else { 3.0 })
    })
}

#[test]
fn fillet_operands_omit_an_edge_set_whose_items_are_all_empty() {
    let (source, properties) = two_set_fixture(&[vec![], vec![]]);
    let read = read_two(&source, &properties).expect("the first set closes the fillet");
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].radius.get(), 2.0);
    assert_eq!(
        edge_set_summary(&source, property_by_reference(&properties)).0,
        1
    );
}

#[test]
fn fillet_operands_keep_the_listed_items_of_a_partly_empty_set() {
    let (source, properties) = two_set_fixture(&[vec![9], vec![]]);
    let read = read_two(&source, &properties).expect("partly empty set");
    assert_eq!(read.len(), 2);
    assert_eq!(
        edge_set_summary(&source, property_by_reference(&properties)),
        (0, vec![false, true], true)
    );
    let collection =
        property_by_reference(&properties)(reference(10)).expect("second edge collection");
    assert_eq!(
        crate::feature::edge_selection::historical::sources(
            collection,
            property_by_reference(&properties),
            crate::feature::edge_selection::historical::EmptyItems::Skip,
        ),
        Some(vec![(reference(12), 9)])
    );
    assert_eq!(
        crate::feature::edge_selection::historical::sources(
            collection,
            property_by_reference(&properties),
            crate::feature::edge_selection::historical::EmptyItems::Reject,
        ),
        None
    );
}

#[test]
fn fillet_operands_refuse_a_fillet_without_listed_edges() {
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
    assert_eq!(
        edge_set_summary(&source, property_by_reference(&properties)),
        (2, Vec::new(), true)
    );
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

pub(crate) fn label(chamfer: bool) -> crate::label::PmDcFeatureLabel {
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
        crate::label::ClassId::try_from("0".repeat(32)).expect("root class"),
        &[101],
    ));
    let design = crate::design::DesignInventory {
        parameters: raw_parameters,
        model_roots: vec![root],
        brep_segments: vec![crate::design::scope::BrepSegmentName {
            display_name: "PmBRepSegment".into(),
            role: crate::design::scope::BrepSegmentRole::Document,
        }],
        ..crate::design::DesignInventory::default()
    };
    let sketch = crate::sketch::SketchInventory::default();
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
            property_by_reference(&inventory.properties)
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
            property_by_reference(&inventory.properties)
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
        property_by_reference(&inventory.properties)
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
    let (_, properties) = formless_fixture();
    let (source, _) = fixture();
    assert_eq!(
        read(&source, &properties, 2.5, false).err(),
        Some(NativeReason::Continuity)
    );
}

#[test]
fn corner_round_native_loss_emits_only_corner_round_code() {
    let corner_note = native_loss(NativeReason::Radius, true).expect("corner round loss");
    assert_eq!(
        corner_note.code.local_code(),
        "feature.sheet-metal-corner-round-operands-native"
    );
    assert!(native_loss(NativeReason::EmptyItems, true).is_some());
    assert!(native_loss(NativeReason::EmptyItems, false).is_none());

    let fillet_note = native_loss(NativeReason::Radius, false).expect("fillet loss");
    assert_eq!(
        fillet_note.code.local_code(),
        "feature.fillet-operands-native"
    );

    let source = crate::feature::tests::test_feature(100, 16, &[]);
    let label =
        crate::feature::tests::test_label(100, 1, crate::feature::CORNER_ROUND_CLASS_ID, &[42]);
    let inventory = crate::feature::FeatureInventory {
        features: vec![source.clone()],
        labels: vec![label.clone()],
        ..crate::feature::FeatureInventory::default()
    };
    let node = crate::feature::node::Node::feature(&source.identity, source.id(), 0, Some(&label))
        .expect("node");
    let nodes = [node];
    let nodes = crate::feature::node::Nodes {
        nodes: &nodes,
        operations: &crate::feature::operation::NO_OPERATIONS,
    };
    let kinds = crate::feature::sheet_metal::native_kind_losses(&inventory, nodes);
    assert!(
        kinds.iter().all(|loss| {
            loss.code.local_code() != "feature.sheet-metal-corner-round-operands-native"
        }),
        "native_kind_losses must not double-count corner rounds: {kinds:?}"
    );
}
