// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::maps::ProfileRead;
use crate::feature::node::Nodes;
use crate::feature::operation::operands::{GeneratedEdge, InputEdge};
use crate::feature::result::FeatureResult;
use crate::test_support::sheet_metal::Fixture;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::IdentityKey;

#[derive(Clone)]
struct TestFeature {
    node: Node,
    operation: Option<Operation>,
}

fn attached(fixture: &Fixture) -> TestFeature {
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
    let mut node =
        Node::feature(&fixture.plate.identity, fixture.plate.id(), 0, None).expect("node");
    node.ordinal = 1;
    let attachment = EdgeRead::Generated {
        edges: vec![GeneratedEdge {
            feature: FeatureId::compose(
                &cadmpeg_ir::identity_namespace!("test", "design", "feature"),
                IdentityKey::try_new("base").expect("key"),
            ),
            local_id: cadmpeg_core::text::NonBlankString::new("boundary").expect("name"),
        }],
        native: "inventor:pmdc:feature-property#fixture-10".to_owned(),
    };
    TestFeature {
        node,
        operation: Some(Operation::AttachedPlate {
            profile: ProfileRead::Native("profile".to_owned()),
            thickness: values.thickness,
            side: values.side,
            attachment,
        }),
    }
}

fn records(features: &[TestFeature]) -> Operations {
    features
        .iter()
        .filter_map(|f| Some((f.node.record.clone(), f.operation.clone()?)))
        .collect()
}

fn bend_of(fixture: &Fixture, plate: &TestFeature) -> Option<Operation> {
    bend_record(
        &plate.node.id,
        plate.operation.as_ref()?,
        (&fixture.plate, &fixture.bend),
        fixture.values(),
        |reference| fixture.property(reference),
    )
}

fn node(feature: &TestFeature) -> Node {
    feature.node.clone()
}

fn item(feature: &TestFeature, record: u32, neutral: bool) -> HistoryItem<'static> {
    HistoryItem {
        record,
        node: node(feature),
        label: None,
        result: None,
        neutral,
    }
}

/// The losses of the plates that `nodes` and `operations` leave native.
fn plate_notes(
    refusals: &Refusals,
    nodes: &[Node],
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    refusals.losses(Nodes { nodes, operations })
}

fn nodes(items: &[HistoryItem<'_>]) -> Vec<Node> {
    items.iter().map(|item| item.node.clone()).collect()
}

#[test]
fn bend_owns_the_dimensions_and_names_the_separate_flat_plate() {
    let fixture = Fixture::new();
    let plate = attached(&fixture);
    let Some(Operation::Bend(read)) = bend_of(&fixture, &plate) else {
        panic!("bend");
    };
    assert_eq!(read.plate, plate.node.id);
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
    plate.operation = None;
    assert!(bend_of(&fixture, &plate).is_none());
    let mut plate = attached(&fixture);
    if let Some(Operation::AttachedPlate { attachment, .. }) = &mut plate.operation {
        *attachment = EdgeRead::Native("unread".into());
    }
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
    bend.node.record = fixture.bend.id();
    bend.operation = bend_of(&fixture, &plate);
    let features = [plate, bend];
    let nodes = features.iter().map(node).collect::<Vec<_>>();
    let operations = records(&features);
    let losses = super::super::retained_control_losses(Nodes {
        nodes: &nodes,
        operations: &operations,
    });
    assert_eq!(losses.len(), 3);
    let text = json::to_string(&losses).expect("losses");
    assert!(text.contains("feature.sheet-metal-attachment-controls-retained"));
    assert!(text.contains("feature.sheet-metal-bend-controls-retained"));
    assert!(text.contains("slot-10 Boolean"));
    assert!(text.contains("feature.sheet-metal-style-forms-native"));
    assert!(!text.contains("feature.sheet-metal-bend-line-unresolved"));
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
    let Some(Operation::AttachedPlate {
        attachment: EdgeRead::Generated { edges, .. },
        ..
    }) = &plate.operation
    else {
        panic!("attachment")
    };
    let mut producer = plate.clone();
    producer.node.id = edges[0].feature.clone();
    producer.node.ordinal = 0;
    producer.node.record = "inventor:pmdc:feature#fixture-90".to_owned();
    producer.operation = None;
    let features = [producer.clone(), plate.clone()];
    let mut items = vec![item(&producer, 90, false), item(&plate, 100, true)];
    let inventory = FeatureInventory {
        features: vec![fixture.plate],
        ..FeatureInventory::default()
    };
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let mut refusals = Refusals::default();
    let mut operations = records(&features);
    assert_eq!(
        reject_unresolved_inputs(&ctx, &mut items, &mut operations, &inventory, &mut refusals)
            .expect("native fallback"),
        1
    );
    assert!(operations.is_empty());
    let notes = plate_notes(&refusals, &nodes(&items)[1..], &operations);
    assert_eq!(notes.len(), 1);
    let wire = json::to_string(&notes).expect("notes");
    assert!(wire.contains("feature.sheet-metal-plate-refused"));
    assert!(wire.contains("input-producer"));
    assert!(!items[1].neutral);
    assert_eq!(items[1].node.ordinal, 1);
    assert!(items[1].node.native(&operations).is_some());
}

#[test]
fn plate_and_bend_projection_is_all_or_nothing_in_history_order() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    let fixture = Fixture::new();
    let plate = attached(&fixture);
    let mut bend = plate.clone();
    bend.node.id = crate::feature::history_feature_id(&fixture.bend.identity).expect("bend");
    bend.node.record = fixture.bend.id();
    bend.node.ordinal = 2;
    bend.operation = bend_of(&fixture, &plate);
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
    let features = [plate.clone(), bend.clone()];
    let complete = || vec![item(&plate, 100, true), item(&bend, 200, true)];
    let mut items = complete();
    let mut operations = records(&features);
    let mut refusals = Refusals::default();
    assert_eq!(
        reject_incomplete_pairs(&ctx, &mut items, &mut operations, &inventory, &mut refusals)
            .expect("pair"),
        0
    );
    assert!(plate_notes(&refusals, &nodes(&items), &operations).is_empty());
    for missing in [0, 1] {
        let mut items = complete();
        let mut operations = records(&features);
        retain_native(
            &ctx,
            &mut items[missing],
            &mut operations,
            &source_index(&inventory),
        )
        .expect("native");
        let mut refusals = Refusals::default();
        assert_eq!(
            reject_incomplete_pairs(&ctx, &mut items, &mut operations, &inventory, &mut refusals)
                .expect("pair"),
            1
        );
        // Only a plate carries a refusal; a refused bend is counted by its own loss.
        let notes = plate_notes(&refusals, &nodes(&items), &operations);
        assert_eq!(notes.len(), missing);
        if missing == 1 {
            assert!(json::to_string(&notes)
                .expect("notes")
                .contains("bend-pair"));
        }
        assert!(items
            .iter()
            .all(|item| !item.neutral && item.node.native(&operations).is_some()));
        let losses = super::super::native_kind_losses(
            &inventory,
            Nodes {
                nodes: &nodes(&items),
                operations: &operations,
            },
        );
        assert_eq!(losses.len(), 2);
        let wire = json::to_string(&losses).expect("losses");
        assert!(wire.contains("feature.sheet-metal-attachment-controls-native"));
        assert!(wire.contains("feature.sheet-metal-bend-controls-native"));
    }
    let mut items = complete();
    items[1].node.ordinal = 0;
    let mut operations = records(&features);
    let mut refusals = Refusals::default();
    assert_eq!(
        reject_incomplete_pairs(&ctx, &mut items, &mut operations, &inventory, &mut refusals)
            .expect("order"),
        2
    );
    assert_eq!(plate_notes(&refusals, &nodes(&items), &operations).len(), 1);
}

#[test]
fn the_first_refusal_of_a_plate_is_kept_and_other_operations_have_none() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    let fixture = Fixture::new();
    let plate = attached(&fixture);
    let mut refusals = Refusals::default();
    let mut operations = records(std::slice::from_ref(&plate));
    let projected = operations.get(&fixture.plate.id());
    refusals.record(projected, &node(&plate), PlateRefusal::InputProducer);
    refusals.record(projected, &node(&plate), PlateRefusal::BendPair);
    let mut other = plate.clone();
    other.node.record = "other".to_owned();
    other.operation = None;
    refusals.record(operations.get("other"), &node(&other), PlateRefusal::Style);
    let inventory = FeatureInventory {
        features: vec![fixture.plate.clone()],
        ..FeatureInventory::default()
    };
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let mut item = item(&plate, 100, true);
    // A projected plate has no note; the same plate retained natively has one.
    assert!(plate_notes(&refusals, &[item.node.clone()], &operations).is_empty());
    retain_native(&ctx, &mut item, &mut operations, &source_index(&inventory)).expect("native");
    let notes = plate_notes(&refusals, &[item.node.clone(), node(&other)], &operations);
    assert_eq!(notes.len(), 1);
    let wire = json::to_string(&notes).expect("notes");
    assert!(wire.contains("feature.sheet-metal-plate-refused"));
    assert!(wire.contains("input-producer"));
    assert!(!wire.contains("bend-pair"));
    assert!(!wire.contains("style"));
}

#[test]
fn a_native_plate_reports_the_first_direction_refusal() {
    let fixture = Fixture::new();
    let node =
        Node::feature(&fixture.plate.identity, fixture.plate.id(), 0, None).expect("native plate");
    let mut refusals = Refusals::default();
    refusals.insert(fixture.plate.id(), PlateRefusal::FirstDirection);
    let notes = refusals.losses(Nodes {
        nodes: &[node],
        operations: &Operations::new(),
    });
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
        let plate = form_result(&ctx, &fixture.plate, form, false, &index)
            .expect("plate result")
            .expect("charge");
        let id = |source: &PmDcFeature| {
            crate::feature::history_feature_id(&source.identity).expect("id")
        };
        assert_eq!(plate.output_of, id(&fixture.plate));
        assert_eq!(
            Some(plate.native_ref.as_str()),
            Some(source(&fixture, plate_result_property).as_str())
        );
        let bend = form_result(&ctx, &fixture.bend, form, true, &index)
            .expect("bend result")
            .expect("charge");
        assert_eq!(bend.output_of, id(&fixture.bend));
        assert_eq!(
            Some(bend.native_ref.as_str()),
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
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, 0.0, 0.0))
            .expect("point")
    };
    historical::SelectedEdge {
        owner: 7,
        owners: 1,
        item,
        geometry: crate::feature::edge_selection::geometry::EdgeGeometry {
            start: point(0.0),
            end: point(2.0),
            interior: point(1.0),
            tangent: cadmpeg_ir::units::UnitVector3::X_AXIS,
        },
        faces: None,
        qualifier_assumed: false,
        fitted: false,
    }
}

#[test]
fn generated_attachment_does_not_require_a_stored_edge_sample() {
    let fixture = Fixture::new();
    let plate = attached(&fixture);
    let Some(Operation::AttachedPlate { attachment, .. }) = plate.operation else {
        panic!("attached plate");
    };
    let inventory = FeatureInventory::default();
    assert!(attachment_geometry(
        &attachment,
        "fixture",
        &[61],
        &inventory
    ));
    assert!(!attachment_geometry(
        &EdgeRead::Historical {
            edges: Vec::new(),
            native: "selection".to_owned(),
        },
        "fixture",
        &[61],
        &inventory,
    ));
    assert!(!attachment_geometry(
        &EdgeRead::Native("selection".to_owned()),
        "fixture",
        &[61],
        &inventory,
    ));
}

#[test]
fn partial_plate_forms_keep_their_attachment_controls() {
    use crate::test_support::sheet_metal::{feature, reference};
    for fixture in [Fixture::body(), Fixture::new()] {
        let control = plate_attachment(&fixture.plate, |reference| fixture.property(reference))
            .expect("plate attachment");
        assert_eq!(control, fixture.property(reference(5)).expect("attachment"));
    }
    let mut fixture = Fixture::new();
    let slots = [1, 2, 3, 4, 5, 0, 46, 6, 7, 0, 0, 0, 0, 0, 0];
    let source = feature(100, &slots);
    let attachment = plate_attachment(&source, |reference| fixture.property(reference))
        .expect("face attachment");
    assert_eq!(
        attachment,
        fixture
            .property(crate::test_support::sheet_metal::reference(5))
            .expect("attachment")
    );
    assert!(plate_attachment(&feature(100, &slots[..14]), |reference| {
        fixture.property(reference)
    })
    .is_none());
    let face = feature(100, &[1, 2, 3, 4, 5, 0, 0, 6, 7, 0, 0, 0, 0, 0, 0, 13, 14]);
    assert!(plate_attachment(&face, |reference| fixture.property(reference)).is_some());
    fixture.edit(14, |kind| {
        *kind = PmDcFeaturePropertyKind::Enumeration {
            family: crate::feature::PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 2,
        }
    });
    assert!(plate_attachment(&face, |reference| fixture.property(reference)).is_none());
}

#[test]
fn a_partial_plate_keeps_its_profile_selection_without_a_sketch_association() {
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
    let profile = partial_plate_profile(&fixture.plate, &index).expect("profile selection");
    assert!(matches!(profile, ProfileRead::Native(ref native)
        if native == &fixture.property(crate::test_support::sheet_metal::reference(1))
            .expect("profile selection").id()));
}

#[test]
fn partial_wall_and_bend_report_the_unread_selections() {
    let fixture = Fixture::new();
    let mut plate = attached(&fixture);
    plate.operation = Some(Operation::WallWithUnreadAttachment {
        profile: ProfileRead::Native("profile".to_owned()),
        thickness: fixture.values().thickness,
        side: Some(fixture.values().side),
        attachment: "attachment".to_owned(),
        selection: None,
    });
    let mut bend = plate.clone();
    bend.node.record = fixture.bend.id();
    bend.operation = Some(Operation::BendWithUnreadLine {
        native: fixture.bend.id(),
        inside_radius: cadmpeg_ir::scalar::NonNegativeLength::new(
            fixture.values().inside_radius.get(),
        )
        .expect("radius"),
        plate: None,
        controls: None,
    });
    let features = [plate, bend];
    let nodes = features.iter().map(node).collect::<Vec<_>>();
    let operations = records(&features);
    let losses = super::super::retained_control_losses(Nodes {
        nodes: &nodes,
        operations: &operations,
    });
    assert_eq!(losses.len(), 3);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSheetMetalAttachmentUnresolved.kind()
    );
    assert_eq!(
        losses[2].code,
        crate::loss::InventorLossCode::FeatureSheetMetalBendLineUnresolved.kind()
    );
    assert_eq!(
        losses[1].code,
        crate::loss::InventorLossCode::FeatureSheetMetalProfileUnresolved.kind()
    );
}

#[test]
fn an_unmapped_wall_side_keeps_its_control_and_reports_a_loss() {
    let mut fixture = Fixture::new();
    let values = fixture.values();
    let mut plate = attached(&fixture);
    fixture.edit(3, |kind| {
        *kind = PmDcFeaturePropertyKind::Enumeration {
            family: crate::feature::PmDcFeatureEnumFamily::PlateSide,
            type_value: 2,
            value: 99,
        };
    });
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
    assert_eq!(crate::feature::plate_side(&fixture.plate, &index), None);
    plate.operation = Some(Operation::WallWithUnreadAttachment {
        profile: ProfileRead::Native("profile".to_owned()),
        thickness: values.thickness,
        side: None,
        attachment: "attachment".to_owned(),
        selection: None,
    });
    let features = [plate];
    let nodes = features.iter().map(node).collect::<Vec<_>>();
    let operations = records(&features);
    let losses = super::super::retained_control_losses(Nodes {
        nodes: &nodes,
        operations: &operations,
    });
    assert_eq!(losses.len(), 3);
    assert!(losses.iter().any(|loss| loss.code
        == crate::loss::InventorLossCode::FeatureSheetMetalThicknessSideUnresolved.kind()));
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
    let EdgeRead::Historical { edges, native } =
        refusal(attachment(&fixture.plate, &index, &inventory)).expect("historical")
    else {
        panic!("historical selection");
    };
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
    if let Some(Operation::AttachedPlate { attachment, .. }) = &mut plate.operation {
        *attachment = EdgeRead::Historical {
            edges: vec![InputEdge {
                id: historical::edge_id("fixture", 61).expect("edge"),
                selector: 61,
                sample: crate::test_support::records::sample(),
            }],
            native: "inventor:pmdc:feature-property#fixture-10".to_owned(),
        };
    }
    let mut producer = plate.clone();
    producer.node.id = crate::feature::history_feature_id(&generator.identity).expect("producer");
    producer.node.record = generator.id();
    producer.node.ordinal = 0;
    producer.operation = None;
    let result = FeatureResult::new(
        &generator.identity,
        vec![cadmpeg_core::text::NonBlankString::new("body").expect("body")],
        generator.id(),
    )
    .expect("result")
    .expect("body");
    let items = |neutral: bool| {
        vec![
            HistoryItem {
                result: neutral.then(|| result.clone()),
                ..item(&producer, 90, neutral)
            },
            item(&plate, 100, true),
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
            &mut records(&[producer.clone(), plate.clone()]),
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
            &mut records(&[producer.clone(), plate.clone()]),
            &inventory,
            &mut refusals
        )
        .expect("rejected"),
        1
    );
    assert!(!rejected[1].neutral);
    inventory
        .edge_inputs
        .selectors
        .push(native_attachment_selector(61, 0x8000_000a));
    let mut native_pick = items(false);
    assert_eq!(
        reject_unresolved_inputs(
            &ctx,
            &mut native_pick,
            &mut records(&[producer.clone(), plate.clone()]),
            &inventory,
            &mut Refusals::default(),
        )
        .expect("stored native selector"),
        0
    );
    assert!(native_pick[1].neutral);
    inventory.edge_inputs.selectors.clear();
    let wire = json::to_string(&plate_notes(
        &refusals,
        &nodes(&rejected)[1..],
        &Operations::new(),
    ))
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
            &mut records(&[producer.clone(), plate.clone()]),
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
    if let Some(Operation::AttachedPlate { attachment, .. }) = &mut plate.operation {
        *attachment = EdgeRead::Historical {
            edges: vec![InputEdge {
                id: historical::edge_id("fixture", 61).expect("edge"),
                selector: 61,
                sample: crate::test_support::records::sample(),
            }],
            native: "inventor:pmdc:feature-property#fixture-10".to_owned(),
        };
    }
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
    let producers = |inventory: &FeatureInventory| {
        historical_producers(
            &node(&plate),
            inventory,
            &source_index(inventory),
            &property_index(inventory),
            &generator_index(inventory),
        )
        .expect("producers")
    };
    assert_eq!(
        producers(&inventory),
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
    assert_eq!(producers(&inventory), None);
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
    let EdgeRead::Generated { edges, native } = refusal(attachment(
        &fixture.plate,
        &index,
        &FeatureInventory::default(),
    ))
    .expect("generated") else {
        panic!("generated selection");
    };
    let edge = named_edge();
    assert_eq!(
        edges,
        vec![GeneratedEdge {
            feature: edge.feature,
            local_id: edge.local_id
        }]
    );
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
    let EdgeRead::Historical { edges, native, .. } =
        refusal(attachment(&fixture.plate, &index, &inventory)).expect("historical")
    else {
        panic!("historical selection");
    };
    assert_eq!(
        edges.iter().map(|edge| edge.id.clone()).collect::<Vec<_>>(),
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
    native.operation = None;
    let mut refusals = Refusals::default();
    refusals.insert(fixture.plate.id(), PlateRefusal::AttachmentNotStored);
    let wire = serde_json::to_string(&plate_notes(
        &refusals,
        &[node(&native)],
        &records(&[native]),
    ))
    .expect("notes");
    assert!(wire.contains("feature.sheet-metal-plate-attachment-not-stored"));
    assert!(!wire.contains("feature.sheet-metal-plate-refused"));
}

#[test]
fn a_wall_with_a_refused_attachment_is_not_reported_as_native() {
    let fixture = Fixture::new();
    let mut plate = attached(&fixture);
    plate.operation = Some(Operation::WallWithUnreadAttachment {
        profile: ProfileRead::Native("profile".to_owned()),
        thickness: fixture.values().thickness,
        side: Some(fixture.values().side),
        attachment: "attachment".to_owned(),
        selection: None,
    });
    for refusal in [PlateRefusal::AttachmentNotStored, PlateRefusal::Relief] {
        let detail = refusal.detail();
        let mut refusals = Refusals::default();
        refusals.insert(fixture.plate.id(), refusal);
        let notes = plate_notes(
            &refusals,
            &[node(&plate)],
            &records(std::slice::from_ref(&plate)),
        );
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].code,
            crate::loss::InventorLossCode::FeatureSheetMetalWallAttachmentRefused.kind()
        );
        assert!(notes[0].message.contains(detail));
        assert!(!notes[0].message.contains("as native"));
    }
}

fn native_attachment_selector(source: u32, body: u32) -> historical::StoredSelector {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    for word in [0_u32, 0, 0, 0x8000_0003, source, u32::MAX] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&[1, 5]);
    for word in [body, 19_u32, 0, 19] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    for values in [&[5_u32][..], &[][..]] {
        bytes.extend_from_slice(&8_u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
        bytes.extend_from_slice(&u32::try_from(values.len()).expect("list").to_le_bytes());
        if !values.is_empty() {
            bytes.extend_from_slice(&[8, 0, 0, 0]);
        }
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.push(0);
    for word in [0x8000_0035_u32, 0x8000_0004, 7] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    historical::parse(&ctx, View::over_retained(&bytes), 29)
        .expect("selector")
        .expect("stored")
}

#[test]
fn several_attachment_selectors_keep_order_and_witnesses_without_resolved_identity() {
    use crate::feature::PmDcFeaturePropertyKind as Kind;
    let mut fixture = selecting_fixture();
    fixture
        .properties
        .retain(|p| p.identity.record_ordinal != 52);
    fixture
        .properties
        .push(crate::test_support::sheet_metal::property(
            53,
            &Kind::EdgeItem {
                index_references: crate::pmdc::PmDcU32List::new(
                    2,
                    Some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                    vec![62, 61],
                )
                .expect("indexes"),
                index_reference_value: -1,
                value: 0,
            },
        ));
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
    for source in [61, 62] {
        inventory
            .edge_inputs
            .selectors
            .push(native_attachment_selector(source, 0x8000_000a));
        inventory
            .edge_inputs
            .geometry
            .insert(("fixture".to_owned(), source), stored_edge(52).geometry);
    }
    let EdgeRead::Historical { edges, .. } =
        refusal(attachment(&fixture.plate, &index, &inventory)).expect("native picks")
    else {
        panic!("witnessed picks");
    };
    assert_eq!(
        edges.iter().map(|edge| edge.selector).collect::<Vec<_>>(),
        [62, 61]
    );
    assert!(edges
        .iter()
        .all(|edge| edge.sample == stored_edge(52).geometry));
    inventory.edge_inputs.selectors[0] = native_attachment_selector(61, 0x8000_000b);
    assert_eq!(
        refusal(attachment(&fixture.plate, &index, &inventory)),
        Err(PlateRefusal::EdgeName)
    );
    inventory.edge_inputs.selectors.pop();
    assert_eq!(
        refusal(attachment(&fixture.plate, &index, &inventory)),
        Err(PlateRefusal::EdgeName)
    );
}

#[test]
fn a_plate_and_bend_pair_does_not_require_a_corner_child_or_flange_parent() {
    let fixture = selecting_fixture();
    let mut plate = attached(&fixture);
    if let Some(Operation::AttachedPlate { attachment, .. }) = &mut plate.operation {
        *attachment = EdgeRead::Historical {
            edges: [71, 73, 79]
                .into_iter()
                .map(|selector| InputEdge {
                    id: historical::edge_id("fixture", selector).expect("id"),
                    selector,
                    sample: stored_edge(52).geometry,
                })
                .collect(),
            native: "attachment".to_owned(),
        };
    }
    let mut inventory = FeatureInventory {
        features: vec![fixture.plate.clone(), fixture.bend.clone()],
        properties: fixture.properties.clone(),
        labels: vec![
            label(501, 100, crate::feature::PLATE_CLASS_ID, &[]),
            label(502, 200, super::super::BEND_CLASS, &[]),
        ],
        ..Default::default()
    };
    assert_eq!(
        bend_pairs(&inventory).get(&("fixture", 200)),
        Some(&Some(100))
    );
    let Operation::Bend(bend) = bend_of(&fixture, &plate).expect("paired bend") else {
        panic!("bend");
    };
    assert_eq!(bend.plate, plate.node.id);
    assert_eq!(
        Some(&bend.attachment),
        plate
            .operation
            .as_ref()
            .and_then(|op| op.edges().first().copied())
    );
    inventory.features.push(fixture.plate.clone());
    assert!(bend_pairs(&inventory).is_empty());
}

#[test]
fn a_local_relief_override_names_the_style_assumption() {
    let mut fixture = Fixture::new();
    fixture.edit(31, |kind| {
        if let crate::feature::PmDcFeaturePropertyKind::SheetMetal {
            definition: super::super::SheetMetalProperty::Enumeration { value, .. },
        } = kind
        {
            *value = 0;
        }
    });
    let plate = attached(&fixture);
    let bend = bend_of(&fixture, &plate).expect("bend");
    let node = Node::feature(&fixture.bend.identity, fixture.bend.id(), 0, None).expect("node");
    let operations = Operations::from([(fixture.bend.id(), bend)]);
    let inventory = FeatureInventory {
        features: vec![fixture.bend.clone()],
        properties: fixture.properties.clone(),
        sheet_metal_styles: vec![fixture.style.clone()],
        ..Default::default()
    };
    let losses = super::super::relief_form_losses(
        &inventory,
        Nodes {
            nodes: &[node],
            operations: &operations,
        },
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSheetMetalReliefStyleAssumed.kind()
    );
}

#[test]
fn an_attachment_that_names_the_seam_gap_charges_the_width_assumption() {
    let mut fixture = Fixture::new();
    fixture.edit(5, |kind| {
        if let crate::feature::PmDcFeaturePropertyKind::SheetMetal {
            definition: super::super::SheetMetalProperty::Attachment { relief_width, .. },
        } = kind
        {
            *relief_width = crate::test_support::sheet_metal::reference(30);
        }
    });
    let plate = attached(&fixture);
    let bend = bend_of(&fixture, &plate).expect("bend");
    let node = Node::feature(&fixture.bend.identity, fixture.bend.id(), 0, None).expect("node");
    let operations = Operations::from([(fixture.bend.id(), bend)]);
    let inventory = FeatureInventory {
        features: vec![fixture.bend.clone()],
        properties: fixture.properties.clone(),
        sheet_metal_styles: vec![fixture.style.clone()],
        ..Default::default()
    };
    let losses = super::super::relief_form_losses(
        &inventory,
        Nodes {
            nodes: &[node],
            operations: &operations,
        },
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::InventorLossCode::FeatureSheetMetalReliefWidthAssumed.kind()
    );
}

/// The codes that a bend with an unread line charges for its relief record.
fn unread_line_relief_losses(fixture: &Fixture, controls: bool) -> Vec<String> {
    use super::super::operands::bend_controls;
    let controls = controls.then(|| {
        bend_controls(
            &fixture.bend,
            Some(&fixture.style),
            |reference| fixture.property(reference),
            Fixture::length,
        )
        .expect("controls")
    });
    let operation = Operation::BendWithUnreadLine {
        native: fixture.bend.id(),
        inside_radius: cadmpeg_ir::scalar::NonNegativeLength::new(1.0).expect("radius"),
        plate: None,
        controls,
    };
    let node = Node::feature(&fixture.bend.identity, fixture.bend.id(), 0, None).expect("node");
    let inventory = FeatureInventory {
        features: vec![fixture.bend.clone()],
        properties: fixture.properties.clone(),
        sheet_metal_styles: vec![fixture.style.clone()],
        ..Default::default()
    };
    let operations = Operations::from([(fixture.bend.id(), operation)]);
    let losses = super::super::relief_form_losses(
        &inventory,
        Nodes {
            nodes: &[node],
            operations: &operations,
        },
    );
    losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

#[test]
fn a_bend_with_an_unread_line_charges_the_assumptions_of_its_relief() {
    let mut fixture = Fixture::unattached();
    assert!(unread_line_relief_losses(&fixture, true).is_empty());
    fixture.edit(31, |kind| {
        if let crate::feature::PmDcFeaturePropertyKind::SheetMetal {
            definition: super::super::SheetMetalProperty::Enumeration { value, .. },
        } = kind
        {
            *value = 0;
        }
    });
    fixture.edit(5, |kind| {
        if let crate::feature::PmDcFeaturePropertyKind::SheetMetal {
            definition: super::super::SheetMetalProperty::Attachment { relief_width, .. },
        } = kind
        {
            *relief_width = crate::test_support::sheet_metal::reference(30);
        }
    });
    assert_eq!(
        unread_line_relief_losses(&fixture, true),
        [
            "feature.sheet-metal-relief-style-assumed",
            "feature.sheet-metal-relief-width-assumed"
        ]
    );
    assert!(unread_line_relief_losses(&fixture, false).is_empty());
}

#[test]
fn a_bend_pairs_with_the_one_unattached_plate_that_precedes_it() {
    let fixture = Fixture::unattached();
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
    let id = FeatureId::mint("inventor:design:feature#plate").expect("feature");
    let pair = |features: Vec<PmDcFeature>, precedes: bool| {
        let inventory = FeatureInventory {
            features,
            ..FeatureInventory::default()
        };
        unattached_plate(&fixture.bend, &index, &inventory, |plate| {
            (precedes && plate.id() == fixture.plate.id()).then(|| id.clone())
        })
    };
    let records = || vec![fixture.plate.clone(), fixture.bend.clone()];
    let read = pair(records(), true).expect("pair");
    assert_eq!(read.plate, id);
    assert_eq!(
        read.attachment,
        fixture
            .property(crate::test_support::sheet_metal::reference(5))
            .expect("attachment")
            .id()
    );
    assert_eq!(pair(records(), false), None);
    let second = crate::test_support::sheet_metal::feature(
        101,
        &[1, 2, 3, 4, 5, 0, 0, 6, 7, 0, 0, 0, 0, 0, 0, 13, 14],
    );
    let mut repeated = records();
    repeated.push(second);
    assert_eq!(pair(repeated, true), None);
}
