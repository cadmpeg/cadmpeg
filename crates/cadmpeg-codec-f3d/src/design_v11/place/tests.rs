// SPDX-License-Identifier: Apache-2.0

use super::super::body::tests::{noted_with, occurrence, scope, Document};
use super::*;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignPlacedOccurrences;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_ir::design::container::Rollback;
use cadmpeg_ir::ids::OccurrenceId;

fn placing(kind: DesignFeatureKind, keys: &[&str], unjoined: &[u64]) -> DesignParameterScope {
    let mut scope = scope(kind);
    scope.placed_occurrences = Some(DesignPlacedOccurrences {
        occurrences: keys.iter().map(|key| occurrence(key)).collect(),
        unjoined: unjoined.to_vec(),
        mirror_seed: None,
    });
    scope
}

fn kind(settings: &NativeOptions) -> &str {
    let Some(NativeOption::Text(Dimension::Literal(kind))) =
        settings.get(&cadmpeg_ir::codec_name!("f3d:item_kind"))
    else {
        panic!("expected the item kind")
    };
    kind.as_str()
}

fn set(operation: FeatureOperation) -> (Vec<OccurrenceId>, NativeOptions) {
    let FeatureOperation::PlaceSet(set) = operation else {
        panic!("expected a place set")
    };
    assert_eq!(kind(&set.source_settings), "DerivedInstance");
    (set.occurrences, set.native_options)
}

#[test]
fn a_copy_that_joins_no_occurrence_is_a_placement_with_its_stored_operands() {
    let mut scope = scope(DesignFeatureKind::CopyPaste);
    scope.occurrence_transfer_intent = Some(DesignOccurrenceTransferIntent {
        mode: DesignOccurrenceTransferMode::Copy,
        relation_record_index: Some(10),
        occurrence_record_index: Some(11),
        component_record_index: Some(12),
        source_owner_component_record_index: None,
        target_owner_collection_record_index: None,
        target_owner_component_record_index: Some(13),
        source_transform: Some(SketchPlacementMatrix::IDENTITY),
        target_transform: None,
    });
    let mut placed = scope.clone();
    let intent = placed.occurrence_transfer_intent.as_mut().unwrap();
    intent.target_transform = Some(SketchPlacementMatrix::IDENTITY);
    let placed = Document::new([placed]).occurrences(&["a"]).stated();
    assert!(placed.lost("the copied occurrence") && !placed.lost("the pasted placement"));

    let stated = Document::new([scope]).occurrences(&["a"]).stated();
    assert!(stated.lost("the copied occurrence") && stated.lost("the pasted placement"));
    assert!(stated.operation.places_occurrences());
    let FeatureOperation::Unresolved {
        family,
        native_options,
        source_settings,
    } = stated.operation
    else {
        panic!("expected an unresolved placement")
    };
    assert_eq!(family, OperationFamily::Place);
    assert!(source_settings.is_empty());
    for (key, value) in [
        (cadmpeg_ir::codec_name!("f3d:relation"), 10),
        (cadmpeg_ir::codec_name!("f3d:occurrence"), 11),
        (cadmpeg_ir::codec_name!("f3d:component"), 12),
        (cadmpeg_ir::codec_name!("f3d:target_owner"), 13),
    ] {
        assert_eq!(
            native_options.get(&key),
            Some(&NativeOption::Integer(Dimension::Literal(value)))
        );
    }
    assert!(native_options.contains_key(&cadmpeg_ir::codec_name!("f3d:source_transform_cm")));
    assert_eq!(native_options.len(), 5);
}

#[test]
fn a_transfer_joins_its_carrier_independently_of_creation_order() {
    use crate::tree::operand_keys::OperandKeys;
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    use cadmpeg_f3d_native::records::feature::new_component::DesignNewComponent;
    use cadmpeg_f3d_native::records::feature::occurrence_transfer::{
        DesignOccurrenceTransferIntent, DesignOccurrenceTransferMode,
    };
    use cadmpeg_ir::design::container::OrderedKind;
    use cadmpeg_ir::design::feature::FeatureDefinition;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};

    let stream = "f3d:Design/BulkStream.dat";
    let root = crate::tree::file_root_id();
    let occurrence_id = occurrence("a");
    let carrier_id = format!("{stream}:design-component-occurrence#300");
    let carrier = DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: carrier_id.clone(),
        class_tag: "300".to_owned().try_into().unwrap(),
        record_index: 12,
        byte_offset: 300,
        component_record_index: 44,
        component_guid: "11111111-2222-4333-8444-555555555555"
            .to_owned()
            .try_into()
            .unwrap(),
        occurrence_guid: "123".to_owned().try_into().unwrap(),
        placement: DesignComponentOccurrencePlacement::Base,
        owner_entity: 3,
    })
    .unwrap();
    let group = DesignNewComponent {
        id: format!("{stream}:design-new-component#100"),
        byte_offset: 100,
        record_index: 10,
        rows: Vec::new(),
        step_record_index: 11,
        step_byte_offset: 200,
        occurrence_record_index: 12,
        no_result: false,
        rolled_back: false,
    }
    .admit()
    .unwrap();
    let mut cut = super::super::body::tests::scope_at(
        DesignFeatureKind::try_from("CutPaste".to_owned()).unwrap(),
        30,
    );
    cut.try_edit(|draft| {
        draft.reference_members =
            cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![40]);
        draft.layout_fixture_references();
    })
    .unwrap();
    cut.occurrence_transfer_intent = Some(DesignOccurrenceTransferIntent {
        mode: DesignOccurrenceTransferMode::Reparent,
        relation_record_index: Some(40),
        occurrence_record_index: Some(12),
        component_record_index: Some(44),
        source_owner_component_record_index: None,
        target_owner_collection_record_index: None,
        target_owner_component_record_index: Some(3),
        source_transform: None,
        target_transform: None,
    });
    let mut records = super::super::records::Records {
        design_new_components: vec![group],
        design_component_occurrences: vec![carrier],
        design_parameter_scopes: vec![cut],
        ..Default::default()
    };
    let group_id = FeatureId::mint("f3d:model:feature#group").unwrap();
    let cut_id = FeatureId::mint("f3d:model:feature#cut").unwrap();
    let native = |kind| FeatureOperation::Native {
        kind,
        marker: None,
        geometry: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };
    let feature = |id, operation, reference| Feature {
        native_ref: cadmpeg_ir::native::native_record_id(reference),
        ..Feature::new(id, FeatureDefinition::new(operation))
    };
    let initial = vec![
        feature(
            group_id.clone(),
            native(cadmpeg_ir::codec_name!("f3d:NewComponent")),
            format!("{stream}:design-feature-timeline#500"),
        ),
        feature(
            cut_id.clone(),
            native(cadmpeg_ir::codec_name!("f3d:CutPaste")),
            records.design_parameter_scopes[0].id.clone(),
        ),
    ];
    let mut definition = ProductDefinition::new(root.clone(), Storage::Embedded);
    definition.occurrences.push(occurrence_id.clone());
    let mut occurrence = Occurrence::new(occurrence_id.clone(), root.clone(), None);
    occurrence.native_ref = cadmpeg_ir::native::native_record_id(carrier_id.clone());
    let definitions = [definition];
    let occurrences = [occurrence];
    let places = super::super::joint::Places::new(
        &definitions,
        &occurrences,
        &OperandKeys::new(&[], &[], &[]),
    );
    let spanned = BTreeSet::from([root]);
    let items = BTreeMap::from([
        (group_id.clone(), (stream.to_owned(), 10)),
        (cut_id.clone(), (stream.to_owned(), 30)),
    ]);
    let container_at = |members, rollback| Container::Ordered {
        id: cadmpeg_ir::design::ids::ContainerId::mint("f3d:model:container#timeline").unwrap(),
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback,
        placement: None,
    };
    let container = |members| container_at(members, None);

    let mut features = initial.clone();
    let containers = [container(vec![
        Member::Feature(group_id.clone()),
        Member::Feature(cut_id.clone()),
    ])];
    let moved = creations(
        &mut features,
        &containers,
        &items,
        (&records, &Items::default()),
        &places,
        &spanned,
    );
    assert_eq!(moved.get(&cut_id), Some(&occurrence_id));
    assert!(
        matches!(&features[0].definition.operation, FeatureOperation::Place(place) if place.occurrence == occurrence_id)
    );

    let mut features = initial.clone();
    let containers = [container(vec![
        Member::Feature(cut_id.clone()),
        Member::Feature(group_id.clone()),
    ])];
    assert_eq!(
        creations(
            &mut features,
            &containers,
            &items,
            (&records, &Items::default()),
            &places,
            &spanned
        )
        .get(&cut_id),
        Some(&occurrence_id)
    );

    let mut features = initial.clone();
    let containers = [
        container(vec![Member::Feature(group_id.clone())]),
        container(vec![Member::Feature(cut_id.clone())]),
    ];
    assert_eq!(
        creations(
            &mut features,
            &containers,
            &items,
            (&records, &Items::default()),
            &places,
            &spanned
        )
        .get(&cut_id),
        Some(&occurrence_id)
    );

    let groups = records.design_new_components.clone();
    for read in [true, false] {
        if !read {
            records.design_new_components.clear();
        }
        let cut = Member::Feature(cut_id.clone());
        let containers = [container_at(
            vec![Member::Feature(group_id.clone()), cut.clone()],
            Some(Rollback::Before(cut)),
        )];
        let moved = creations(
            &mut initial.clone(),
            &containers,
            &items,
            (&records, &Items::default()),
            &places,
            &spanned,
        );
        assert_eq!(moved.get(&cut_id), Some(&occurrence_id), "{read}");
    }
    records.design_new_components = groups;

    records.design_parameter_scopes[0]
        .occurrence_transfer_intent
        .as_mut()
        .unwrap()
        .component_record_index = Some(45);
    let mut features = initial.clone();
    let containers = [container(vec![
        Member::Feature(group_id.clone()),
        Member::Feature(cut_id.clone()),
    ])];
    assert!(creations(
        &mut features,
        &containers,
        &items,
        (&records, &Items::default()),
        &places,
        &spanned
    )
    .is_empty());

    let mut features = initial.clone();
    let containers = [container(vec![Member::Feature(cut_id.clone())])];
    assert!(creations(
        &mut features,
        &containers,
        &items,
        (&records, &Items::default()),
        &places,
        &spanned
    )
    .is_empty());
    assert!(matches!(
        &features[0].definition.operation,
        FeatureOperation::Native { .. }
    ));

    let duplicate_id = super::super::body::tests::occurrence("b");
    let mut duplicate_definition = definitions[0].clone();
    duplicate_definition.occurrences.push(duplicate_id.clone());
    let mut duplicate = Occurrence::new(duplicate_id, duplicate_definition.id.clone(), None);
    duplicate.native_ref = cadmpeg_ir::native::native_record_id(carrier_id);
    let duplicate_definitions = [duplicate_definition];
    let duplicate_occurrences = [occurrences[0].clone(), duplicate];
    let ambiguous = super::super::joint::Places::new(
        &duplicate_definitions,
        &duplicate_occurrences,
        &OperandKeys::new(&[], &[], &[]),
    );
    let mut features = initial;
    let containers = [container(vec![
        Member::Feature(group_id),
        Member::Feature(cut_id),
    ])];
    assert!(creations(
        &mut features,
        &containers,
        &items,
        (&records, &Items::default()),
        &ambiguous,
        &spanned
    )
    .is_empty());
    assert!(matches!(
        &features[0].definition.operation,
        FeatureOperation::Native { .. }
    ));
}

#[test]
fn a_partly_joined_set_keeps_the_records_that_join_no_occurrence() {
    let scope = placing(DesignFeatureKind::DerivedInstance, &["a"], &[40]);
    let stated = Document::new([scope]).occurrences(&["a"]).stated();
    let (occurrences, options) = set(stated.operation);
    assert_eq!(occurrences, [occurrence("a")]);
    assert_eq!(
        options.get(&cadmpeg_ir::codec_name!("f3d:insert_members")),
        Some(&NativeOption::List(vec![NativeOption::Integer(
            Dimension::Literal(40)
        )]))
    );
}

#[test]
fn an_occurrence_that_no_spanned_definition_lists_is_no_member() {
    let scope = placing(DesignFeatureKind::DerivedInstance, &["a", "b"], &[]);
    let stated = Document::new([scope]).occurrences(&["b"]).stated();
    assert!(stated.marked && stated.lost("a placed component"));
    let FeatureOperation::Place(place) = stated.operation else {
        panic!("expected a place")
    };
    assert_eq!(place.occurrence, occurrence("b"));
    assert!(place.native_options.is_empty());

    let scope = placing(DesignFeatureKind::DerivedInstance, &["a", "b", "c"], &[]);
    let stated = Document::new([scope]).occurrences(&["b", "c"]).stated();
    assert!(stated.marked && stated.lost("a placed component"));
    let (occurrences, options) = set(stated.operation);
    assert_eq!(occurrences, [occurrence("b"), occurrence("c")]);
    assert!(options.is_empty());

    let scope = placing(DesignFeatureKind::DerivedInstance, &["a"], &[]);
    let stated = Document::new([scope]).stated();
    assert!(stated.lost("a placed component"));
    assert_eq!(
        stated.operation,
        FeatureOperation::unresolved(OperationFamily::Place)
    );
}

#[test]
fn cut_paste_frames_project_the_joined_target_and_only_lose_the_earlier_placement() {
    for (identity, shift, typed) in [
        (true, 0, false),
        (false, 0, false),
        (false, 4, false),
        (true, 0, true),
        (false, 0, true),
        (false, 4, true),
    ] {
        let scope = crate::test_support::cut_paste::scope_with_references(identity, shift, typed);
        let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)
            .unwrap()
            .to_owned();
        let mut document = Document::new([scope]).occurrences(&["a"]);
        let reference = "f3d:xref:reference#0";
        document.records.xref_references.push(
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": reference, "ordinal": 0, "from": "root.f3d", "relative_path": "part.f3d",
                "neutron_role": "role", "neutron_data": "",
                "placement_source": {"stream": stream, "carrier_record_index": 10}
            }))
            .unwrap(),
        );
        document.occurrences[0].native_ref = cadmpeg_ir::native::native_record_id(reference);
        document.occurrences[0].transform = cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 100.0],
            [0.0, 1.0, 0.0, 200.0],
            [0.0, 0.0, 1.0, 300.0],
        ]);
        let stated = document.stated();
        assert!(stated.lost("the earlier placement (DR-1193)"));
        assert!(!stated.lost("the transferred occurrence and earlier placement"));
        let FeatureOperation::Place(place) = stated.operation else {
            panic!("expected transfer")
        };
        assert_eq!(place.occurrence, occurrence("a"));
        assert_eq!(place.base, Some(PlacementBase::Parent));
        assert_eq!(
            place.native_options[&cadmpeg_ir::codec_name!("f3d:target_owner_collection")],
            NativeOption::Integer(Dimension::Literal(8))
        );
        assert_eq!(
            place.native_options[&cadmpeg_ir::codec_name!("f3d:target_owner")],
            NativeOption::Integer(Dimension::Literal(3))
        );
        let placement = place.placement.unwrap();
        assert!(placement.resolved.is_none());
        let [PostStep::Fixed(target)] = placement.after.as_slice() else {
            panic!("expected stored target step")
        };
        assert_eq!(
            target.affine_rows(),
            [
                [1.0, 0.0, 0.0, if identity { 0.0 } else { 30.0 }],
                [0.0, 1.0, 0.0, if identity { 0.0 } else { -20.0 }],
                [0.0, 0.0, 1.0, if identity { 0.0 } else { 50.0 }],
            ]
        );
        assert!(!place
            .native_options
            .contains_key(&cadmpeg_ir::codec_name!("f3d:target_transform_cm")));
    }
}

#[test]
fn an_unjoined_cut_paste_with_a_wide_locator_charges_only_the_occurrence_loss() {
    let stated = Document::new([crate::test_support::cut_paste::scope_with_source_world()])
        .occurrences(&["a"])
        .stated();
    assert!(stated.lost("the transferred occurrence"));
    assert!(!stated.lost("earlier placement"));
    assert!(!stated.lost("DR-1193"));
    assert!(matches!(stated.operation, FeatureOperation::Native { .. }));
}

#[test]
fn a_wide_cut_paste_retains_the_earlier_world_frame_without_a_placement_loss() {
    for active_x in [30.0, 50.0] {
        let scope = crate::test_support::cut_paste::scope_with_source_world();
        let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)
            .unwrap()
            .to_owned();
        let expected = [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 0.0, -1.0, -1.0],
            [0.0, 1.0, 0.0, -1.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let intent = scope.occurrence_transfer_intent.as_ref().unwrap();
        assert_eq!(intent.occurrence_record_index, Some(10));
        assert_eq!(intent.source_transform.unwrap().rows(), expected);
        let mut document = Document::new([scope]).occurrences(&["a"]);
        document.records.xref_references.push(cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": "f3d:xref:reference#0", "ordinal": 0, "from": "root.f3d", "relative_path": "part.f3d",
            "neutron_role": "role", "neutron_data": "",
            "placement_source": {"stream": stream, "carrier_record_index": 10}
        })).unwrap());
        document.occurrences[0].native_ref =
            cadmpeg_ir::native::native_record_id("f3d:xref:reference#0");
        document.occurrences[0].transform = cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, active_x],
            [0.0, 1.0, 0.0, -20.0],
            [0.0, 0.0, 1.0, 50.0],
        ]);
        let stated = document.stated();
        assert!(!stated
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::FeatureDesignOperandOmitted.kind()));
        let FeatureOperation::Place(place) = stated.operation else {
            panic!("expected transfer")
        };
        assert_eq!(
            place.native_options[&cadmpeg_ir::codec_name!("f3d:source_world_transform_cm")],
            NativeOption::List(
                expected
                    .into_iter()
                    .map(|row| NativeOption::List(
                        row.into_iter()
                            .map(|value| NativeOption::Real(Dimension::Literal(
                                FiniteReal::new(value).unwrap()
                            )))
                            .collect()
                    ))
                    .collect()
            )
        );
        let placement = place.placement.unwrap();
        assert!(placement.resolved.is_none());
        let [PostStep::Fixed(target)] = placement.after.as_slice() else {
            panic!("target step")
        };
        assert_eq!(
            target.affine_rows(),
            [
                [1.0, 0.0, 0.0, 30.0],
                [0.0, 1.0, 0.0, -20.0],
                [0.0, 0.0, 1.0, 50.0]
            ]
        );
    }
}

/// A step of a component-mirror item that places `result`, the copy of `seed`
/// with the axis signs `turn` moved to x = `at` cm, across the plane x = 5 cm
/// that record 41 selects.
pub(in crate::design_v11) fn mirror_step(
    seed: Option<&str>,
    result: &str,
    turn: [f64; 3],
    at: f64,
) -> DesignParameterScope {
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentMirrorPlane, DesignComponentMirrorStep, DesignDerivedInstanceConstruction,
        DesignDerivedInstancePlacement, DesignDerivedInstanceReference,
        DesignDerivedInstanceSourcePlacement,
    };
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;
    let mut scope = placing(DesignFeatureKind::DerivedInstance, &[result], &[]);
    scope.placed_occurrences.as_mut().unwrap().mirror_seed = seed.map(occurrence);
    let moved = |[i, j, k]: [f64; 3], x: f64| {
        let mut rows = [
            [i, 0.0, 0.0, 0.0],
            [0.0, j, 0.0, 0.0],
            [0.0, 0.0, k, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        rows[0][3] = x;
        DesignDerivedInstancePlacement::Matrix {
            value: rows.map(|row| row.map(|value| value.try_into().unwrap())),
            offset: 0,
        }
    };
    if let DesignScopePayloadMut::DerivedInstance(slot) = scope.payload_mut() {
        *slot = Some(DesignDerivedInstanceConstruction {
            reference: DesignDerivedInstanceReference::plain(40),
            placements: vec![DesignDerivedInstanceSourcePlacement {
                reference: DesignDerivedInstanceReference::plain(70),
                placement: moved(turn, at),
            }],
            auxiliary_pairs: Vec::new(),
            repeated_references: Vec::new(),
            primary_reference: DesignDerivedInstanceReference::plain(70),
            context_placement: moved([1.0; 3], 2.0),
            trailer_guid: "00000000-0000-0000-0000-000000000000"
                .to_owned()
                .try_into()
                .unwrap(),
            sources: Vec::new(),
            component_mirror: Some(DesignComponentMirrorStep {
                seed_path: Vec::new(),
                plane: Some(DesignComponentMirrorPlane {
                    selection_record_index: 41,
                    identity: None,
                    placement: [
                        [0.0, 0.0, 1.0, 5.0],
                        [1.0, 0.0, 0.0, 0.0],
                        [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 0.0, 1.0],
                    ]
                    .try_into()
                    .unwrap(),
                }),
            }),
        });
    }
    scope
}

#[test]
fn a_mirror_step_states_its_seed_its_plane_and_its_result() {
    use super::super::body::tests::picks;
    use cadmpeg_ir::design::selection::{PickContext, StepRef};
    const FRAME: F3dLossCode = F3dLossCode::FeatureMirrorPlaneFrameAssumed;
    let turned = [-1.0, 1.0, -1.0];
    for (turn, at, resolves, assumed) in [
        (turned, 8.0, true, false),
        ([1.0, -1.0, -1.0], 8.0, true, true),
        (turned, 7.0, false, false),
    ] {
        let stated = Document::new([mirror_step(Some("a"), "b", turn, at)])
            .occurrences(&["a", "b"])
            .stated();
        assert_eq!(stated.marked, !resolves);
        assert_eq!(
            stated.losses.iter().any(|loss| loss.code == FRAME.kind()),
            assumed
        );
        let FeatureOperation::MirrorComponents(mirror) = stated.operation else {
            panic!("expected a component mirror")
        };
        let [seed] = picks(&mirror.seeds) else {
            panic!("one seed")
        };
        assert_eq!(seed.target, PickTarget::Component);
        let Some(PickContext::Occurrence(path)) = &seed.context else {
            panic!("the seed names an occurrence")
        };
        assert_eq!(
            path.0.last().unwrap().occurrence,
            StepRef::Occurrence(occurrence("a"))
        );
        let [result] = mirror.results.as_slice() else {
            panic!("one result")
        };
        assert_eq!(result.occurrence, occurrence("b"));
        assert!(result.orientation.is_none());
        assert_eq!(kind(&mirror.source_settings), "DerivedInstance");
        assert_eq!(mirror.plane.inputs.len(), 1);
        assert_eq!(mirror.plane.resolved.is_some(), resolves);
        if let Some(plane) = mirror.plane.resolved {
            assert_eq!(
                plane.origin.get(),
                cadmpeg_ir::math::Point3::new(50.0, 0.0, 0.0)
            );
            assert_eq!(*plane.normal.as_raw(), Vector3::new(1.0, 0.0, 0.0));
        }
    }
}

/// The component that holds seed and copy has two occurrences. The second is
/// turned by 90 degrees about z and stands at x = 30 mm in the component of the
/// feature. The path of the seed names it.
#[test]
fn a_mirror_in_a_placed_component_states_its_plane_in_the_component_of_the_feature() {
    use super::super::body::tests::picks;
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;
    use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;
    use cadmpeg_ir::design::selection::PickContext;
    let mut step = mirror_step(Some("3"), "4", [-1.0, 1.0, -1.0], 8.0);
    if let DesignScopePayloadMut::DerivedInstance(Some(stored)) = step.payload_mut() {
        stored.component_mirror.as_mut().unwrap().seed_path = ["2", "3"]
            .map(|key| DesignOccurrenceKey::try_from(key.to_owned()).unwrap())
            .to_vec();
    }
    let mut document = Document::new([step]).occurrences(&["1", "2"]);
    let holder = ProductDefinitionId::mint("f3d:model:component#holder").unwrap();
    let part = ProductDefinitionId::mint("f3d:model:component#part").unwrap();
    for placed in &mut document.occurrences {
        placed.prototype = holder.clone();
    }
    document.occurrences[1].transform = Transform::affine([
        [0.0, -1.0, 0.0, 30.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    let mut definition = ProductDefinition::new(holder, Storage::Embedded);
    for key in ["3", "4"] {
        definition.occurrences.push(occurrence(key));
        document
            .occurrences
            .push(Occurrence::new(occurrence(key), part.clone(), None));
    }
    document.definitions.push(definition);
    document
        .definitions
        .push(ProductDefinition::new(part, Storage::Embedded));
    let stated = document.stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureMirrorPlaneFrameAssumed,
        "the placement of that component"
    ));
    let FeatureOperation::MirrorComponents(mirror) = stated.operation else {
        panic!("expected a component mirror")
    };
    let [seed] = picks(&mirror.seeds) else {
        panic!("one seed")
    };
    assert_eq!(
        seed.context,
        Some(PickContext::Occurrence(
            [occurrence("2"), occurrence("3")].into_iter().collect()
        ))
    );
    let plane = mirror.plane.resolved.expect("the mirror plane");
    assert_eq!(
        plane.origin.get(),
        cadmpeg_ir::math::Point3::new(30.0, 50.0, 0.0)
    );
    assert_eq!(*plane.normal.as_raw(), Vector3::new(0.0, 1.0, 0.0));
}

#[test]
fn a_mirror_across_a_work_plane_of_another_component_names_that_component() {
    use super::super::body::tests::mirror_plane_placement::{
        owner, placed_at, with_part, PART_UUID, ROOT_UUID,
    };
    use super::super::body::tests::{datum, picks, work_plane};
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::selection::PickContext;
    for (uuid, context) in [
        (PART_UUID, Some(PickContext::Occurrence(placed_at("part")))),
        (ROOT_UUID, None),
    ] {
        let mut step = mirror_step(Some("a"), "b", [-1.0, 1.0, -1.0], 8.0);
        if let DesignScopePayloadMut::DerivedInstance(Some(stored)) = step.payload_mut() {
            let mirror = stored.component_mirror.as_mut().unwrap();
            mirror.plane.as_mut().unwrap().identity = Some(900);
        }
        let mut plane = work_plane(901);
        plane.product_owner = Some(owner(uuid));
        let mut document = with_part(Document::new([step, plane]), false, &["part", "a", "b"]);
        let seed = ProductDefinitionId::mint("f3d:model:component#seed").unwrap();
        for occurrence in &mut document.occurrences[1..] {
            occurrence.prototype = seed.clone();
        }
        document
            .definitions
            .push(ProductDefinition::new(seed, Storage::Embedded));
        document
            .records
            .design_types
            .push(crate::test_support::origin_types::plane_row(
                "f3d:Design/MetaStream.dat",
                900,
            ));
        let FeatureOperation::MirrorComponents(mirror) = document.stated().operation else {
            panic!("expected a component mirror")
        };
        let Some(InputReference::Picks(selection)) = &mirror.plane.inputs[0].reference else {
            panic!("expected a picked plane")
        };
        let [pick] = picks(selection) else {
            panic!("one plane")
        };
        assert_eq!(pick.target, datum(&work_plane(901)));
        assert_eq!(pick.context, context);
    }
}

#[test]
fn a_mirror_step_without_a_seed_places_its_occurrence() {
    let stated = Document::new([mirror_step(None, "b", [-1.0, 1.0, -1.0], 8.0)])
        .occurrences(&["a", "b"])
        .stated();
    let FeatureOperation::Place(place) = stated.operation else {
        panic!("expected a place")
    };
    assert_eq!(place.occurrence, occurrence("b"));
}

#[test]
fn a_mirror_step_without_a_path_to_its_seed_charges_the_seed() {
    let stated = Document::new([mirror_step(Some("lost"), "b", [-1.0, 1.0, -1.0], 8.0)])
        .occurrences(&["a", "b"])
        .stated();
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureDesignOperandOmitted,
        "the mirrored component"
    ));
    assert!(matches!(stated.operation, FeatureOperation::Place(_)));
}

#[test]
fn an_insert_of_a_linked_design_is_named_after_its_occurrence() {
    use cadmpeg_f3d_native::records::xref::{XrefPlacementSource, XrefReference};
    use cadmpeg_ir::ExternalDocument;

    const ROLE: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    const PATH: &str = "wheel.f3d";
    let reference = XrefReference {
        id: "f3d:xref:reference#0-occurrence-0".to_owned(),
        ordinal: 0,
        occurrence_ordinal: 0,
        placement_source: Some(XrefPlacementSource {
            frame_bytes: crate::test_support::legacy_attributed_external_placement(
                ROLE, false, None,
            )
            .into(),
            occurrence_guid: None,
            stream: "f3d:Design/BulkStream.dat".to_owned(),
            carrier_record_index: 10,
            owner: None,
        }),
        from: "root.f3d".to_owned().try_into().unwrap(),
        relative_path: PATH.to_owned().try_into().unwrap(),
        neutron_role: ROLE.to_owned().try_into().unwrap(),
        neutron_data: String::new(),
        transform: None,
        current_pose: None,
        operation_pose: None,
        contained_poses: Vec::new(),
        owned_poses: Vec::new(),
        nested_contained_poses: Vec::new(),
        hidden_contained: Vec::new(),
    };
    let named = |label: Option<&str>, stored: Option<&str>| {
        let insert = scope(DesignFeatureKind::ComponentInsert);
        let mut feature = Feature {
            name: Some("Component Insert1".to_owned()),
            native_ref: cadmpeg_ir::native::native_record_id(insert.id.clone()),
            ..Feature::new(
                FeatureId::mint("f3d:model:feature#insert").unwrap(),
                cadmpeg_ir::design::feature::FeatureDefinition::new(FeatureOperation::Place(
                    Box::new(Place::new(occurrence("a"))),
                )),
            )
        };
        let mut definition = ProductDefinition::new(
            ProductDefinitionId::mint("f3d:model:product-definition#wheel").unwrap(),
            Storage::File {
                document: ExternalDocument {
                    path: NonBlankString::new(PATH),
                    ..ExternalDocument::default()
                },
                source: None,
            },
        );
        definition.label = label.map(str::to_owned);
        definition.source_name = stored.map(str::to_owned);
        let mut placed = Occurrence::new(occurrence("a"), definition.id.clone(), None);
        placed.native_ref = cadmpeg_ir::native::native_record_id(reference.id.clone());
        let records = Records {
            design_parameter_scopes: vec![insert],
            xref_references: vec![reference.clone()],
            ..Default::default()
        };
        let mut losses = Vec::new();
        names(
            std::slice::from_mut(&mut feature),
            &[placed],
            &[definition],
            &records,
            &mut losses,
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::FeatureConstructionNameComposed.kind()
        );
        feature.name.unwrap()
    };
    for stored in [None, Some("Old Wheel")] {
        assert_eq!(named(Some("Wheel"), stored), "Component Insert Wheel:2");
    }
    for label in [None, Some(PATH)] {
        assert_eq!(named(label, None), "Component Insert1");
        assert_eq!(
            named(label, Some("Old Wheel")),
            "Component Insert Old Wheel:2"
        );
    }
}

#[test]
fn reparent_pass_two_does_not_override_pass_one_ambiguity() {
    use crate::tree::operand_keys::OperandKeys;
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    use cadmpeg_f3d_native::records::feature::new_component::DesignNewComponent;
    use cadmpeg_f3d_native::records::feature::occurrence_transfer::{
        DesignOccurrenceTransferIntent, DesignOccurrenceTransferMode,
    };
    use cadmpeg_f3d_native::records::xref::{XrefPlacementSource, XrefReference};
    use cadmpeg_ir::design::container::OrderedKind;
    use cadmpeg_ir::design::feature::FeatureDefinition;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};

    let stream = "f3d:Design/BulkStream.dat";
    let root = crate::tree::file_root_id();
    let local_occ_id = occurrence("local");
    let xref_occ_id = occurrence("xref");
    let carrier_id = format!("{stream}:design-component-occurrence#300");
    let xref_id = "f3d:xref:reference#0-occurrence-0".to_owned();
    let carrier = DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: carrier_id.clone(),
        class_tag: "300".to_owned().try_into().unwrap(),
        record_index: 12,
        byte_offset: 300,
        component_record_index: 44,
        component_guid: "11111111-2222-4333-8444-555555555555"
            .to_owned()
            .try_into()
            .unwrap(),
        occurrence_guid: "123".to_owned().try_into().unwrap(),
        placement: DesignComponentOccurrencePlacement::Base,
        owner_entity: 3,
    })
    .unwrap();
    let xref = XrefReference {
        id: xref_id.clone(),
        ordinal: 0,
        occurrence_ordinal: 0,
        placement_source: Some(XrefPlacementSource {
            frame_bytes: crate::test_support::legacy_attributed_external_placement(
                "11111111-2222-4333-8444-555555555555",
                false,
                None,
            )
            .into(),
            occurrence_guid: None,
            stream: stream.to_owned(),
            carrier_record_index: 12,
            owner: None,
        }),
        from: "root.f3d".to_owned().try_into().unwrap(),
        relative_path: "part.f3d".to_owned().try_into().unwrap(),
        neutron_role: "11111111-2222-4333-8444-555555555555"
            .to_owned()
            .try_into()
            .unwrap(),
        neutron_data: String::new(),
        transform: None,
        current_pose: None,
        operation_pose: None,
        contained_poses: Vec::new(),
        owned_poses: Vec::new(),
        nested_contained_poses: Vec::new(),
        hidden_contained: Vec::new(),
    };
    let group = DesignNewComponent {
        id: format!("{stream}:design-new-component#100"),
        byte_offset: 100,
        record_index: 10,
        rows: Vec::new(),
        step_record_index: 11,
        step_byte_offset: 200,
        occurrence_record_index: 12,
        no_result: false,
        rolled_back: false,
    }
    .admit()
    .unwrap();
    let mut cut = super::super::body::tests::scope_at(
        DesignFeatureKind::try_from("CutPaste".to_owned()).unwrap(),
        30,
    );
    cut.try_edit(|draft| {
        draft.reference_members =
            cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![40]);
        draft.layout_fixture_references();
    })
    .unwrap();
    cut.occurrence_transfer_intent = Some(DesignOccurrenceTransferIntent {
        mode: DesignOccurrenceTransferMode::Reparent,
        relation_record_index: Some(40),
        occurrence_record_index: Some(12),
        component_record_index: Some(44),
        source_owner_component_record_index: None,
        target_owner_collection_record_index: None,
        target_owner_component_record_index: Some(3),
        source_transform: None,
        target_transform: None,
    });
    let records = super::super::records::Records {
        design_new_components: vec![group],
        design_component_occurrences: vec![carrier],
        design_parameter_scopes: vec![cut],
        xref_references: vec![xref],
        ..Default::default()
    };
    let group_id = FeatureId::mint("f3d:model:feature#group").unwrap();
    let cut_id = FeatureId::mint("f3d:model:feature#cut").unwrap();
    let native = |kind| FeatureOperation::Native {
        kind,
        marker: None,
        geometry: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };
    let feature = |id, operation, reference| Feature {
        native_ref: cadmpeg_ir::native::native_record_id(reference),
        ..Feature::new(id, FeatureDefinition::new(operation))
    };
    let mut features = vec![
        feature(
            group_id.clone(),
            native(cadmpeg_ir::codec_name!("f3d:NewComponent")),
            format!("{stream}:design-feature-timeline#500"),
        ),
        feature(
            cut_id.clone(),
            native(cadmpeg_ir::codec_name!("f3d:CutPaste")),
            records.design_parameter_scopes[0].id.clone(),
        ),
    ];
    let mut definition = ProductDefinition::new(root.clone(), Storage::Embedded);
    definition.occurrences = vec![local_occ_id.clone(), xref_occ_id.clone()];
    let mut local_occ = Occurrence::new(local_occ_id, root.clone(), None);
    local_occ.native_ref = cadmpeg_ir::native::native_record_id(carrier_id);
    let mut xref_occ = Occurrence::new(xref_occ_id, root.clone(), None);
    xref_occ.native_ref = cadmpeg_ir::native::native_record_id(xref_id);
    let definitions = [definition];
    let occurrences = [local_occ, xref_occ];
    let places = super::super::joint::Places::new(
        &definitions,
        &occurrences,
        &OperandKeys::new(&[], &[], &[]),
    );
    let spanned = BTreeSet::from([root]);
    let items = BTreeMap::from([
        (group_id.clone(), (stream.to_owned(), 10)),
        (cut_id.clone(), (stream.to_owned(), 30)),
    ]);
    let containers = [Container::Ordered {
        id: cadmpeg_ir::design::ids::ContainerId::mint("f3d:model:container#timeline").unwrap(),
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(group_id), Member::Feature(cut_id.clone())],
        folders: Vec::new(),
        rollback: None,
        placement: None,
    }];
    let moved = creations(
        &mut features,
        &containers,
        &items,
        (&records, &Items::default()),
        &places,
        &spanned,
    );
    assert_eq!(
        moved.get(&cut_id),
        None,
        "pass 2 must not override pass 1 ambiguity between local carrier and xref"
    );
}
