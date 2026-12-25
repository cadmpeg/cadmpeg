// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::PmDcFeaturePropertyKind as Kind;
use crate::test_support::sheet_metal::{feature, list, property, reference};
use cadmpeg_test_support::bytes::set_fields;

fn fixture() -> (PmDcFeature, PmDcFeature, Vec<PmDcFeatureProperty>) {
    let mut plate_slots = [0; 17];
    for (slot, value) in [(0, 4), (6, 9), (9, 1), (12, 3), (15, 5)] {
        plate_slots[slot] = value;
    }
    let sheet = |definition| Kind::SheetMetal { definition };
    let refs = |family, values: &[u32]| Kind::References {
        family,
        items: list(values),
    };
    let properties = vec![
        property(
            1,
            &sheet(SheetMetalProperty::Corner {
                control: reference(10),
                gap: reference(20),
                size: reference(21),
                relief_form: reference(12),
                corner_form: reference(13),
                secondary_form: reference(14),
                jacobi_radius: reference(22),
                value: 321,
                option: reference(11),
            }),
        ),
        property(2, &refs(PmDcFeatureReferenceFamily::FeatureDimensions, &[])),
        property(
            3,
            &refs(
                PmDcFeatureReferenceFamily::SheetMetalAttachmentSelections,
                &[6],
            ),
        ),
        property(
            4,
            &Kind::ProfileSelection {
                entity_link: reference(0),
                value: 0,
            },
        ),
        property(5, &refs(PmDcFeatureReferenceFamily::ObjectCollection, &[])),
        property(
            6,
            &sheet(SheetMetalProperty::EdgeSelection {
                edges: reference(7),
            }),
        ),
        property(7, &refs(PmDcFeatureReferenceFamily::EdgeCollection, &[8])),
        property(
            8,
            &Kind::EdgeItem {
                index_references: crate::pmdc::PmDcU32List::new(
                    2,
                    Some(crate::pmdc::PmDcListMetadata::U32([3, 0])),
                    vec![31, 32],
                )
                .expect("synthetic corner operands"),
                index_reference_value: -1,
                value: 0,
            },
        ),
        property(
            10,
            &Kind::Boolean {
                name: String::new(),
                name_value: 0,
                value: false,
            },
        ),
        property(9, &Kind::SurfaceBody { body: reference(0) }),
        property(
            11,
            &Kind::Boolean {
                name: String::new(),
                name_value: 0,
                value: true,
            },
        ),
        property(
            12,
            &sheet(SheetMetalProperty::Enumeration {
                type_value: 501,
                value: 7,
            }),
        ),
        property(
            13,
            &sheet(SheetMetalProperty::Enumeration {
                type_value: 8,
                value: 9,
            }),
        ),
        property(
            14,
            &sheet(SheetMetalProperty::Enumeration {
                type_value: 304,
                value: 11,
            }),
        ),
    ];
    (
        feature(80, &[1, 0, 2, 3, 4, 0, 5]),
        feature(70, &plate_slots),
        properties,
    )
}

fn decode(
    source: &PmDcFeature,
    plate: &PmDcFeature,
    properties: &[PmDcFeatureProperty],
) -> Option<Operands> {
    read(
        source,
        plate,
        |r| {
            properties
                .iter()
                .find(|p| p.identity.record_ordinal + 1 == r.index())
        },
        |r| match r.index() {
            20 => Length::new(2.5),
            21 => Length::new(4.5),
            22 => Length::new(6.5),
            _ => None,
        },
    )
}

#[test]
fn corner_retains_exact_lengths_control_domains_and_selector_order() {
    let (source, plate, properties) = fixture();
    let values = decode(&source, &plate, &properties).expect("synthetic corner operands");
    assert_eq!(values.gap.get(), 2.5);
    assert_eq!(values.size.get(), 4.5);
    assert_eq!(values.jacobi_radius.get(), 6.5);
    assert_eq!(values.relief_form, (501, 7));
    assert_eq!(values.secondary_form, (304, 11));
    assert_eq!(values.corner_form, (8, 9));
    assert!(!values.control);
    assert!(values.option);
    assert_eq!(values.raw_value, 321);
    assert_eq!(values.selection_sources, [31, 32]);
}

#[test]
fn corner_accepts_the_six_slot_form_with_its_shared_result_body() {
    let (_, plate, mut properties) = fixture();
    let source = feature(80, &[1, 9, 2, 3, 4, 0]);
    assert!(decode(&source, &plate, &properties).is_some());
    assert!(result_shared(&source, &plate));
    for body in [0, 4, 5] {
        let source = feature(80, &[1, body, 2, 3, 4, 0]);
        assert!(decode(&source, &plate, &properties).is_none());
        assert!(!result_shared(&source, &plate));
    }
    *properties
        .iter_mut()
        .find(|p| p.identity.record_ordinal == 8)
        .expect("synthetic body property") = property(
        9,
        &Kind::References {
            family: PmDcFeatureReferenceFamily::ObjectCollection,
            items: list(&[]),
        },
    );
    assert!(decode(&source, &plate, &properties).is_none());
}

#[test]
fn corner_requires_the_exact_shared_operands_and_null_slots() {
    let (_, plate, properties) = fixture();
    for (slot, replacement) in [(0, 4), (1, 1), (2, 5), (3, 5), (4, 5), (5, 1), (6, 4)] {
        let mut slots = [1, 0, 2, 3, 4, 0, 5];
        slots[slot] = replacement;
        assert!(decode(&feature(80, &slots), &plate, &properties).is_none());
    }
}

#[test]
fn missing_dimensions_and_ambiguous_edge_selectors_stay_native() {
    let (source, plate, mut properties) = fixture();
    assert!(read(
        &source,
        &plate,
        |r| properties
            .iter()
            .find(|p| p.identity.record_ordinal + 1 == r.index()),
        |_| None
    )
    .is_none());
    properties.retain(|p| p.identity.record_ordinal != 7);
    assert!(decode(&source, &plate, &properties).is_none());
}

#[test]
fn unchanged_corner_requires_complete_names_and_the_exact_control_branch() {
    use crate::feature::edge_selection::{EdgeInventory, SourceNames};
    let (source, plate, properties) = fixture();
    let mut operands = decode(&source, &plate, &properties).expect("corner graph");
    operands.selection_sources.truncate(1);
    operands.corner_form = (8, 3);
    operands.relief_form = (501, 100);
    operands.secondary_form = (501, 303);
    operands.raw_value = 0;
    let mut names = EdgeInventory {
        generated_sources: Some(std::collections::HashMap::default()),
        generated_sources_complete: true,
        ..Default::default()
    };
    assert!(unchanged(&operands, 81, &names));
    names.generated_sources_complete = false;
    assert!(!unchanged(&operands, 81, &names));
    names.generated_sources_complete = true;
    names
        .generated_sources
        .as_mut()
        .expect("source inventory")
        .insert(
            81,
            SourceNames {
                face_revisions: 1,
                edge_revisions: 0,
            },
        );
    assert!(!unchanged(&operands, 81, &names));
    names
        .generated_sources
        .as_mut()
        .expect("source inventory")
        .clear();
    operands.selection_sources.push(32);
    assert!(unchanged(&operands, 81, &names));
    operands.selection_sources.truncate(1);
    operands.corner_form = (8, 5);
    assert!(unchanged(&operands, 81, &names));
    assert!(assumed_treatment(&operands));
    operands.corner_form = (8, 4);
    assert!(!unchanged(&operands, 81, &names));
    operands.corner_form = (8, 3);
    operands.option = false;
    assert!(!unchanged(&operands, 81, &names));
    operands.option = true;
    operands.raw_value = 1;
    assert!(!unchanged(&operands, 81, &names));
}

#[test]
fn unplaced_suppressed_and_flat_pattern_features_cannot_supply_an_unchanged_proof() {
    let (source, ..) = fixture();
    let mut node = Node::feature(&source.identity, source.id(), 0, None).expect("node");
    node.placed = true;
    assert!(active_main(&node));
    node.placed = false;
    assert!(!active_main(&node));
    node.placed = true;
    node.suppressed = Some(true);
    assert!(!active_main(&node));
    node.suppressed = Some(false);
    node.flat_pattern = true;
    assert!(!active_main(&node));
}

#[test]
fn independent_result_collections_retain_operands_but_do_not_supply_the_shared_result_proof() {
    let (source, plate, mut properties) = fixture();
    assert!(result_shared(&source, &plate));
    properties.push(property(
        15,
        &Kind::References {
            family: PmDcFeatureReferenceFamily::ObjectCollection,
            items: list(&[]),
        },
    ));
    let source = feature(80, &[1, 0, 2, 3, 4, 0, 15]);
    assert!(decode(&source, &plate, &properties).is_some());
    assert!(!result_shared(&source, &plate));
}

#[test]
fn an_unchanged_corner_counts_every_generated_or_stored_attachment() {
    use crate::feature::operation::operands::{GeneratedEdge, InputEdge};
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::ids::{HistoricalEdgeId, IdentityKey};
    let native = "inventor:pmdc:feature-property#fixture-10".to_owned();
    let named = |name: &str| GeneratedEdge {
        feature: FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("test", "design", "feature"),
            IdentityKey::try_new("base").expect("key"),
        ),
        local_id: NonBlankString::new(name).expect("name"),
    };
    let generated = |edges| EdgeRead::Generated {
        edges,
        native: native.clone(),
    };
    let stored = |selector: u32| InputEdge {
        id: HistoricalEdgeId::mint(format!("inventor:input-edge#fixture-{selector}"))
            .expect("edge"),
        selector,
        sample: crate::test_support::records::sample(),
    };
    let historical = |edges| EdgeRead::Historical {
        edges,
        native: native.clone(),
    };
    assert_eq!(attachment_count(&generated(vec![named("a")])), Some(1));
    assert_eq!(
        attachment_count(&generated(vec![named("a"), named("b")])),
        Some(2)
    );
    assert_eq!(attachment_count(&historical(vec![stored(61)])), Some(1));
    assert_eq!(
        attachment_count(&historical(vec![stored(61), stored(62)])),
        Some(2)
    );
    assert_eq!(attachment_count(&EdgeRead::Native(native.clone())), None);
}

/// The feature ids, the added count, the options, the operations, and the
/// losses of a corner projection.
type Projected = (
    Vec<String>,
    usize,
    BTreeMap<cadmpeg_ir::design::ids::FeatureId, cadmpeg_ir::design::options::NativeOptions>,
    Operations,
    Vec<LossNote>,
);

/// Project corners at `records`. Each corner has its own flange over one plate
/// and bend. With `bend_edges`, the plate and bend are active neutral history
/// and the bend attaches that many edges.
fn project_corners(
    records: &[u32],
    properties: &[PmDcFeatureProperty],
    edge_inputs: crate::feature::edge_selection::EdgeInventory,
    bend_edges: Option<usize>,
) -> Projected {
    use super::projection::tests::{flange_of, label};
    use crate::design::ParameterValue;
    use crate::feature::{node::Node, PLATE_CLASS_ID};

    let (corner, plate, _) = fixture();
    let slots = |source: &PmDcFeature| {
        let references = source.properties.references();
        references.iter().map(|r| r.index()).collect::<Vec<_>>()
    };
    let corners: Vec<_> = records
        .iter()
        .map(|record| feature(*record, &slots(&corner)))
        .collect();
    let mut features = vec![feature(100, &slots(&plate)), feature(200, &[])];
    features.extend(corners.iter().cloned());
    let mut labels = vec![
        label(501, 100, PLATE_CLASS_ID, &[]),
        label(502, 200, super::super::BEND_CLASS, &[]),
    ];
    let mut flanges = Vec::new();
    for &record in records {
        let flange = record + 100;
        labels.push(label(
            record + 300,
            flange,
            PLATE_CLASS_ID,
            &[51, 101, 201, record + 1],
        ));
        labels.push(label(record + 400, record, super::super::CORNER_CLASS, &[]));
        flanges.push(flange_of(flange, [100, 200, record]));
    }
    let parameters = [20, 21, 22].map(|index| {
        crate::feature::fillet::tests::parameter(
            index - 1,
            ParameterValue::Length(Length::new(2.5).expect("length")),
        )
    });
    let index = ProjectionIndex {
        sketches: [(("fixture", 50), None)].into_iter().collect(),
        properties: properties
            .iter()
            .map(|property| {
                (
                    ("fixture", property.identity.record_ordinal),
                    Some(property),
                )
            })
            .collect(),
        parameters: parameters
            .iter()
            .map(|(raw, _)| (("fixture", raw.identity.record_ordinal), Some(raw)))
            .collect(),
        parameter_values: parameters
            .iter()
            .map(|(_, value)| (value.native_ref.as_str(), value.value().expect("value")))
            .collect(),
        ..ProjectionIndex::default()
    };
    let inventory = FeatureInventory {
        features,
        labels,
        sheet_metal_flanges: flanges,
        edge_inputs,
        ..FeatureInventory::default()
    };
    let item = |source: &PmDcFeature, ordinal, neutral| {
        let mut node = Node::feature(&source.identity, source.id(), 0, None).expect("node");
        node.ordinal = ordinal;
        node.placed = true;
        HistoryItem {
            record: source.identity.record_ordinal,
            node,
            label: None,
            result: None,
            neutral,
        }
    };
    let mut items: Vec<_> = corners.iter().map(|c| item(c, 3, false)).collect();
    let mut losses = Vec::new();
    let mut operations = Operations::new();
    if let Some(edges) = bend_edges {
        let (plate, bend) = (&inventory.features[0], &inventory.features[1]);
        items.push(item(plate, 1, true));
        items.push(item(bend, 2, true));
        let plate = crate::feature::history_feature_id(&plate.identity).expect("plate id");
        operations.insert(bend.id(), attached_bend(plate, edges));
    }
    let mut options = BTreeMap::new();
    let added = project(
        &mut items,
        &mut operations,
        &index,
        &inventory,
        &mut losses,
        &mut options,
    )
    .expect("projection");
    let ids = items[..records.len()]
        .iter()
        .map(|item| item.node.id.as_str().to_owned())
        .collect();
    (ids, added, options, operations, losses)
}

/// A paired bend that attaches `edges` generated edges.
fn attached_bend(plate: cadmpeg_ir::design::ids::FeatureId, edges: usize) -> Operation {
    use crate::feature::operation::operands::{Bend, BendRelief, GeneratedEdge};
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};

    let length = PositiveLength::new(1.0).expect("length");
    let remnant = NonNegativeLength::new(1.0).expect("length");
    let edges = (0..edges)
        .map(|edge| GeneratedEdge {
            feature: plate.clone(),
            local_id: NonBlankString::new(format!("edge-{edge}")).expect("name"),
        })
        .collect();
    Operation::Bend(Box::new(Bend {
        plate,
        attachment: EdgeRead::Generated {
            edges,
            native: "synthetic".into(),
        },
        inside_radius: length,
        relief: BendRelief {
            width: length,
            depth: length,
            minimum_remnant: remnant,
            seam_gap: remnant,
        },
        transition: remnant,
    }))
}

/// The feature ids of native corners at `records`, and what their projection
/// adds and charges.
fn project_native(records: &[u32]) -> (Vec<String>, usize, Operations, Vec<LossNote>) {
    let (ids, added, options, operations, losses) = project_corners(
        records,
        &fixture().2,
        crate::feature::edge_selection::EdgeInventory::default(),
        None,
    );
    assert_eq!(options.len(), records.len());
    for facts in options.values() {
        assert!(facts.contains_key(&cadmpeg_ir::codec_name!("inventor:corner_owning_flange")));
        assert!(facts.contains_key(&cadmpeg_ir::codec_name!("inventor:corner_gap_mm")));
        let encoded = cadmpeg_core::serde_erase::json::to_value(facts).expect("options");
        assert_eq!(encoded["inventor:corner_gap_mm"]["value"]["value"], "2.5");
        assert_eq!(
            encoded["inventor:corner_relief_form"]["value"]["value"],
            "501:7"
        );
        assert!(facts.contains_key(&cadmpeg_ir::codec_name!("inventor:corner_bend")));
    }
    (ids, added, operations, losses)
}

/// Whether a corner of one or two attachment edges projects as unchanged, and
/// the local codes of its losses.
fn project_treatment(
    control: bool,
    relief: (i16, u16),
    secondary: (i16, u16),
    edges: usize,
    complete: bool,
) -> (bool, Vec<String>) {
    use crate::feature::edge_selection::EdgeInventory;

    let (source, plate, mut properties) = fixture();
    let mut replace = |ordinal: u32, kind: Kind| {
        *properties
            .iter_mut()
            .find(|p| p.identity.record_ordinal == ordinal)
            .expect("synthetic property") = property(ordinal + 1, &kind);
    };
    let form = |(type_value, value)| Kind::SheetMetal {
        definition: SheetMetalProperty::Enumeration { type_value, value },
    };
    replace(
        0,
        Kind::SheetMetal {
            definition: SheetMetalProperty::Corner {
                control: reference(10),
                gap: reference(20),
                size: reference(21),
                relief_form: reference(12),
                corner_form: reference(13),
                secondary_form: reference(14),
                jacobi_radius: reference(22),
                value: 0,
                option: reference(11),
            },
        },
    );
    replace(
        7,
        Kind::EdgeItem {
            index_references: crate::pmdc::PmDcU32List::new(
                2,
                Some(crate::pmdc::PmDcListMetadata::U32([3, 0])),
                [31, 32][..edges].to_vec(),
            )
            .expect("synthetic corner operands"),
            index_reference_value: -1,
            value: 0,
        },
    );
    replace(
        9,
        Kind::Boolean {
            name: String::new(),
            name_value: 0,
            value: control,
        },
    );
    replace(11, form(relief));
    replace(12, form((8, 3)));
    replace(13, form(secondary));
    let values = decode(&source, &plate, &properties).expect("corner graph");
    assert_eq!(values.selection_sources.len(), edges);
    let inventory = EdgeInventory {
        generated_sources: Some(std::collections::HashMap::default()),
        generated_sources_complete: complete,
        ..Default::default()
    };
    let (_, added, _, operations, losses) =
        project_corners(&[300], &properties, inventory, Some(edges));
    let corner = operations
        .values()
        .any(|operation| matches!(operation, Operation::Corner { .. }));
    assert_eq!(added, usize::from(corner));
    let codes = losses
        .iter()
        .map(|loss| loss.code.local_code().to_string())
        .collect();
    (corner, codes)
}

/// Control, relief form, and secondary form.
type Treatment = (bool, (i16, u16), (i16, u16));

const ASSUMED_TREATMENTS: [Treatment; 3] = [
    (true, (501, 7), (501, 301)),
    (false, (501, 102), (501, 303)),
    (true, (501, 7), (501, 303)),
];

#[test]
fn an_assumed_treatment_is_unchanged_and_charged_for_one_and_several_edges() {
    for (control, relief, secondary) in ASSUMED_TREATMENTS {
        let (corner, codes) = project_treatment(control, relief, secondary, 1, true);
        assert!(corner);
        assert_eq!(codes, ["feature.corner-treatment-assumed"]);
        let (corner, codes) = project_treatment(control, relief, secondary, 2, true);
        assert!(corner);
        assert_eq!(
            codes,
            [
                "feature.corner-treatment-assumed",
                "feature.corner-unchanged-edges-assumed"
            ]
        );
    }
    let (corner, codes) = project_treatment(false, (501, 100), (501, 303), 1, true);
    assert!(corner);
    assert!(codes.is_empty());
}

#[test]
fn an_unlisted_treatment_is_unchanged_and_charged() {
    let (corner, codes) = project_treatment(false, (501, 7), (501, 303), 1, true);
    assert!(corner);
    assert_eq!(codes, ["feature.corner-treatment-assumed"]);
}

#[test]
fn an_incomplete_archive_stays_native() {
    for edges in [1, 2] {
        for (control, relief, secondary) in ASSUMED_TREATMENTS {
            let (corner, codes) = project_treatment(control, relief, secondary, edges, false);
            assert!(!corner);
            assert_eq!(codes, ["feature.design-operation-native"]);
        }
    }
}

/// The read controls of a corner that stays native have no statement, so the
/// projection reports them.
#[test]
fn a_native_corner_reports_its_read_controls() {
    let (ids, added, operations, losses) = project_native(&[300]);
    assert_eq!(added, 0);
    assert!(operations.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.design-operation-native"
    );
    assert!(losses[0].message.contains(&ids[0]));
}

#[test]
fn native_corners_report_in_record_order() {
    let records: Vec<_> = (300..308).collect();
    let (ids, _, _, losses) = project_native(&records);
    let expected: Vec<_> = ids
        .iter()
        .map(|id| format!("Feature {id} has unstated native operation parameters."))
        .collect();
    let reported: Vec<_> = losses.into_iter().map(|loss| loss.message).collect();
    assert_eq!(reported, expected);
}

#[test]
fn seam_has_the_sheet_metal_operation_family() {
    assert_eq!(
        Operation::CornerSeam {
            edges: crate::feature::operation::operands::EdgeRead::Native("synthetic".into()),
            seam: None
        }
        .family(),
        Some(cadmpeg_ir::design::feature::OperationFamily::SheetMetal)
    );
}

#[test]
fn seam_controls_use_the_separate_feature_slots() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::NativeOption;
    let (_, _, properties) = fixture();
    let mut slots = [0; 20];
    set_fields(&mut slots, "0d 0a @13 0c");
    let source = feature(80, &slots);
    let operation = Operation::CornerSeam {
        edges: EdgeRead::Native("synthetic".into()),
        seam: None,
    };
    let controls = crate::feature::source_options::controls(&operation, &source, |ordinal| {
        properties
            .iter()
            .find(|property| property.identity.record_ordinal == ordinal)
    });
    assert!(matches!(
        controls.get(&cadmpeg_ir::codec_name!("inventor:seam_option")),
        Some(NativeOption::Integer(Dimension::Literal(9)))
    ));
    assert!(matches!(
        controls.get(&cadmpeg_ir::codec_name!("inventor:relief_shape")),
        Some(NativeOption::Integer(Dimension::Literal(7)))
    ));
    assert!(matches!(
        controls.get(&cadmpeg_ir::codec_name!("inventor:overlap_side")),
        Some(NativeOption::Bool(Dimension::Literal(false)))
    ));
}

#[test]
fn a_corner_between_flanges_with_generated_faces_is_not_unchanged() {
    use crate::feature::edge_selection::{EdgeInventory, SourceNames};
    let (source, plate, properties) = fixture();
    let mut values = decode(&source, &plate, &properties).expect("operands");
    values.corner_form = (8, 3);
    values.control = true;
    values.relief_form = (501, 103);
    values.secondary_form = (501, 303);
    values.raw_value = 0;
    let inventory = EdgeInventory {
        generated_sources_complete: true,
        generated_sources: Some(
            [(
                81,
                SourceNames {
                    face_revisions: 2,
                    edge_revisions: 0,
                },
            )]
            .into_iter()
            .collect(),
        ),
        ..Default::default()
    };
    assert!(!unchanged(&values, 81, &inventory));
}

#[test]
fn an_unchanged_corner_with_several_edges_charges_the_assumption() {
    let (source, plate, properties) = fixture();
    let mut values = decode(&source, &plate, &properties).expect("operands");
    let node = Node::feature(&source.identity, source.id(), 0, None).expect("node");
    assert_eq!(values.selection_sources, [31, 32]);
    let loss = unchanged_edges_loss(&values, &node).expect("assumption");
    assert_eq!(
        loss.code.local_code(),
        "feature.corner-unchanged-edges-assumed"
    );
    assert!(loss.message.contains("2 attachment edges"));
    assert!(loss.message.contains("leaves the body unchanged"));
    values.selection_sources.truncate(1);
    assert!(unchanged_edges_loss(&values, &node).is_none());
}

#[test]
fn a_corner_cannot_use_another_plates_attachment_collection() {
    let (source, mut plate, properties) = fixture();
    let mut slots: Vec<_> = plate
        .properties
        .references()
        .iter()
        .map(|r| r.index())
        .collect();
    slots[12] = 5;
    plate = feature(70, &slots);
    assert!(decode(&source, &plate, &properties).is_none());
}

/// The inputs of a separate Corner Seam that vary between the tests.
struct Seam {
    form: (i16, u16),
    relief: (i16, u16),
    edges: Vec<u32>,
    slots: Vec<u32>,
    producer: u64,
}

/// A seam of two edges of a preceding feature with a gap of 2.5 mm and a
/// relief size of 4.5 mm.
fn seam(form: (i16, u16), relief: (i16, u16)) -> Seam {
    let mut slots = vec![0; 20];
    for (slot, value) in [(0, 15), (3, 20), (5, 7), (12, 21), (13, 16)] {
        slots[slot] = value;
    }
    Seam {
        form,
        relief,
        edges: vec![31, 32],
        slots,
        producer: 1,
    }
}

impl Seam {
    /// The seam reading of the projection, and its losses.
    fn project(self) -> (Option<SeamRead>, Vec<LossNote>) {
        use crate::design::ParameterValue;
        use crate::feature::node::NodeKind;
        use crate::feature::operation::operands::GeneratedEdge;

        let (_, _, mut properties) = fixture();
        let item = properties
            .iter_mut()
            .find(|property| property.identity.record_ordinal == 7)
            .expect("synthetic edge item");
        *item = property(
            8,
            &Kind::EdgeItem {
                index_references: crate::pmdc::PmDcU32List::new(
                    2,
                    Some(crate::pmdc::PmDcListMetadata::U32([3, 0])),
                    self.edges.clone(),
                )
                .expect("synthetic seam operands"),
                index_reference_value: -1,
                value: 0,
            },
        );
        for (number, (type_value, value)) in [(15, self.form), (16, self.relief)] {
            properties.push(property(
                number,
                &Kind::SheetMetal {
                    definition: SheetMetalProperty::Enumeration { type_value, value },
                },
            ));
        }
        let source = feature(80, &self.slots);
        let producer = feature(60, &[]);
        let parameters = [(20, 2.5), (21, 4.5), (22, 0.0)].map(|(index, value)| {
            crate::feature::fillet::tests::parameter(
                index - 1,
                ParameterValue::Length(Length::new(value).expect("length")),
            )
        });
        let index = ProjectionIndex {
            properties: properties
                .iter()
                .map(|property| {
                    (
                        ("fixture", property.identity.record_ordinal),
                        Some(property),
                    )
                })
                .collect(),
            parameters: parameters
                .iter()
                .map(|(raw, _)| (("fixture", raw.identity.record_ordinal), Some(raw)))
                .collect(),
            parameter_values: parameters
                .iter()
                .map(|(_, value)| (value.native_ref.as_str(), value.value().expect("value")))
                .collect(),
            edge_names: [31, 32, 33]
                .map(|selector: u32| {
                    let edge = GeneratedEdge {
                        feature: crate::feature::history_feature_id(&producer.identity)
                            .expect("id"),
                        local_id: cadmpeg_core::text::NonBlankString::new(format!(
                            "edge-{selector}"
                        ))
                        .expect("name"),
                    };
                    (("fixture".to_owned(), selector), Some(edge))
                })
                .into_iter()
                .collect(),
            ..ProjectionIndex::default()
        };
        let item = |source: &PmDcFeature, ordinal, neutral| {
            let mut node = Node::feature(&source.identity, source.id(), 0, None).expect("node");
            node.kind = NodeKind::Feature("SheetMetalCornerSeam".to_owned());
            node.ordinal = ordinal;
            HistoryItem {
                record: source.identity.record_ordinal,
                node,
                label: None,
                result: None,
                neutral,
            }
        };
        let mut items = vec![
            item(&producer, self.producer, true),
            item(&source, 2, false),
        ];
        let inventory = FeatureInventory {
            features: vec![source.clone()],
            ..FeatureInventory::default()
        };
        let mut operations = Operations::new();
        let mut losses = Vec::new();
        project(
            &mut items,
            &mut operations,
            &index,
            &inventory,
            &mut losses,
            &mut BTreeMap::new(),
        )
        .expect("projection");
        let Some(Operation::CornerSeam { seam, .. }) = operations.remove(&source.id()) else {
            panic!("corner seam")
        };
        (seam.map(|seam| *seam), losses)
    }
}

fn codes(losses: &[LossNote]) -> Vec<String> {
    losses
        .iter()
        .map(|loss| loss.code.local_code().to_string())
        .collect()
}

fn seam_gap() -> Option<Dimension<NonNegativeLength>> {
    NonNegativeLength::new(2.5).map(Dimension::Literal)
}

fn relief_size() -> Option<Dimension<PositiveLength>> {
    PositiveLength::new(4.5).map(Dimension::Literal)
}

#[test]
fn a_seam_of_two_edges_reads_its_form_and_gap() {
    for (value, form, charged) in [
        (0, CornerSeamForm::Butt { gap: seam_gap() }, true),
        (3, CornerSeamForm::Butt { gap: seam_gap() }, false),
        (
            6,
            CornerSeamForm::Overlap {
                gap: seam_gap(),
                over: None,
            },
            true,
        ),
    ] {
        let overlap = matches!(form, CornerSeamForm::Overlap { .. });
        let (read, losses) = seam((8, value), (304, 101)).project();
        assert_eq!(read.expect("typed seam").form, form);
        let mut expected = Vec::new();
        if charged {
            expected.push("feature.corner-seam-gap-measure-assumed");
        }
        expected.extend([
            "feature.corner-seam-pairing-assumed",
            "feature.corner-seam-controls-assumed",
        ]);
        assert_eq!(codes(&losses), expected);
        let controls = &losses.last().expect("controls loss").message;
        assert_eq!(controls.contains("the overlapping wall"), overlap);
    }
}

#[test]
fn a_seam_reads_each_relief_shape_that_the_design_states() {
    for type_value in [304, 501] {
        for (value, relief) in [
            (
                100,
                CornerRelief::Round {
                    diameter: relief_size(),
                },
            ),
            (
                101,
                CornerRelief::Square {
                    width: relief_size(),
                },
            ),
            (102, CornerRelief::Tear),
            (103, CornerRelief::TrimToBend),
        ] {
            let (read, losses) = seam((8, 3), (type_value, value)).project();
            assert_eq!(read.expect("typed seam").relief, Some(relief));
            assert!(!losses
                .iter()
                .any(|loss| loss.message.contains("relief shape")));
        }
    }
}

#[test]
fn a_seam_names_a_relief_shape_that_the_design_cannot_state() {
    let (read, losses) = seam((8, 3), (304, 4)).project();
    assert_eq!(read.expect("typed seam").relief, None);
    let controls = losses.last().expect("controls loss");
    assert_eq!(
        controls.code.local_code(),
        "feature.corner-seam-controls-assumed"
    );
    assert!(controls.message.contains("the relief shape 304:4"));
}

#[test]
fn a_seam_with_a_missing_extra_or_contradicting_operand_stays_native() {
    let base = || seam((8, 3), (304, 100));
    let slot = |slot: usize, value| {
        let mut seam = base();
        seam.slots[slot] = value;
        seam
    };
    let edges = |edges: &[u32]| Seam {
        edges: edges.to_vec(),
        ..base()
    };
    let mut long = base();
    long.slots.push(0);
    let mut short = base();
    short.slots.pop();
    for (seam, reason) in [
        (long, "property count is not 20"),
        (short, "property count is not 20"),
        (slot(3, 0), "gap is not a stored"),
        (slot(12, 0), "relief size is not a stored"),
        (slot(12, 22), "relief size is not a stored"),
        (slot(13, 0), "relief shape is not a relief enumeration"),
        (slot(5, 0), "edges are unresolved"),
        (seam((8, 9), (304, 100)), "seam enumeration has no"),
        (seam((8, 3), (9, 100)), "relief shape is not a relief"),
        (edges(&[31]), "exactly two edges"),
        (edges(&[31, 32, 33]), "exactly two edges"),
        (edges(&[31, 31]), "edges are unresolved"),
        (edges(&[31, 40]), "edges are unresolved"),
        (
            Seam {
                producer: 2,
                ..base()
            },
            "not from a preceding feature",
        ),
    ] {
        let (read, losses) = seam.project();
        assert_eq!(read, None, "{reason}");
        assert_eq!(
            codes(&losses),
            [
                "feature.corner-seam-native",
                "feature.corner-seam-controls-assumed"
            ],
            "{reason}"
        );
        assert!(losses[0].message.contains(reason), "{}", losses[0].message);
    }
}

#[test]
fn a_native_face_edge_seam_does_not_charge_the_gap_reading() {
    let mut native = seam((8, 0), (304, 100));
    native.edges.truncate(1);
    let (read, losses) = native.project();
    assert_eq!(read, None);
    assert_eq!(
        codes(&losses),
        [
            "feature.corner-seam-native",
            "feature.corner-seam-controls-assumed"
        ]
    );
}
