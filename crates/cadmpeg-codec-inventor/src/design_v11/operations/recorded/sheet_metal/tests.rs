// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{NativeOwner, Picks};
use cadmpeg_ir::ids::HistoricalEdgeId;
use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::UnitVector3;

use crate::feature::edge_selection::geometry::EdgeGeometry;
use crate::feature::maps::RegionRead;
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::operands::{Bend, BendRelief, EdgeRead, GeneratedEdge, InputEdge};
use crate::feature::operation::Operations;

const ATTACHMENT: &str = "inventor:edges#attachment";

fn feature_id(key: &str) -> FeatureId {
    FeatureId::mint(format!("inventor:design:feature#{key}")).expect("feature identity")
}

fn positive(value: f64) -> PositiveLength {
    PositiveLength::new(value).expect("positive length")
}

fn nonnegative(value: f64) -> NonNegativeLength {
    NonNegativeLength::new(value).expect("nonnegative length")
}

fn node(key: &str) -> Node {
    Node {
        id: feature_id(key),
        record: format!("inventor:pmdc:feature#{key}"),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: NodeKind::Feature("sheet_metal".to_owned()),
    }
}

fn history(items: Vec<(&str, Operation)>) -> (Vec<Node>, Operations) {
    let mut nodes = Vec::new();
    let mut operations = Operations::new();
    for (key, operation) in items {
        let node = node(key);
        operations.insert(node.record.clone(), operation);
        nodes.push(node);
    }
    (nodes, operations)
}

fn point(values: [f64; 3]) -> cadmpeg_ir::units::FinitePoint3 {
    cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
        values[0], values[1], values[2],
    ))
    .expect("point")
}

fn input_edge(name: &str, selector: u32) -> InputEdge {
    InputEdge {
        id: HistoricalEdgeId::mint(format!("inventor:input-edge#{name}")).expect("edge identity"),
        selector,
        sample: EdgeGeometry {
            start: point([0.0, 0.0, 0.0]),
            end: point([2.0, 0.0, 0.0]),
            interior: point([1.0, 0.0, 0.0]),
            tangent: UnitVector3::X_AXIS,
        },
    }
}

fn historical() -> EdgeRead {
    EdgeRead::Historical {
        edges: vec![input_edge("second", 2), input_edge("first", 1)],
        native: ATTACHMENT.to_owned(),
    }
}

fn plate_profile() -> (ProfileRead, SketchId) {
    let sketch = SketchId::mint("inventor:design:sketch#plate").expect("sketch identity");
    let circle = SketchEntityId::mint("inventor:design:entity#circle").expect("circle identity");
    (
        ProfileRead::Regions {
            sketch: sketch.clone(),
            regions: vec![RegionRead::Loops {
                outer: vec![circle],
                holes: Vec::new(),
            }],
        },
        sketch,
    )
}

fn plate(attachment: EdgeRead, side: PlateSide) -> Operation {
    Operation::AttachedPlate {
        profile: plate_profile().0,
        thickness: positive(2.0),
        side,
        attachment,
    }
}

fn bend(plate_key: &str, attachment: EdgeRead) -> Operation {
    Operation::Bend(Box::new(Bend {
        plate: feature_id(plate_key),
        attachment,
        inside_radius: positive(1.0),
        relief: BendRelief {
            width: positive(2.0),
            depth: positive(3.0),
            minimum_remnant: nonnegative(4.0),
            seam_gap: nonnegative(0.5),
        },
        transition: nonnegative(6.0),
    }))
}

#[test]
fn attached_plate_requires_a_separate_plate_contract() {
    let generated = EdgeRead::Generated {
        edges: vec![
            GeneratedEdge {
                feature: feature_id("base"),
                local_id: NonBlankString::new("edge-2".to_owned()).expect("name"),
            },
            GeneratedEdge {
                feature: feature_id("other"),
                local_id: NonBlankString::new("edge-1".to_owned()).expect("name"),
            },
        ],
        native: ATTACHMENT.to_owned(),
    };
    for attachment in [historical(), generated] {
        for side in [PlateSide::Forward, PlateSide::Reverse] {
            let operation = Operation::AttachedPlate {
                profile: ProfileRead::Native("inventor:profile#plate".to_owned()),
                thickness: positive(2.0),
                side,
                attachment: attachment.clone(),
            };
            assert!(kind(&operation, SketchData::default(), Nodes::EMPTY).is_err());
        }
    }
}

#[test]
fn an_attached_plate_with_a_native_attachment_stays_a_wall() {
    let operation = plate(EdgeRead::Native(ATTACHMENT.to_owned()), PlateSide::Forward);
    assert!(matches!(
        kind(&operation, SketchData::default(), Nodes::EMPTY),
        Ok(sheet::SheetMetalKind::Wall { .. })
    ));
}

#[test]
fn attached_bend_requires_plate_relief_and_transition_operands() {
    let operation = bend("plate", EdgeRead::Native(ATTACHMENT.to_owned()));
    assert!(kind(&operation, SketchData::default(), Nodes::EMPTY).is_err());
}

#[test]
fn unchanged_corner_requires_a_geometry_preserving_contract() {
    let operation = Operation::Corner {
        bend: feature_id("bend"),
    };
    assert!(kind(&operation, SketchData::default(), Nodes::EMPTY).is_err());
}

#[test]
fn attached_history_preserves_order_states_and_distinct_lengths() {
    let plate_operation = plate(historical(), PlateSide::Reverse);
    let bend_operation = bend("plate", historical());
    let corner = Operation::Corner {
        bend: feature_id("bend"),
    };
    let (nodes, operations) = history(vec![
        ("plate", plate_operation.clone()),
        ("bend", bend_operation.clone()),
        ("corner", corner.clone()),
    ]);
    let nodes = Nodes {
        nodes: &nodes,
        operations: &operations,
    };
    let sheet::SheetMetalKind::AttachedPlate {
        side, attachment, ..
    } = kind(&plate_operation, SketchData::default(), nodes).expect("attached plate")
    else {
        panic!("attached plate")
    };
    assert_eq!(side, sheet::NormalSide::Against);
    let Picks::Named(items) = attachment.picks else {
        panic!("members")
    };
    let native = items
        .as_slice()
        .iter()
        .map(|item| {
            item.native
                .as_ref()
                .expect("historical edge name")
                .value
                .clone()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        native,
        [2, 1].map(|selector| NativeNameValue::Integers(vec![selector]))
    );
    let sheet::SheetMetalKind::AttachedBend {
        inside_radius,
        relief,
        transition_radius,
        ..
    } = kind(&bend_operation, SketchData::default(), nodes).expect("attached bend")
    else {
        panic!("bend")
    };
    assert_eq!(inside_radius, Dimension::Literal(positive(1.0)));
    assert_eq!(relief.width, Dimension::Literal(positive(2.0)));
    assert_eq!(relief.depth, Dimension::Literal(positive(3.0)));
    assert_eq!(relief.minimum_remnant, Dimension::Literal(nonnegative(4.0)));
    assert_eq!(relief.seam_gap, Dimension::Literal(nonnegative(0.5)));
    assert_eq!(transition_radius, Dimension::Literal(nonnegative(6.0)));
    assert!(matches!(
        kind(&corner, SketchData::default(), nodes),
        Ok(sheet::SheetMetalKind::UnchangedCorner { .. })
    ));
}

#[test]
fn generated_attachments_keep_producer_and_local_name() {
    let producer = feature_id("base");
    let value = EdgeRead::Generated {
        edges: ["edge-2", "edge-1"]
            .map(|name| GeneratedEdge {
                feature: producer.clone(),
                local_id: NonBlankString::new(name.to_owned()).expect("name"),
            })
            .to_vec(),
        native: ATTACHMENT.to_owned(),
    };
    assert!(attachment_edges(&value, Nodes::EMPTY).is_err());
    let (nodes, operations) = history(vec![(
        "base",
        Operation::Corner {
            bend: feature_id("bend"),
        },
    )]);
    let nodes = Nodes {
        nodes: &nodes,
        operations: &operations,
    };
    let selection = attachment_edges(&value, nodes).expect("generated attachment");
    let Picks::Named(items) = selection.picks else {
        panic!("members")
    };
    for (item, name) in items.as_slice().iter().zip(["edge-2", "edge-1"]) {
        assert_eq!(
            item,
            &selections::named(name, Some(NativeOwner::Feature(producer.clone())))
                .expect("generated edge name")
        );
    }
}

#[test]
fn corner_seam_keeps_its_native_source_kind() {
    let seam = Operation::CornerSeam {
        edges: EdgeRead::Native("synthetic".into()),
        seam: None,
    };
    assert!(matches!(
        kind(&seam, SketchData::default(), Nodes::EMPTY),
        Ok(sheet::SheetMetalKind::Native(name)) if name.as_str() == "inventor:SheetMetalCornerSeam"
    ));
}

#[test]
fn corner_seam_of_two_edges_pairs_them_as_one_corner() {
    use crate::feature::operation::operands::SeamRead;
    let (nodes, operations) = history(vec![(
        "base",
        Operation::Corner {
            bend: feature_id("bend"),
        },
    )]);
    let nodes = Nodes {
        nodes: &nodes,
        operations: &operations,
    };
    let edge = |name: &str| GeneratedEdge {
        feature: nodes.nodes[0].id.clone(),
        local_id: NonBlankString::new(name).expect("name"),
    };
    let seam = |names: &[&str]| Operation::CornerSeam {
        edges: EdgeRead::Generated {
            edges: names.iter().map(|name| edge(name)).collect(),
            native: ATTACHMENT.to_owned(),
        },
        seam: Some(Box::new(SeamRead {
            form: sheet::CornerSeamForm::Butt { gap: None },
            relief: None,
        })),
    };
    let lowered = kind(&seam(&["edge-1", "edge-2"]), SketchData::default(), nodes);
    assert!(matches!(
        lowered,
        Ok(sheet::SheetMetalKind::CornerSeam { corners, .. }) if corners.len() == 1
    ));
    let three = kind(
        &seam(&["edge-1", "edge-2", "edge-3"]),
        SketchData::default(),
        nodes,
    );
    assert!(matches!(three, Ok(sheet::SheetMetalKind::Native(_))));
}
