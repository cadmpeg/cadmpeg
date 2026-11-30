// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::records::records;
use crate::test_support::sheet_metal::Fixture;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::features::profiles::PlanarProfileRef;
use cadmpeg_ir::features::selections::{EdgeSelection, GeneratedEdgeRef};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::sketches::SketchId;

fn attached(fixture: &Fixture) -> Feature {
    let values = operands::plate(
        &fixture.plate,
        Some(&fixture.style),
        |r| fixture.property(r),
        Fixture::length,
        Fixture::direction,
        cadmpeg_ir::units::UnitVector3::Z_AXIS,
        cadmpeg_ir::units::UnitVector3::X_AXIS,
    )
    .expect("operands");
    let attachment = EdgeSelection::generated(
        vec![GeneratedEdgeRef {
            feature: FeatureId::compose(
                &cadmpeg_ir::identity_namespace!("test", "design", "feature"),
                IdentityKey::try_new("base").expect("key"),
            ),
            local_id: cadmpeg_ir::features::selections::SelectionReference::new(
                "boundary".to_owned(),
            )
            .expect("name"),
        }],
        "inventor:pmdc:feature-property#fixture-10".to_owned(),
    )
    .expect("attachment");
    Feature {
        product_definition: None,
        id: crate::feature::history_feature_id(&fixture.plate.identity).expect("identity"),
        ordinal: 1,
        name: None,
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: FeatureContent::default(),
        native_ref: Some(fixture.plate.id()),
        evaluation: FeatureEvaluation::from_definition(FeatureDefinition::Operation(
            FeatureOperation::SheetMetalAttachedPlate {
                profile: PlanarProfileRef::Sketch(SketchId::compose(
                    &cadmpeg_ir::identity_namespace!("test", "design", "sketch"),
                    IdentityKey::try_new("profile").expect("key"),
                )),
                thickness: values.thickness,
                side: values.side.arena(),
                attachment,
            },
        )),
    }
}

/// The bend of the fixture's plate.
fn bend_of(fixture: &Fixture, plate: &Feature) -> Option<Operation> {
    let operations = records(std::slice::from_ref(plate));
    bend_record(
        &plate.id,
        operations.get(&fixture.plate.id())?,
        (&fixture.plate, &fixture.bend),
        fixture.values(),
        |reference| fixture.property(reference),
    )
}

/// The history node of the fixture's feature record `ordinal`.
fn node(ordinal: u32) -> crate::feature::node::Node {
    let record = crate::test_support::sheet_metal::feature(ordinal, &[]);
    crate::feature::node::Node::feature(&record.identity, record.id(), 0, None).expect("node")
}

/// The records of the features, keyed as the projection keys them.
fn records_of(items: &[HistoryItem<'_>]) -> Operations {
    records(
        &items
            .iter()
            .map(|item| item.feature.clone())
            .collect::<Vec<_>>(),
    )
}

#[test]
fn bend_owns_the_dimensions_and_names_the_separate_flat_plate() {
    let fixture = Fixture::new();
    let plate = attached(&fixture);
    let Some(Operation::Bend(read)) = bend_of(&fixture, &plate) else {
        panic!("bend");
    };
    assert_eq!(read.plate, plate.id);
    assert_eq!(read.inside_radius.get(), 11.0);
    assert_eq!(read.relief.width.get(), 13.0);
    assert_eq!(read.transition.get(), 23.0);
    let operations = records(std::slice::from_ref(&plate));
    let Some(Operation::AttachedPlate { attachment, .. }) = operations.get(&fixture.plate.id())
    else {
        panic!("plate");
    };
    assert_eq!(read.attachment, *attachment);
}

#[test]
fn bend_rejects_a_plate_without_a_record_or_with_unread_attachment_edges() {
    let fixture = Fixture::new();
    let mut plate = attached(&fixture);
    plate.evaluation = FeatureEvaluation::from_definition(FeatureDefinition::Operation(
        FeatureOperation::Native {
            kind: cadmpeg_ir::features::NativeFeatureKind::Other("plate".into()),
            parameters: BTreeMap::default(),
        },
    ));
    assert!(bend_of(&fixture, &plate).is_none());
    let mut plate = attached(&fixture);
    plate.evaluation.edit(|definition, _| {
        if let FeatureDefinition::Operation(FeatureOperation::SheetMetalAttachedPlate {
            attachment,
            ..
        }) = definition
        {
            *attachment = EdgeSelection::Native("unread".into());
        }
    });
    assert!(bend_of(&fixture, &plate).is_none());
}

#[test]
fn document_style_selection_rejects_duplicates_and_other_carriers() {
    let fixture = Fixture::new();
    assert!(style(&[], "fixture").is_none());
    assert!(style(std::slice::from_ref(&fixture.style), "other").is_none());
    assert_eq!(
        style(std::slice::from_ref(&fixture.style), "fixture"),
        Some(&fixture.style)
    );
    assert!(style(&[fixture.style.clone(), fixture.style], "fixture").is_none());
}

#[test]
fn projected_features_each_report_their_retained_controls() {
    let fixture = Fixture::new();
    let plate = attached(&fixture);
    let mut bend = plate.clone();
    bend.native_ref = Some(fixture.bend.id());
    bend.evaluation = FeatureEvaluation::from_definition(
        bend_of(&fixture, &plate)
            .expect("bend")
            .definition()
            .expect("definition"),
    );
    let losses =
        super::super::retained_control_losses(crate::test_support::records::read(&[plate, bend]));
    assert_eq!(losses.len(), 3);
    let text = json::to_string(&losses).expect("losses");
    assert!(text.contains("feature.sheet-metal-attachment-controls-retained"));
    assert!(text.contains("feature.sheet-metal-bend-controls-retained"));
    assert!(text.contains("slot-10 Boolean"));
    assert!(text.contains("feature.sheet-metal-style-forms-native"));
}

pub(in crate::feature::sheet_metal) fn label(
    ordinal: u32,
    owner: u32,
    class: crate::feature::ClassId,
    participants: &[u32],
) -> PmDcFeatureLabel {
    use crate::{
        feature::{PmDcFeatureLabelPayload, PmDcLinkedHeader},
        record_identity::{Located, RecordTypeId},
        test_support::sheet_metal::{list, reference},
    };
    Located::new(
        PmDcFeatureLabelPayload {
            save_version_major: 29,
            header: PmDcLinkedHeader {
                header_value: 0,
                header_id: 0,
                values: [0, 0],
                flags_extension: Some(0),
                owner: reference(owner + 1),
                parent: reference(0),
                next: reference(0),
            },
            index: ordinal,
            participants: list(participants),
            name: String::new(),
            name_units: None,
            class_id: class,
        },
        RecordTypeId::try_from("00000000000000000000000000000002".to_owned()).expect("type"),
        IdentityKey::try_new("fixture").expect("token"),
        ordinal,
    )
}

pub(in crate::feature::sheet_metal) fn flange() -> Flange {
    flange_of(400, [100, 200, 300])
}

/// The flange of the records of a plate, a bend and a corner.
pub(in crate::feature::sheet_metal) fn flange_of(ordinal: u32, children: [u32; 3]) -> Flange {
    use crate::{
        record_identity::{Located, RecordTypeId},
        test_support::test_fixtures::{content_at, parse},
    };
    let [plate, bend, corner] = children.map(|record| record + 1);
    let mut bytes = content_at(ordinal + 1, 29, &[]);
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
    for value in [3_u32, 1, 0, plate, bend, corner, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    Located::new(
        parse(&bytes, |ctx, view| {
            super::super::flange::parse(ctx, view, 29)
        })
        .expect("flange"),
        RecordTypeId::from_bytes(super::super::flange::TYPE),
        IdentityKey::try_new("fixture").expect("token"),
        ordinal,
    )
}

#[test]
fn flange_profile_join_requires_unique_typed_children_and_matching_labels() {
    let fixture = Fixture::new();
    let features = vec![
        fixture.plate,
        fixture.bend,
        crate::test_support::sheet_metal::feature(300, &[]),
    ];
    let mut labels = vec![
        label(
            500,
            400,
            crate::feature::PLATE_CLASS_ID,
            &[51, 101, 201, 301],
        ),
        label(501, 100, crate::feature::PLATE_CLASS_ID, &[]),
        label(502, 200, super::super::BEND_CLASS, &[]),
        label(503, 300, super::super::CORNER_CLASS, &[]),
    ];
    assert_eq!(
        members(&flange(), &features, &labels, |ordinal| ordinal == 50),
        Some(Members {
            sketch: 50,
            plate: 100,
            bend: 200,
            corner: 300
        })
    );
    assert!(members(&flange(), &features, &labels, |_| false).is_none());
    labels.push(labels[1].clone());
    assert!(members(&flange(), &features, &labels, |_| true).is_none());
    labels.pop();
    labels[2] = label(502, 200, crate::feature::PLATE_CLASS_ID, &[]);
    assert!(members(&flange(), &features, &labels, |_| true).is_none());
}

#[test]
fn a_generated_attachment_requires_a_preceding_projected_result() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    let fixture = Fixture::new();
    let plate = attached(&fixture);
    let FeatureDefinition::Operation(FeatureOperation::SheetMetalAttachedPlate {
        attachment: EdgeSelection::Generated { edges, .. },
        ..
    }) = plate.evaluation.definition()
    else {
        panic!("attachment");
    };
    let mut producer = plate.clone();
    producer.id = edges[0].feature.clone();
    producer.ordinal = 0;
    producer.native_ref = Some("inventor:pmdc:feature#fixture-90".to_owned());
    producer.evaluation = FeatureEvaluation::from_definition(FeatureDefinition::Operation(
        FeatureOperation::Native {
            kind: cadmpeg_ir::features::NativeFeatureKind::Other("base".into()),
            parameters: BTreeMap::default(),
        },
    ));
    let mut items = vec![
        HistoryItem {
            record: 90,
            kind: crate::feature::history::HistoryNodeKind::Feature,
            node: node(90),
            label: None,
            feature: producer,
            result: None,
            neutral: false,
        },
        HistoryItem {
            record: 100,
            kind: crate::feature::history::HistoryNodeKind::Feature,
            node: node(100),
            label: None,
            feature: plate,
            result: None,
            neutral: true,
        },
    ];
    let inventory = FeatureInventory {
        features: vec![fixture.plate],
        ..FeatureInventory::default()
    };
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let mut refusals = Refusals::default();
    let mut operations = records_of(&items);
    assert_eq!(
        reject_unresolved_inputs(&ctx, &mut items, &mut operations, &inventory, &mut refusals)
            .expect("native fallback"),
        1
    );
    assert!(operations.is_empty());
    let notes = refusals.losses(crate::test_support::records::read(&[items[1]
        .feature
        .clone()]));
    assert_eq!(notes.len(), 1);
    let wire = json::to_string(&notes).expect("notes");
    assert!(wire.contains("feature.sheet-metal-plate-refused"));
    assert!(wire.contains("input-producer"));
    assert!(!items[1].neutral);
    assert_eq!(items[1].feature.ordinal, 1);
    assert!(matches!(
        items[1].feature.evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Native { .. })
    ));
}

#[test]
fn plate_and_bend_projection_is_all_or_nothing_in_history_order() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    let fixture = Fixture::new();
    let plate = attached(&fixture);
    let mut bend = plate.clone();
    bend.id = crate::feature::history_feature_id(&fixture.bend.identity).expect("bend");
    bend.native_ref = Some(fixture.bend.id());
    bend.ordinal = 2;
    bend.dependencies.insert(plate.id.clone());
    bend.evaluation = FeatureEvaluation::from_definition(
        bend_of(&fixture, &plate)
            .expect("bend")
            .definition()
            .expect("definition"),
    );
    let item = |feature: Feature, record| HistoryItem {
        record,
        kind: crate::feature::history::HistoryNodeKind::Feature,
        node: node(record),
        label: None,
        feature,
        result: None,
        neutral: true,
    };
    let inventory = FeatureInventory {
        features: vec![fixture.plate, fixture.bend],
        labels: vec![
            label(501, 100, crate::feature::PLATE_CLASS_ID, &[]),
            label(502, 200, super::super::BEND_CLASS, &[]),
        ],
        ..Default::default()
    };
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let complete = || vec![item(plate.clone(), 100), item(bend.clone(), 200)];
    let mut items = complete();
    let mut operations = records_of(&items);
    let mut refusals = Refusals::default();
    assert_eq!(
        reject_incomplete_pairs(&ctx, &mut items, &mut operations, &inventory, &mut refusals)
            .expect("pair"),
        0
    );
    assert!(refusals
        .losses(crate::test_support::records::read(
            &items.iter().map(|i| i.feature.clone()).collect::<Vec<_>>(),
        ))
        .is_empty());
    for missing in [0, 1] {
        let mut items = complete();
        let mut operations = records_of(&items);
        retain_native(&ctx, &mut items[missing], &mut operations, &inventory).expect("native");
        let mut refusals = Refusals::default();
        assert_eq!(
            reject_incomplete_pairs(&ctx, &mut items, &mut operations, &inventory, &mut refusals)
                .expect("pair"),
            1
        );
        // Only a plate carries a refusal; a refused bend is counted by its own loss.
        let notes = refusals.losses(crate::test_support::records::read(
            &items.iter().map(|i| i.feature.clone()).collect::<Vec<_>>(),
        ));
        assert_eq!(notes.len(), missing);
        if missing == 1 {
            assert!(json::to_string(&notes)
                .expect("notes")
                .contains("bend-pair"));
        }
        assert!(items.iter().all(|item| !item.neutral
            && matches!(
                item.feature.evaluation.definition(),
                FeatureDefinition::Operation(FeatureOperation::Native { .. })
            )));
        let losses = super::super::native_kind_losses(
            &inventory,
            crate::test_support::records::read(
                &items.iter().map(|i| i.feature.clone()).collect::<Vec<_>>(),
            ),
        );
        assert_eq!(losses.len(), 2);
        let wire = json::to_string(&losses).expect("losses");
        assert!(wire.contains("feature.sheet-metal-attachment-controls-native"));
        assert!(wire.contains("feature.sheet-metal-bend-controls-native"));
    }
    let mut items = complete();
    items[1].feature.ordinal = 0;
    let mut operations = records_of(&items);
    let mut refusals = Refusals::default();
    assert_eq!(
        reject_incomplete_pairs(&ctx, &mut items, &mut operations, &inventory, &mut refusals)
            .expect("order"),
        2
    );
    assert_eq!(
        refusals
            .losses(crate::test_support::records::read(
                &items.iter().map(|i| i.feature.clone()).collect::<Vec<_>>()
            ))
            .len(),
        1
    );
}

#[test]
fn the_first_refusal_of_a_plate_is_kept_and_other_operations_have_none() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    let fixture = Fixture::new();
    let plate = attached(&fixture);
    let mut refusals = Refusals::default();
    let mut operations = records(std::slice::from_ref(&plate));
    let projected = operations.get(&fixture.plate.id());
    refusals.record(projected, &plate, PlateRefusal::InputProducer);
    refusals.record(projected, &plate, PlateRefusal::BendPair);
    let mut other = plate.clone();
    other.native_ref = Some("other".to_owned());
    other.evaluation = FeatureEvaluation::from_definition(FeatureDefinition::Operation(
        FeatureOperation::Native {
            kind: cadmpeg_ir::features::NativeFeatureKind::Other("base".into()),
            parameters: BTreeMap::default(),
        },
    ));
    refusals.record(operations.get("other"), &other, PlateRefusal::Style);
    let inventory = FeatureInventory {
        features: vec![fixture.plate.clone()],
        ..FeatureInventory::default()
    };
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let mut item = HistoryItem {
        record: 100,
        kind: crate::feature::history::HistoryNodeKind::Feature,
        node: node(100),
        label: None,
        feature: plate,
        result: None,
        neutral: true,
    };
    // A projected plate has no note; the same plate retained natively has one.
    assert!(refusals
        .losses(crate::test_support::records::read(&[item.feature.clone()]))
        .is_empty());
    retain_native(&ctx, &mut item, &mut operations, &inventory).expect("native");
    let notes = refusals.losses(crate::test_support::records::read(&[
        item.feature.clone(),
        other,
    ]));
    assert_eq!(notes.len(), 1);
    let wire = json::to_string(&notes).expect("notes");
    assert!(wire.contains("feature.sheet-metal-plate-refused"));
    assert!(wire.contains("input-producer"));
    assert!(!wire.contains("bend-pair"));
    assert!(!wire.contains("style"));
}

#[test]
fn a_native_plate_reports_the_first_direction_refusal() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    let fixture = Fixture::new();
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let feature =
        crate::feature::native_feature(&ctx, &fixture.plate.identity, None, fixture.plate.id())
            .expect("native plate");
    let mut refusals = Refusals::default();
    refusals.insert(fixture.plate.id(), PlateRefusal::FirstDirection);
    let notes = refusals.losses(crate::test_support::records::read(&[feature]));
    assert_eq!(notes.len(), 1);
    let wire = json::to_string(&notes).expect("notes");
    assert!(wire.contains("feature.sheet-metal-plate-refused"));
    assert!(wire.contains("first-direction"));
}

#[test]
fn the_result_slot_follows_the_plate_form() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let source = |fixture: &Fixture, ordinal: u32| {
        fixture
            .property(crate::test_support::sheet_metal::reference(ordinal))
            .expect("property")
            .id()
    };
    for (fixture, plate_result_property, bend_result_property) in
        [(Fixture::body(), 46, 46), (Fixture::new(), 13, 13)]
    {
        let index = crate::feature::tests::test_projection_index(
            &fixture.properties,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
        );
        let form = operands::PlateForm::of(&fixture.plate).expect("form");
        let (plate_id, plate) = form_result(&ctx, &fixture.plate, form, false, &index)
            .expect("plate result")
            .expect("charge");
        assert_eq!(plate.output_of, plate_id);
        assert_eq!(
            plate.native_ref.as_deref(),
            Some(source(&fixture, plate_result_property).as_str())
        );
        let (bend_id, bend) = form_result(&ctx, &fixture.bend, form, true, &index)
            .expect("bend result")
            .expect("charge");
        assert_eq!(bend.output_of, bend_id);
        assert_ne!(bend_id, plate_id);
        assert_eq!(
            bend.native_ref.as_deref(),
            Some(source(&fixture, bend_result_property).as_str())
        );
    }
    // A form reads only its own result slot.
    let body = Fixture::body();
    let index = crate::feature::tests::test_projection_index(
        &body.properties,
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    assert!(form_result(
        &ctx,
        &body.plate,
        operands::PlateForm::Collection,
        false,
        &index
    )
    .is_none());
    let collection = Fixture::new();
    let index = crate::feature::tests::test_projection_index(
        &collection.properties,
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    assert!(form_result(
        &ctx,
        &collection.plate,
        operands::PlateForm::Body,
        false,
        &index
    )
    .is_none());
}

fn selecting_fixture() -> Fixture {
    use crate::feature::{PmDcFeaturePropertyKind as Kind, PmDcFeatureReferenceFamily as Family};
    use crate::test_support::sheet_metal::{list, property, reference};
    let mut fixture = Fixture::new();
    fixture.properties.extend([
        property(
            11,
            &Kind::References {
                family: Family::SheetMetalAttachmentSelections,
                items: list(&[51]),
            },
        ),
        property(
            51,
            &Kind::SheetMetal {
                definition: super::super::SheetMetalProperty::EdgeSelection {
                    edges: reference(52),
                },
            },
        ),
        property(
            52,
            &Kind::References {
                family: Family::EdgeCollection,
                items: list(&[53]),
            },
        ),
        property(
            53,
            &Kind::EdgeItem {
                index_references: crate::pmdc::PmDcU32List::new(
                    2,
                    Some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                    vec![61],
                )
                .expect("indexes"),
                index_reference_value: -1,
                value: 0,
            },
        ),
    ]);
    fixture
}

/// The attachment result with its refusal; a decode error fails the test.
fn refusal(result: Result<EdgeRead, PlateError>) -> Result<EdgeRead, PlateRefusal> {
    result.map_err(|error| match error {
        PlateError::Refused(refusal) => refusal,
        PlateError::Codec(error) => panic!("attachment decode: {error}"),
    })
}

fn named_edge() -> GeneratedEdge {
    GeneratedEdge {
        feature: FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("test", "design", "feature"),
            IdentityKey::try_new("base").expect("key"),
        ),
        local_id: cadmpeg_core::text::NonBlankString::new("boundary").expect("name"),
    }
}

#[test]
fn the_attachment_names_a_missing_list_before_a_missing_edge_name() {
    // Property 11, the plate's slot-12 selection list, is absent.
    let fixture = Fixture::new();
    let index = crate::feature::tests::test_projection_index(
        &fixture.properties,
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    assert_eq!(
        refusal(attachment(
            &fixture.plate,
            &index,
            &FeatureInventory::default()
        )),
        Err(PlateRefusal::SelectionList)
    );
    // The list resolves, but the edge source has no generated name.
    let fixture = selecting_fixture();
    let mut index = crate::feature::tests::test_projection_index(
        &fixture.properties,
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    assert_eq!(
        refusal(attachment(
            &fixture.plate,
            &index,
            &FeatureInventory::default()
        )),
        Err(PlateRefusal::EdgeName)
    );
    // The source has an unnamed entry.
    index.edge_names.insert(("fixture".to_owned(), 61), None);
    assert_eq!(
        refusal(attachment(
            &fixture.plate,
            &index,
            &FeatureInventory::default()
        )),
        Err(PlateRefusal::EdgeName)
    );
    index
        .edge_names
        .insert(("fixture".to_owned(), 61), Some(named_edge()));
    let EdgeRead::Generated { edges, .. } = refusal(attachment(
        &fixture.plate,
        &index,
        &FeatureInventory::default(),
    ))
    .expect("generated") else {
        panic!("generated selection");
    };
    assert_eq!(edges.as_slice(), [named_edge()]);
}

#[test]
fn the_attachment_requires_wrappers_over_edge_collections() {
    use crate::feature::{PmDcFeaturePropertyKind as Kind, PmDcFeatureReferenceFamily as Family};
    use crate::test_support::sheet_metal::{list, property};
    for (slot, replacement) in [
        // The wrapper is not an edge selection.
        (
            51,
            Kind::Boolean {
                name: String::new(),
                name_value: 0,
                value: true,
            },
        ),
        // The wrapper names a face collection.
        (
            52,
            Kind::References {
                family: Family::FaceCollection,
                items: list(&[53]),
            },
        ),
        // The list is another reference family.
        (
            11,
            Kind::References {
                family: Family::EdgeCollection,
                items: list(&[51]),
            },
        ),
    ] {
        let mut fixture = selecting_fixture();
        fixture
            .properties
            .retain(|p| p.identity.record_ordinal + 1 != slot);
        fixture.properties.push(property(slot, &replacement));
        let mut index = crate::feature::tests::test_projection_index(
            &fixture.properties,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
        );
        index
            .edge_names
            .insert(("fixture".to_owned(), 61), Some(named_edge()));
        assert_eq!(
            refusal(attachment(
                &fixture.plate,
                &index,
                &FeatureInventory::default()
            )),
            Err(PlateRefusal::SelectionList),
            "property {slot}"
        );
    }
}

#[test]
fn a_repeated_generated_edge_is_refused_as_an_edge_name() {
    use crate::feature::{PmDcFeaturePropertyKind as Kind, PmDcFeatureReferenceFamily as Family};
    use crate::test_support::sheet_metal::{list, property};
    let mut fixture = selecting_fixture();
    fixture
        .properties
        .retain(|p| p.identity.record_ordinal + 1 != 52);
    fixture.properties.push(property(
        52,
        &Kind::References {
            family: Family::EdgeCollection,
            items: list(&[53, 53]),
        },
    ));
    let mut index = crate::feature::tests::test_projection_index(
        &fixture.properties,
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    index
        .edge_names
        .insert(("fixture".to_owned(), 61), Some(named_edge()));
    assert_eq!(
        refusal(attachment(
            &fixture.plate,
            &index,
            &FeatureInventory::default()
        )),
        Err(PlateRefusal::EdgeName)
    );
}

fn stored_edge(item: u32) -> historical::SelectedEdge {
    let point = |x| {
        cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            x, 0.0, 0.0,
        ))
        .expect("point")
    };
    historical::SelectedEdge {
        owner: 7,
        owners: 1,
        generators: 1,
        item,
        geometry: crate::feature::edge_selection::geometry::EdgeGeometry {
            start: point(0.0),
            end: point(2.0),
            interior: point(1.0),
            tangent: cadmpeg_ir::units::UnitVector3::X_AXIS,
        },
        faces: None,
    }
}

#[test]
fn an_unnamed_attachment_edge_selects_its_stored_input_revision() {
    let fixture = selecting_fixture();
    let index = crate::feature::tests::test_projection_index(
        &fixture.properties,
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    let mut inventory = FeatureInventory::default();
    assert_eq!(
        refusal(attachment(&fixture.plate, &index, &inventory)),
        Err(PlateRefusal::EdgeName)
    );
    // Edge item 53 has record ordinal 52 and names selector source 61.
    let key = ("fixture".to_owned(), 61);
    inventory
        .edge_inputs
        .historical_generators
        .insert(key.clone(), vec![5]);
    // A revision selected through another edge item does not select this item.
    inventory
        .edge_inputs
        .historical
        .insert(key.clone(), stored_edge(99));
    assert_eq!(
        refusal(attachment(&fixture.plate, &index, &inventory)),
        Err(PlateRefusal::EdgeName)
    );
    inventory
        .edge_inputs
        .historical
        .insert(key.clone(), stored_edge(52));
    // A revision without its selector generators has no producer.
    inventory.edge_inputs.historical_generators.remove(&key);
    assert_eq!(
        refusal(attachment(&fixture.plate, &index, &inventory)),
        Err(PlateRefusal::EdgeName)
    );
    inventory
        .edge_inputs
        .historical_generators
        .insert(key, vec![5]);
    let EdgeRead::Historical {
        state,
        edges,
        native,
    } = refusal(attachment(&fixture.plate, &index, &inventory)).expect("historical")
    else {
        panic!("historical selection");
    };
    assert_eq!(state, historical::state_id(&fixture.plate).expect("state"));
    assert_eq!(
        edges,
        [InputEdge {
            id: historical::edge_id("fixture", 61).expect("edge"),
            selector: 61,
            sample: stored_edge(52).geometry,
        }]
    );
    assert_eq!(native, "inventor:pmdc:feature-property#fixture-10");
    // A generated name, when present, proves the edge first.
    let mut index = index;
    index
        .edge_names
        .insert(("fixture".to_owned(), 61), Some(named_edge()));
    assert!(matches!(
        refusal(attachment(&fixture.plate, &index, &inventory)),
        Ok(EdgeRead::Generated { .. })
    ));
}

#[test]
fn a_historical_attachment_requires_preceding_projected_generators() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    let fixture = selecting_fixture();
    let generator = crate::test_support::sheet_metal::feature(90, &[]);
    assert_ne!(
        generator.header.source_index,
        fixture.plate.header.source_index
    );
    let mut plate = attached(&fixture);
    plate.evaluation.edit(|definition, _| {
        if let FeatureDefinition::Operation(FeatureOperation::SheetMetalAttachedPlate {
            attachment,
            ..
        }) = definition
        {
            *attachment = EdgeSelection::historical(
                historical::state_id(&fixture.plate).expect("state"),
                vec![historical::edge_id("fixture", 61).expect("edge")],
                "inventor:pmdc:feature-property#fixture-10".to_owned(),
            )
            .expect("historical");
        }
    });
    let mut producer = plate.clone();
    producer.id = crate::feature::history_feature_id(&generator.identity).expect("producer");
    producer.native_ref = Some(generator.id());
    producer.ordinal = 0;
    producer.evaluation = FeatureEvaluation::from_definition(FeatureDefinition::Operation(
        FeatureOperation::Native {
            kind: cadmpeg_ir::features::NativeFeatureKind::Other("base".into()),
            parameters: BTreeMap::default(),
        },
    ));
    let result = FeatureResultTopology::new(
        cadmpeg_ir::ids::FeatureResultTopologyId::mint("test:model:feature-result#producer")
            .expect("result"),
        producer.id.clone(),
        cadmpeg_ir::features::evaluation::FeatureResultMembers::new(
            vec![cadmpeg_core::text::NonBlankString::new("body").expect("body")],
            vec![],
            vec![],
            vec![],
        )
        .expect("members"),
        None,
    );
    let items = |neutral: bool| {
        vec![
            HistoryItem {
                record: 90,
                kind: crate::feature::history::HistoryNodeKind::Feature,
                node: node(90),
                label: None,
                feature: producer.clone(),
                result: neutral.then(|| result.clone()),
                neutral,
            },
            HistoryItem {
                record: 100,
                kind: crate::feature::history::HistoryNodeKind::Feature,
                node: node(100),
                label: None,
                feature: plate.clone(),
                result: None,
                neutral: true,
            },
        ]
    };
    let mut inventory = FeatureInventory {
        features: vec![fixture.plate.clone(), generator.clone()],
        properties: fixture.properties.clone(),
        ..FeatureInventory::default()
    };
    inventory.edge_inputs.historical_generators.insert(
        ("fixture".to_owned(), 61),
        vec![generator.header.source_index],
    );
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    // The generating feature is a preceding neutral producer.
    let mut accepted = items(true);
    let mut refusals = Refusals::default();
    assert_eq!(
        reject_unresolved_inputs(
            &ctx,
            &mut accepted,
            &mut records_of(&items(true)),
            &inventory,
            &mut refusals
        )
        .expect("accepted"),
        0
    );
    assert!(accepted[1].neutral);
    // A native generator leaves the plate native.
    let mut rejected = items(false);
    assert_eq!(
        reject_unresolved_inputs(
            &ctx,
            &mut rejected,
            &mut records_of(&items(false)),
            &inventory,
            &mut refusals
        )
        .expect("rejected"),
        1
    );
    assert!(!rejected[1].neutral);
    let wire = json::to_string(&refusals.losses(crate::test_support::records::read(&[
        rejected[1].feature.clone(),
    ])))
    .expect("notes");
    assert!(wire.contains("input-producer"));
    // A generator that names no feature record of the segment leaves it native.
    inventory
        .edge_inputs
        .historical_generators
        .insert(("fixture".to_owned(), 61), vec![u32::MAX]);
    let mut unknown = items(true);
    assert_eq!(
        reject_unresolved_inputs(
            &ctx,
            &mut unknown,
            &mut records_of(&items(true)),
            &inventory,
            &mut Refusals::default()
        )
        .expect("unknown"),
        1
    );
}

/// A pattern feature record at `ordinal`, with the header of a feature record.
fn pattern_record(ordinal: u32, source_index: Option<u32>) -> crate::feature::PmDcPatternFeature {
    let base = crate::test_support::sheet_metal::feature(ordinal, &[]);
    let mut payload = cadmpeg_core::serde_erase::json::to_value(&*base).expect("payload");
    let fields = payload.as_object_mut().expect("object");
    if let Some(source_index) = source_index {
        fields["header"]["source_index"] = source_index.into();
    }
    let participants = fields["properties"].clone();
    fields.insert("participants".into(), participants);
    fields.insert("family".into(), "rectangular".into());
    fields.insert("property_slots".into(), cadmpeg_core::json!([]));
    fields.insert("control".into(), 0.into());
    fields.insert("extension_values".into(), cadmpeg_core::json!([]));
    crate::record_identity::Located::new(
        cadmpeg_core::serde_erase::json::from_value(payload).expect("pattern"),
        crate::record_identity::RecordTypeId::from_bytes(
            crate::feature::RECTANGULAR_PATTERN_FEATURE_TYPE,
        ),
        IdentityKey::try_new("fixture").expect("token"),
        ordinal,
    )
}

#[test]
fn a_pattern_feature_generates_a_historical_attachment_edge() {
    let fixture = selecting_fixture();
    let pattern = pattern_record(91, None);
    let feature = crate::test_support::sheet_metal::feature(90, &[]);
    let mut plate = attached(&fixture);
    plate.evaluation.edit(|definition, _| {
        if let FeatureDefinition::Operation(FeatureOperation::SheetMetalAttachedPlate {
            attachment,
            ..
        }) = definition
        {
            *attachment = EdgeSelection::historical(
                historical::state_id(&fixture.plate).expect("state"),
                vec![historical::edge_id("fixture", 61).expect("edge")],
                "inventor:pmdc:feature-property#fixture-10".to_owned(),
            )
            .expect("historical");
        }
    });
    let mut inventory = FeatureInventory {
        features: vec![fixture.plate.clone(), feature.clone()],
        pattern_features: vec![pattern.clone()],
        properties: fixture.properties.clone(),
        ..FeatureInventory::default()
    };
    let generators = &mut inventory.edge_inputs.historical_generators;
    generators.insert(
        ("fixture".to_owned(), 61),
        vec![pattern.header.source_index],
    );
    assert_eq!(
        historical_producers(&plate, &inventory).expect("producers"),
        Some(vec![
            crate::feature::history_feature_id(&pattern.identity).expect("id")
        ])
    );
    // A source index shared by a feature record and a pattern feature record
    // names no unique generator.
    inventory.edge_inputs.historical_generators.insert(
        ("fixture".to_owned(), 61),
        vec![feature.header.source_index],
    );
    inventory.pattern_features = vec![pattern_record(91, Some(feature.header.source_index))];
    assert_eq!(
        historical_producers(&plate, &inventory).expect("producers"),
        None
    );
}

/// The 17-property plate of a plate-and-bend face record: slot 5 holds the
/// joined-edge collection and slot 12 is null.
fn joined_edge_fixture() -> Fixture {
    let mut fixture = selecting_fixture();
    fixture.plate = crate::test_support::sheet_metal::feature(
        100,
        &[1, 2, 3, 4, 5, 52, 0, 6, 7, 8, 9, 10, 0, 12, 0, 13, 14],
    );
    fixture
}

#[test]
fn a_seventeen_property_plate_selects_its_joined_edge_through_slot_five() {
    let fixture = joined_edge_fixture();
    let mut index = crate::feature::tests::test_projection_index(
        &fixture.properties,
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    assert_eq!(
        refusal(attachment(
            &fixture.plate,
            &index,
            &FeatureInventory::default()
        )),
        Err(PlateRefusal::EdgeName)
    );
    index
        .edge_names
        .insert(("fixture".to_owned(), 61), Some(named_edge()));
    let EdgeSelection::Generated { edges, native } = refusal(attachment(
        &fixture.plate,
        &index,
        &FeatureInventory::default(),
    ))
    .expect("generated") else {
        panic!("generated selection");
    };
    assert_eq!(edges.as_slice(), [named_edge()]);
    assert_eq!(native.as_str(), "inventor:pmdc:feature-property#fixture-51");
    // A stored input revision selects the same edge without a generated name.
    let index = crate::feature::tests::test_projection_index(
        &fixture.properties,
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    let mut inventory = FeatureInventory::default();
    let key = ("fixture".to_owned(), 61);
    inventory
        .edge_inputs
        .historical_generators
        .insert(key.clone(), vec![5]);
    inventory
        .edge_inputs
        .historical
        .insert(key, stored_edge(52));
    let EdgeSelection::Historical { edges, native, .. } =
        refusal(attachment(&fixture.plate, &index, &inventory)).expect("historical")
    else {
        panic!("historical selection");
    };
    assert_eq!(
        edges.iter().cloned().collect::<Vec<_>>(),
        [historical::edge_id("fixture", 61).expect("edge")]
    );
    assert_eq!(native.as_str(), "inventor:pmdc:feature-property#fixture-51");
}

#[test]
fn the_joined_edge_collection_has_one_edge_item() {
    use crate::feature::{PmDcFeaturePropertyKind as Kind, PmDcFeatureReferenceFamily as Family};
    use crate::test_support::sheet_metal::{list, property};
    for items in [&[][..], &[53, 53][..]] {
        let mut fixture = joined_edge_fixture();
        fixture
            .properties
            .retain(|p| p.identity.record_ordinal + 1 != 52);
        fixture.properties.push(property(
            52,
            &Kind::References {
                family: Family::EdgeCollection,
                items: list(items),
            },
        ));
        let mut index = crate::feature::tests::test_projection_index(
            &fixture.properties,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
        );
        index
            .edge_names
            .insert(("fixture".to_owned(), 61), Some(named_edge()));
        assert_eq!(
            refusal(attachment(
                &fixture.plate,
                &index,
                &FeatureInventory::default()
            )),
            Err(PlateRefusal::SelectionList),
            "{} items",
            items.len()
        );
    }
}

#[test]
fn a_seventeen_property_plate_without_a_joined_edge_or_list_stores_no_selection() {
    let mut fixture = selecting_fixture();
    fixture.plate = crate::test_support::sheet_metal::feature(
        100,
        &[1, 2, 3, 4, 5, 0, 0, 6, 7, 8, 9, 10, 0, 12, 0, 13, 14],
    );
    let index = crate::feature::tests::test_projection_index(
        &fixture.properties,
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    assert_eq!(
        refusal(attachment(
            &fixture.plate,
            &index,
            &FeatureInventory::default()
        )),
        Err(PlateRefusal::AttachmentNotStored)
    );
}

#[test]
fn the_joined_edge_collection_supplies_the_selection_sources() {
    fn find(
        fixture: &Fixture,
        reference: crate::pmdc::PmDcReference,
    ) -> Option<&crate::feature::PmDcFeatureProperty> {
        fixture
            .properties
            .iter()
            .find(|p| Some(p.identity.record_ordinal) == reference.record_ordinal())
    }
    let joined = joined_edge_fixture();
    assert_eq!(
        operands::selection_slot(&joined.plate),
        operands::JOINED_EDGE_SLOT
    );
    assert_eq!(
        operands::selection_sources(&joined.plate, |r| find(&joined, r)),
        Some(vec![61])
    );
    let listed = selecting_fixture();
    assert_eq!(
        operands::selection_slot(&listed.plate),
        operands::SELECTION_LIST_SLOT
    );
    assert_eq!(
        operands::selection_sources(&listed.plate, |r| find(&listed, r)),
        Some(vec![61])
    );
    // A 15-property plate has no slot-5 form.
    let mut body = Fixture::body();
    body.plate = crate::test_support::sheet_metal::feature(
        100,
        &[1, 2, 3, 4, 5, 52, 46, 6, 7, 8, 9, 10, 0, 12, 0],
    );
    assert_eq!(
        operands::selection_slot(&body.plate),
        operands::SELECTION_LIST_SLOT
    );
    assert_eq!(
        operands::selection_sources(&body.plate, |r| find(&body, r)),
        None
    );
}

#[test]
fn a_fifteen_property_plate_stores_no_attachment_selection() {
    let mut fixture = Fixture::body();
    fixture.plate = crate::test_support::sheet_metal::feature(
        100,
        &[1, 2, 3, 4, 5, 0, 46, 6, 7, 8, 9, 10, 0, 12, 0],
    );
    let index = crate::feature::tests::test_projection_index(
        &fixture.properties,
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
        &[],
    );
    assert_eq!(
        refusal(attachment(
            &fixture.plate,
            &index,
            &FeatureInventory::default()
        )),
        Err(PlateRefusal::AttachmentNotStored)
    );
    // The loss names the missing selection, not a refused check.
    let mut native = attached(&fixture);
    native.evaluation = FeatureEvaluation::from_definition(FeatureDefinition::Operation(
        FeatureOperation::Native {
            kind: cadmpeg_ir::features::NativeFeatureKind::Other("plate".into()),
            parameters: BTreeMap::default(),
        },
    ));
    let mut refusals = Refusals::default();
    refusals.insert(fixture.plate.id(), PlateRefusal::AttachmentNotStored);
    let wire =
        serde_json::to_string(&refusals.losses(crate::test_support::records::read(&[native])))
            .expect("notes");
    assert!(wire.contains("feature.sheet-metal-plate-attachment-not-stored"));
    assert!(!wire.contains("feature.sheet-metal-plate-refused"));
}
