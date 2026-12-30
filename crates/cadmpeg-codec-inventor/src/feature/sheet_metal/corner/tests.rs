// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::sheet_metal::SheetMetalProperty;
use crate::feature::PmDcFeaturePropertyKind as Kind;
use crate::test_support::sheet_metal::{feature, list, property, reference};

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
    operands
        .selection_sources
        .push(crate::feature::edge_selection::historical::EdgeKey {
            item: 1,
            source: 32,
        });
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

type Projected = (
    Vec<String>,
    usize,
    BTreeMap<cadmpeg_ir::design::ids::FeatureId, cadmpeg_ir::design::options::NativeOptions>,
    Operations,
    Vec<LossNote>,
);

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
        let plate = crate::record_identity::history_feature_id(&plate.identity).expect("plate id");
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
        inside_radius: length.into(),
        relief: BendRelief {
            width: length,
            depth: length,
            minimum_remnant: remnant,
            seam_gap: remnant,
        },
        transition: remnant,
    }))
}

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
fn an_incomplete_archive_stays_native() {
    for edges in [1, 2] {
        for (control, relief, secondary) in ASSUMED_TREATMENTS {
            let (corner, codes) = project_treatment(control, relief, secondary, edges, false);
            assert!(!corner);
            assert!(codes.is_empty(), "{codes:?}");
        }
    }
}

struct Seam {
    form: (i16, u16),
    relief: (i16, u16),
    edges: Vec<u32>,
    slots: Vec<u32>,
    producer: u64,
}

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
                        feature: crate::record_identity::history_feature_id(&producer.identity)
                            .expect("id"),
                        local_id: cadmpeg_core::text::NonBlankString::new(format!(
                            "edge-{selector}"
                        ))
                        .expect("name"),
                    };
                    let key = crate::feature::edge_selection::historical::EdgeKey {
                        item: 7,
                        source: selector,
                    };
                    (("fixture".to_owned(), key), Some(edge))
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
fn native_corner_with_readable_operands_emits_one_loss_note() {
    use crate::feature::edge_selection::EdgeInventory;
    use crate::feature::node::{Node, NodeKind};

    let (source, plate, properties) = fixture();
    let slots = |feature: &PmDcFeature| {
        feature
            .properties
            .references()
            .iter()
            .map(|r| r.index())
            .collect::<Vec<_>>()
    };
    let (_, _, _, operations, mut losses) = project_corners(
        &[300],
        &properties,
        EdgeInventory {
            generated_sources: Some(std::collections::HashMap::default()),
            generated_sources_complete: false,
            ..Default::default()
        },
        Some(2),
    );
    let mut corner_node = Node::feature(
        &feature(300, &slots(&source)).identity,
        feature(300, &slots(&source)).id(),
        0,
        None,
    )
    .expect("node");
    corner_node.kind = NodeKind::Feature("SheetMetalCorner".to_owned());
    let inventory = FeatureInventory {
        features: vec![plate, feature(300, &slots(&source))],
        ..FeatureInventory::default()
    };
    let nodes = [corner_node];
    losses.extend(crate::feature::sheet_metal::native_kind_losses(
        &inventory,
        crate::feature::node::Nodes {
            nodes: &nodes,
            operations: &operations,
        },
    ));
    assert_eq!(losses.len(), 1, "{losses:?}");
}
