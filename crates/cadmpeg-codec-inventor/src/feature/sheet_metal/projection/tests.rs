// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::maps::ProfileRead;
use crate::feature::node::Nodes;
use crate::feature::operation::operands::{GeneratedEdge, InputEdge};
use crate::feature::result::FeatureResult;
use crate::feature::tests::straight_edge;
use crate::test_support::sheet_metal::Fixture;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_test_support::bytes::push_fields;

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
        cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
        cadmpeg_ir::scalar::UnitVector3::X_AXIS,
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

fn plate_notes(
    refusals: &Refusals,
    nodes: &[Node],
    operations: &Operations,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    losses(refusals, Nodes { nodes, operations })
}

fn nodes(items: &[HistoryItem<'_>]) -> Vec<Node> {
    items.iter().map(|item| item.node.clone()).collect()
}

pub(in crate::feature::sheet_metal) fn label(
    ordinal: u32,
    owner: u32,
    class: crate::label::ClassId,
    participants: &[u32],
) -> PmDcFeatureLabel {
    use crate::label::{PmDcFeatureLabelPayload, PmDcLinkedHeader};
    use crate::record_identity::{Located, RecordTypeId};
    use crate::test_support::sheet_metal::{list, reference};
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

pub(in crate::feature::sheet_metal) fn flange_of(ordinal: u32, children: [u32; 3]) -> Flange {
    use crate::{
        record_identity::{Located, RecordTypeId},
        test_support::test_fixtures::{content_at, parse},
    };
    let [plate, bend, corner] = children.map(|record| record + 1);
    let mut bytes = content_at(ordinal + 1, 29, &[]);
    push_fields(&mut bytes, "i32:-1 u16:2 u16:0x3000");
    for value in [3_u32, 1, 0, plate, bend, corner, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    Located::new(
        parse(&bytes, |_, view| super::super::flange::parse(view, 29)).expect("flange"),
        RecordTypeId::from_bytes(super::super::flange::TYPE),
        IdentityKey::try_new("fixture").expect("token"),
        ordinal,
    )
}

#[test]
fn plate_and_bend_projection_is_all_or_nothing_in_history_order() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    let fixture = Fixture::new();
    let plate = attached(&fixture);
    let mut bend = plate.clone();
    bend.node.id =
        crate::record_identity::history_feature_id(&fixture.bend.identity).expect("bend");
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
            &records_by_id(&inventory.features),
        )
        .expect("native");
        let mut refusals = Refusals::default();
        assert_eq!(
            reject_incomplete_pairs(&ctx, &mut items, &mut operations, &inventory, &mut refusals)
                .expect("pair"),
            1
        );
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

/// The selector that `selecting_fixture` lists in its edge item.
const SELECTED: EdgeKey = EdgeKey {
    item: 52,
    source: 61,
};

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
    let key = ("fixture".to_owned(), SELECTED);
    let other = (
        "fixture".to_owned(),
        EdgeKey {
            item: 99,
            ..SELECTED
        },
    );
    inventory
        .edge_inputs
        .historical_generators
        .insert(key.clone(), vec![5]);
    inventory
        .edge_inputs
        .historical
        .insert(other, straight_edge(2.0));
    assert_eq!(
        refusal(attachment(&fixture.plate, &index, &inventory)),
        Err(PlateRefusal::EdgeName)
    );
    inventory
        .edge_inputs
        .historical
        .insert(key.clone(), straight_edge(2.0));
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
            selector: SELECTED,
            sample: straight_edge(2.0).geometry,
        }]
    );
    assert_eq!(native, "inventor:pmdc:feature-property#fixture-10");
    let mut index = index;
    index
        .edge_names
        .insert(("fixture".to_owned(), SELECTED), Some(named_edge()));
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
                selector: SELECTED,
                sample: crate::test_support::records::sample(),
            }],
            native: "inventor:pmdc:feature-property#fixture-10".to_owned(),
        };
    }
    let mut producer = plate.clone();
    producer.node.id =
        crate::record_identity::history_feature_id(&generator.identity).expect("producer");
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
        ("fixture".to_owned(), SELECTED),
        vec![generator.header.source_index],
    );
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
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
    inventory
        .edge_inputs
        .historical_generators
        .insert(("fixture".to_owned(), SELECTED), vec![u32::MAX]);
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
                selector: SELECTED,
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
        ("fixture".to_owned(), SELECTED),
        vec![pattern.header.source_index],
    );
    let producers = |inventory: &FeatureInventory| {
        historical_producers(
            &node(&plate),
            inventory,
            &records_by_id(&inventory.features),
            &crate::record_identity::record_index(&inventory.properties),
            &generator_index(inventory),
        )
        .expect("producers")
    };
    assert_eq!(
        producers(&inventory),
        Some(vec![crate::record_identity::history_feature_id(
            &pattern.identity
        )
        .expect("id")])
    );
    inventory.edge_inputs.historical_generators.insert(
        ("fixture".to_owned(), SELECTED),
        vec![feature.header.source_index],
    );
    inventory.pattern_features = vec![pattern_record(91, Some(feature.header.source_index))];
    assert_eq!(producers(&inventory), None);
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
fn a_plate_on_an_unjoined_selector_refuses_the_edge_of_another_item_with_its_source_index() {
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
    let plate_on = |joined: EdgeKey| {
        let mut inventory = FeatureInventory::default();
        let mut other = native_attachment_selector(SELECTED.source, 0x8000_000a);
        other.item = crate::pmdc::PmDcReference::from_packed(0x8000_0063);
        inventory.edge_inputs.selectors = vec![
            other,
            native_attachment_selector(SELECTED.source, 0x8000_000a),
        ];
        inventory
            .edge_inputs
            .geometry
            .insert(("fixture".to_owned(), joined), straight_edge(2.0).geometry);
        refusal(attachment(&fixture.plate, &index, &inventory))
    };
    assert!(plate_on(SELECTED).is_ok());
    let refused = plate_on(EdgeKey {
        item: 98,
        ..SELECTED
    })
    .expect_err("the selected item has no edge");
    assert_eq!(refused, PlateRefusal::EdgeName);
    let plate = TestFeature {
        operation: None,
        ..attached(&fixture)
    };
    let mut refusals = Refusals::default();
    refusals.insert(fixture.plate.id(), refused);
    let mut node = plate.node;
    node.kind = crate::feature::node::NodeKind::Feature("SheetMetalPlate".to_owned());
    let notes = plate_notes(&refusals, &[node], &Operations::default());
    let [note] = notes.as_slice() else {
        panic!("one loss for the refused plate: {notes:?}");
    };
    assert_eq!(
        note.code,
        crate::loss::InventorLossCode::FeatureSheetMetalPlateRefused.kind()
    );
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
        inventory.edge_inputs.geometry.insert(
            ("fixture".to_owned(), EdgeKey { source, ..SELECTED }),
            straight_edge(2.0).geometry,
        );
    }
    let EdgeRead::Historical { edges, .. } =
        refusal(attachment(&fixture.plate, &index, &inventory)).expect("native picks")
    else {
        panic!("witnessed picks");
    };
    assert_eq!(
        edges
            .iter()
            .map(|edge| edge.selector.source)
            .collect::<Vec<_>>(),
        [62, 61]
    );
    assert!(edges
        .iter()
        .all(|edge| edge.sample == straight_edge(2.0).geometry));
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
            definition:
                super::super::SheetMetalProperty::Attachment(super::super::Attachment {
                    relief_width,
                    ..
                }),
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
fn attachment_geometry_requires_stored_geometry_for_generated_edges() {
    let attachment = EdgeRead::Generated {
        edges: Vec::new(),
        native: "native".into(),
    };
    let inputs = [SELECTED];
    let inventory = FeatureInventory::default();
    assert!(!attachment_geometry(
        &attachment,
        "fixture",
        &inputs,
        &inventory
    ));
}
