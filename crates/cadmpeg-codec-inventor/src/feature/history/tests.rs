// SPDX-License-Identifier: Apache-2.0
use crate::feature::node::NodeKind;
use crate::feature::operation::{Operation, SplitTool};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::{build, HistoryNodeKind, WorkGeometryHolder};
use crate::design::scope::{BrepSegmentName, BrepSegmentRole, PmDcModelRoot, PmDcModelRootPayload};
use crate::design::DesignInventory;
use crate::feature::tests::{reference, reference_list, segment, test_feature, test_header};
use crate::feature::{
    ClassId, FeatureInventory, PmDcFeatureLabel, PmDcFeatureLabelPayload,
    PmDcFeatureLabelPayloadWire, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeaturePropertyPayload, PmDcFeatureTerminator, PmDcFeatureTerminatorPayload,
    PmDcLinkedHeader, FEATURE_LABEL_TYPE, FEATURE_TYPE, ORIGIN_FOLDER_TYPE,
    USER_COORDINATE_SYSTEM_TYPE, WORK_AXIS_TYPE, WORK_POINT_TYPE,
};
use crate::record_identity::{Located, RecordIdentity, RecordTypeId};

const EXTRUSION: ClassId = crate::feature::EXTRUSION_CLASS_ID;

fn token() -> cadmpeg_ir::ids::IdentityKey {
    segment()
}

/// A model root naming the B-rep segment `segment_name`.
fn model_root(ordinal: u32, segment_name: &str) -> PmDcModelRoot {
    Located::new(
        PmDcModelRootPayload {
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
            brep_segment: segment_name.to_owned(),
            scale: cadmpeg_ir::scalar::FiniteReal::ZERO,
            terminal_value: 0,
            trailing_value: None,
        },
        RecordTypeId::from_bytes(crate::design::scope::MODEL_ROOT_TYPE),
        token(),
        ordinal,
    )
}

/// The document and flat-pattern B-rep segments and their model roots.
fn design() -> DesignInventory {
    DesignInventory {
        parameters: Vec::new(),
        expressions: Vec::new(),
        units: Vec::new(),
        parameter_tables: Vec::new(),
        model_roots: vec![
            model_root(20, "MbBRepSegment"),
            model_root(0, "PmBRepSegment"),
        ],
        brep_segments: vec![
            BrepSegmentName {
                display_name: "PmBRepSegment".into(),
                role: BrepSegmentRole::Document,
            },
            BrepSegmentName {
                display_name: "MbBRepSegment".into(),
                role: BrepSegmentRole::FlatPattern,
            },
        ],
        issues: Vec::new(),
        opaque_base_units: std::collections::HashMap::default(),
        assembly: crate::design::AssemblyDesignRecords::default(),
        display_units: crate::design::DocumentDisplayUnits::default(),
    }
}

fn label(
    record: u32,
    owner: u32,
    name: &str,
    class_id: ClassId,
    parts: &[u32],
) -> PmDcFeatureLabel {
    let one_based = parts.iter().map(|ordinal| ordinal + 1).collect::<Vec<_>>();
    Located::new(
        PmDcFeatureLabelPayload::try_from(PmDcFeatureLabelPayloadWire {
            save_version_major: 19,
            header: PmDcLinkedHeader {
                header_value: 0,
                header_id: 0,
                values: [0; 2],
                flags_extension: None,
                owner: reference(owner + 1),
                parent: reference(0),
                next: reference(0),
            },
            index: record,
            participants: reference_list(&one_based),
            name: name.to_owned(),
            name_units: None,
            class_id: class_id.into(),
        })
        .expect("valid label fixture"),
        RecordTypeId::from_bytes(FEATURE_LABEL_TYPE),
        token(),
        record,
    )
}

fn terminator(ordinal: u32) -> PmDcFeatureTerminator {
    Located::new(
        PmDcFeatureTerminatorPayload {
            save_version_major: 19,
            header: test_header(),
            state: -1,
        },
        RecordTypeId::from_bytes(crate::feature::END_OF_FEATURES_TYPE),
        token(),
        ordinal,
    )
}

fn feature(ordinal: u32, flags: u32) -> crate::feature::PmDcFeature {
    let feature = test_feature(ordinal, 0, &[]);
    let mut payload = (*feature).clone();
    payload.header.flags = flags;
    Located::new(
        payload,
        RecordTypeId::from_bytes(FEATURE_TYPE),
        token(),
        ordinal,
    )
}

fn sketch(ordinal: u32) -> crate::sketch::PmDcSketch {
    Located::new(
        crate::sketch::PmDcSketchPayload {
            save_version_major: 19,
            header: test_header(),
            state: 0,
            count_value: 0,
            entities: crate::pmdc::PmDcReferenceList::new(8, None, Vec::new())
                .expect("empty entity list"),
            transform: reference(0),
            direction: reference(0),
            values: [0; 2],
            auxiliary: None,
        },
        RecordTypeId::try_from("114d8790d011f8d10008cabc0663dc09".to_owned()).expect("sketch type"),
        token(),
        ordinal,
    )
}

/// Model tree: folder 1, Extrusion 2 consuming sketch 7, wrapper 3 holding
/// sketch 10 and feature 11, suppressed feature 4, end-of-part 5, feature 6.
/// Flat-pattern tree: feature 21 and end-of-part 22. Model root 0 is the
/// document model; model root 20 is the flat-pattern model.
fn inventory() -> (FeatureInventory, Vec<crate::sketch::PmDcSketch>) {
    let inventory = FeatureInventory {
        edge_inputs: crate::feature::edge_selection::EdgeInventory::default(),
        record_types: std::collections::HashMap::new(),
        features: vec![
            feature(2, 0x6200),
            feature(4, 0x6604),
            feature(6, 0x6200),
            feature(11, 0x6200),
            feature(21, 0x6200),
        ],
        pattern_features: Vec::new(),
        pattern_operands: crate::feature::pattern::Operands::default(),
        terminators: vec![terminator(5), terminator(22)],
        dimensions: Vec::new(),
        properties: Vec::new(),
        labels: vec![
            label(
                100,
                0,
                "",
                ClassId::try_from("0".repeat(32)).expect("class"),
                &[1, 2, 3, 4, 5, 6],
            ),
            label(101, 2, "Extrusion1", EXTRUSION, &[7]),
            label(
                102,
                3,
                "Face1",
                ClassId::try_from("0".repeat(32)).expect("class"),
                &[10, 11],
            ),
            label(103, 4, "Extrusion2", EXTRUSION, &[]),
            label(104, 6, "Extrusion3", EXTRUSION, &[]),
            label(105, 11, "Plate1", EXTRUSION, &[]),
            label(
                106,
                20,
                "",
                ClassId::try_from("0".repeat(32)).expect("class"),
                &[21, 22],
            ),
            label(107, 21, "Definition1", EXTRUSION, &[]),
        ],
        entity_style_links: Vec::new(),
        kernel_entity_links: Vec::new(),
        work_planes: Vec::new(),
        issues: Vec::new(),
        ..Default::default()
    };
    (inventory, vec![sketch(7), sketch(10)])
}

#[test]
fn history_follows_browser_order_and_end_of_part() {
    let (inventory, sketches) = inventory();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("history context");
    let history = build(&ctx, "generated", &inventory, &design(), &sketches, &[]).expect("history");
    assert_eq!(history.order, vec![7, 2, 10, 11, 4, 6, 21]);
    let placement = |ordinal| history.placement(ordinal).expect("placed record");
    assert_eq!(placement(7).kind, HistoryNodeKind::Sketch);
    assert_eq!(placement(2).ordinal, 2);
    assert!(!placement(4).below_end_of_part);
    assert!(placement(6).below_end_of_part);
    assert!(placement(6).model_history);
    assert!(!placement(21).model_history);
    assert!(!placement(21).below_end_of_part);
    assert_eq!(history.next_ordinal, 8);
}

#[test]
fn history_visits_a_repeated_member_once() {
    let (mut inventory, sketches) = inventory();
    inventory.labels[0] = label(
        100,
        0,
        "",
        ClassId::try_from("0".repeat(32)).expect("class"),
        &[2, 2, 3, 3],
    );
    inventory.labels[2] = label(
        102,
        3,
        "Face1",
        ClassId::try_from("0".repeat(32)).expect("class"),
        &[3, 11],
    );
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("history context");
    let history = build(&ctx, "generated", &inventory, &design(), &sketches, &[]).expect("history");
    assert_eq!(history.order, vec![7, 2, 11, 21]);
}

#[test]
fn history_keeps_distinct_flat_pattern_model_roots() {
    let (mut inventory, sketches) = inventory();
    let mut design = design();
    design.model_roots.push(model_root(30, "MbBRepSegment"));
    inventory.features.push(feature(31, 0));
    inventory.labels.push(label(130, 30, "", EXTRUSION, &[31]));
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("history context");
    let history = build(&ctx, "generated", &inventory, &design, &sketches, &[]).expect("history");
    let first = history.placement(21).expect("first flat-pattern feature");
    let second = history.placement(31).expect("second flat-pattern feature");
    assert!(!first.model_history);
    assert!(!second.model_history);
    assert_eq!(first.model_root, 20);
    assert_eq!(second.model_root, 30);
}

#[test]
fn projection_orders_history_and_marks_suppression() {
    let (inventory, sketches) = inventory();
    let design = design();
    let sketch_inventory = crate::sketch::SketchInventory {
        projection_links: Vec::new(),
        edge_items: Vec::new(),
        selector_sources: Vec::new(),
        sketches,
        entities: Vec::new(),
        transforms: Vec::new(),
        directions: Vec::new(),
        constraints: Vec::new(),
        text_members: Vec::new(),
        issues: Vec::new(),
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let projection = crate::feature::project(
        &ctx,
        &inventory,
        &design,
        &sketch_inventory,
        &crate::sketch::spatial::Inventory::default(),
        &[],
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
    .expect("feature projection");
    let rows = projection
        .nodes
        .iter()
        .map(|node| {
            (
                node.ordinal,
                node.name.clone(),
                node.suppressed,
                node.below_end,
                node.flat_pattern,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        vec![
            (1, None, Some(false), false, false),
            (2, Some("Extrusion1".into()), Some(false), false, false),
            (3, None, Some(false), false, false),
            (4, Some("Plate1".into()), Some(false), false, false),
            (5, Some("Extrusion2".into()), Some(true), false, false),
            (6, Some("Extrusion3".into()), Some(false), true, false),
            (7, Some("Definition1".into()), Some(false), false, true),
        ]
    );
    assert!(matches!(&projection.nodes[1].kind, NodeKind::Feature(kind) if kind == "Extrude"));
    assert!(matches!(projection.nodes[0].kind, NodeKind::Sketch));
    assert_eq!(projection.unresolved_features, 5);
    assert_eq!(projection.unresolved_states, 0);
}

/// Root order: work plane 42, origin folder 41 holding work planes 40 and 44,
/// then the base tree. Work plane 43 has no browser position.
fn work_plane_inventory() -> (FeatureInventory, Vec<crate::sketch::PmDcSketch>) {
    use crate::feature::work_plane::tests::work_plane;
    let (mut inventory, sketches) = inventory();
    let folder = ClassId::try_from("0".repeat(32)).expect("class");
    inventory.labels[0] = label(100, 0, "", folder, &[42, 41, 1, 2, 3, 4, 5, 6]);
    inventory
        .labels
        .push(label(140, 41, "Origin", folder, &[40, 44]));
    inventory
        .labels
        .push(label(141, 40, "XY Plane", folder, &[]));
    inventory
        .labels
        .push(label(142, 42, "Work Plane1", folder, &[]));
    inventory.labels.push(label(143, 44, "Skewed", folder, &[]));
    inventory.work_planes = vec![
        work_plane(40, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        work_plane(42, [0.0, 0.0, 1.5], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        work_plane(43, [0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        work_plane(44, [0.0; 3], [1.0, 0.0, 0.0], [0.6, 0.8, 0.0]),
    ];
    (inventory, sketches)
}

#[test]
fn history_places_browser_work_planes() {
    let (inventory, sketches) = work_plane_inventory();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("history context");
    let history = build(&ctx, "generated", &inventory, &design(), &sketches, &[]).expect("history");
    assert_eq!(history.order, vec![42, 40, 44, 7, 2, 10, 11, 4, 6, 21]);
    for ordinal in [40, 42, 44] {
        assert_eq!(
            history.placement(ordinal).expect("placed work plane").kind,
            HistoryNodeKind::WorkPlane
        );
    }
    assert!(history.placement(43).is_none());
}

fn project_work_planes(
    inventory: &FeatureInventory,
    sketches: Vec<crate::sketch::PmDcSketch>,
) -> crate::feature::FeatureProjection {
    let sketch_inventory = crate::sketch::SketchInventory {
        projection_links: Vec::new(),
        edge_items: Vec::new(),
        selector_sources: Vec::new(),
        sketches,
        entities: Vec::new(),
        transforms: Vec::new(),
        directions: Vec::new(),
        constraints: Vec::new(),
        text_members: Vec::new(),
        issues: Vec::new(),
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    crate::feature::project(
        &ctx,
        inventory,
        &design(),
        &sketch_inventory,
        &crate::sketch::spatial::Inventory::default(),
        &[],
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
    .expect("feature projection")
}

#[test]
fn work_planes_do_not_count_as_typed_feature_records() {
    let (mut inventory, sketches) = work_plane_inventory();
    inventory.features.truncate(1);
    let projection = project_work_planes(&inventory, sketches);
    assert_eq!(projection.unresolved_features, 1);
    assert_eq!(
        projection
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::WorkPlane(Some(_))))
            .count(),
        2
    );
}

#[test]
fn projection_writes_browser_work_planes_in_history_order() {
    let (inventory, sketches) = work_plane_inventory();
    let design = design();
    let sketch_inventory = crate::sketch::SketchInventory {
        projection_links: Vec::new(),
        edge_items: Vec::new(),
        selector_sources: Vec::new(),
        sketches,
        entities: Vec::new(),
        transforms: Vec::new(),
        directions: Vec::new(),
        constraints: Vec::new(),
        text_members: Vec::new(),
        issues: Vec::new(),
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let projection = crate::feature::project(
        &ctx,
        &inventory,
        &design,
        &sketch_inventory,
        &crate::sketch::spatial::Inventory::default(),
        &[],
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
    .expect("feature projection");
    let rows = projection
        .nodes
        .iter()
        .take(4)
        .map(|node| (node.ordinal, node.name.clone(), &node.kind))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 4);
    assert_eq!((rows[0].0, rows[0].1.as_deref()), (1, Some("Work Plane1")));
    assert_eq!((rows[1].0, rows[1].1.as_deref()), (2, Some("XY Plane")));
    assert_eq!((rows[2].0, rows[2].1.as_deref()), (3, Some("Skewed")));
    assert_eq!((rows[3].0, rows[3].1.as_deref()), (4, None));
    let NodeKind::WorkPlane(Some(frame)) = &projection.nodes[0].kind else {
        panic!("work plane")
    };
    assert_eq!(
        frame.origin.get(),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 15.0)
    );
    assert!(matches!(
        projection.nodes[2].kind,
        NodeKind::WorkPlane(None)
    ));
    assert!(matches!(projection.nodes[3].kind, NodeKind::Sketch));
    assert!(projection
        .nodes
        .iter()
        .all(|node| node.record != inventory.work_planes[2].id()));
    assert_eq!(projection.nodes.len(), 10);
    assert_eq!(projection.unresolved_features, 5);
}

#[test]
fn a_work_plane_built_from_a_nested_work_plane_follows_it() {
    use crate::feature::work_plane::tests::work_plane;
    let (mut inventory, sketches) = work_plane_inventory();
    let folder = ClassId::try_from("0".repeat(32)).expect("class");
    let position = inventory
        .labels
        .iter()
        .position(|label| label.name() == Some("Work Plane1"))
        .expect("work-plane label");
    inventory.labels[position] = label(142, 42, "Work Plane1", folder, &[45, 40]);
    inventory
        .labels
        .push(label(145, 45, "Work Plane0", folder, &[]));
    inventory.work_planes.push(work_plane(
        45,
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    ));
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("history context");
    let history = build(&ctx, "generated", &inventory, &design(), &sketches, &[]).expect("history");
    assert_eq!(history.order[..4], [45, 40, 42, 44]);
    assert_eq!(
        history.placement(45).expect("nested work plane").kind,
        HistoryNodeKind::WorkPlane
    );
    let projection = project_work_planes(&inventory, sketches);
    assert_eq!(projection.nodes[0].name.as_deref(), Some("Work Plane0"));
}

#[test]
fn solid_split_binds_its_plane_to_the_placed_work_plane_feature() {
    use crate::feature::split::tests::solid::{plane_split_at, properties_at};
    for (plane, root, binds) in [
        (42, [42, 41, 30, 1], true),
        (44, [42, 41, 30, 1], false),
        (43, [42, 41, 30, 1], false),
        (42, [41, 30, 42, 1], false),
    ] {
        let (mut inventory, sketches) = work_plane_inventory();
        let folder = ClassId::try_from("0".repeat(32)).expect("class");
        let mut members = root.to_vec();
        members.extend([2, 3, 4, 5, 6]);
        inventory.labels[0] = label(100, 0, "", folder, &members);
        inventory.labels.push(label(
            150,
            30,
            "Split1",
            crate::feature::split::CLASS_ID,
            &[],
        ));
        inventory.features.push(plane_split_at(30, 60, plane));
        inventory.properties.extend(properties_at(60, 2));
        let projection = project_work_planes(&inventory, sketches);
        let split = projection
            .nodes
            .iter()
            .find(|node| node.name.as_deref() == Some("Split1"))
            .expect("split feature");
        assert_eq!(split.ordinal, if root[0] == 42 { 4 } else { 3 });
        let work_plane = projection
            .nodes
            .iter()
            .find(|node| node.record == inventory.work_planes[1].id())
            .expect("work-plane feature");
        match projection.operations.get(&split.record) {
            Some(Operation::SplitBody {
                tool: SplitTool::Plane { plane },
                ..
            }) => {
                assert!(binds, "{plane}");
                assert_eq!(plane, &work_plane.id);
                let result = projection
                    .results
                    .iter()
                    .find(|result| result.output_of == split.id)
                    .expect("split result");
                assert_eq!(result.bodies.len(), 2);
            }
            None => assert!(!binds, "{plane}"),
            Some(_) => panic!("unexpected split operation"),
        }
    }
}

fn finite(values: [f64; 3]) -> [cadmpeg_ir::scalar::FiniteReal; 3] {
    values.map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite"))
}

fn work_axis_property(ordinal: u32, origin: [f64; 3], span: [f64; 3]) -> PmDcFeatureProperty {
    Located::new(
        PmDcFeaturePropertyPayload {
            save_version_major: 19,
            header: test_header(),
            kind: PmDcFeaturePropertyKind::WorkAxis {
                entity_flags: 0,
                values: vec![0; 3],
                references: reference_list(&[]),
                marker: false,
                origin: finite(origin),
                span: finite(span),
                state: 0,
            },
        },
        RecordTypeId::from_bytes(WORK_AXIS_TYPE),
        token(),
        ordinal,
    )
}

fn work_point_property(ordinal: u32, origin: [f64; 3]) -> PmDcFeatureProperty {
    Located::new(
        PmDcFeaturePropertyPayload {
            save_version_major: 19,
            header: test_header(),
            kind: PmDcFeaturePropertyKind::WorkPoint {
                entity_flags: 0,
                values: vec![0; 3],
                origin: finite(origin),
                references: [reference_list(&[]), reference_list(&[])],
            },
        },
        RecordTypeId::from_bytes(WORK_POINT_TYPE),
        token(),
        ordinal,
    )
}

fn folder_identity(ordinal: u32, type_id: [u8; 16]) -> RecordIdentity {
    RecordIdentity {
        segment_token: token(),
        record_ordinal: ordinal,
        type_id: RecordTypeId::from_bytes(type_id),
    }
}

/// Root order: user axis 50, user point 51, origin folder 41 holding plane 40,
/// axis 52, and point 53, user coordinate system 60 holding planes 61 through
/// 63, axes 64 through 66, and point 67, then the base tree.
fn work_geometry_inventory() -> (FeatureInventory, Vec<crate::sketch::PmDcSketch>) {
    use crate::feature::work_plane::tests::work_plane;
    let (mut inventory, sketches) = inventory();
    let folder = ClassId::try_from("0".repeat(32)).expect("class");
    inventory.labels[0] = label(100, 0, "", folder, &[50, 51, 41, 60, 1, 2, 3, 4, 5, 6]);
    inventory
        .labels
        .push(label(140, 41, "Origin", folder, &[40, 52, 53]));
    inventory
        .labels
        .push(label(150, 50, "Work Axis1", folder, &[]));
    inventory
        .labels
        .push(label(151, 51, "Work Point1", folder, &[]));
    inventory.labels.push(label(
        160,
        60,
        "UCS1",
        folder,
        &[61, 62, 63, 64, 65, 66, 67],
    ));
    inventory.work_planes = vec![
        work_plane(40, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        work_plane(61, [1.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        work_plane(62, [1.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        work_plane(63, [1.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    ];
    inventory.properties = vec![
        work_axis_property(50, [0.0, 0.0, 1.0], [0.0, 0.0, 2.0]),
        work_axis_property(52, [-1.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        work_axis_property(64, [0.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        work_axis_property(65, [0.0, 0.0, 0.0], [0.0, 2.0, 0.0]),
        work_axis_property(66, [0.0, 0.0, 0.0], [0.0, 0.0, 2.0]),
        work_point_property(51, [1.0, 2.0, 3.0]),
        work_point_property(53, [0.0; 3]),
        work_point_property(67, [1.0; 3]),
    ];
    inventory.origin_folders = vec![folder_identity(41, ORIGIN_FOLDER_TYPE)];
    inventory.user_coordinate_systems = vec![folder_identity(60, USER_COORDINATE_SYSTEM_TYPE)];
    (inventory, sketches)
}

#[test]
fn history_places_work_axes_points_and_coordinate_systems_with_their_holders() {
    let (inventory, sketches) = work_geometry_inventory();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("history context");
    let history = build(&ctx, "generated", &inventory, &design(), &sketches, &[]).expect("history");
    assert_eq!(
        history.order,
        vec![50, 51, 40, 52, 53, 61, 62, 63, 64, 65, 66, 67, 60, 7, 2, 10, 11, 4, 6, 21]
    );
    let placement = |ordinal| history.placement(ordinal).expect("placed record");
    assert_eq!(placement(50).kind, HistoryNodeKind::WorkAxis);
    assert_eq!(placement(50).holder, WorkGeometryHolder::User);
    assert_eq!(placement(51).kind, HistoryNodeKind::WorkPoint);
    assert_eq!(placement(51).holder, WorkGeometryHolder::User);
    assert_eq!(placement(40).kind, HistoryNodeKind::WorkPlane);
    assert_eq!(placement(40).holder, WorkGeometryHolder::OriginFolder);
    assert_eq!(placement(52).holder, WorkGeometryHolder::OriginFolder);
    assert_eq!(placement(53).holder, WorkGeometryHolder::OriginFolder);
    assert_eq!(placement(61).holder, WorkGeometryHolder::CoordinateSystem);
    assert_eq!(placement(64).kind, HistoryNodeKind::WorkAxis);
    assert_eq!(placement(64).holder, WorkGeometryHolder::CoordinateSystem);
    assert_eq!(placement(67).holder, WorkGeometryHolder::CoordinateSystem);
    assert_eq!(placement(60).kind, HistoryNodeKind::WorkFrame);
    assert_eq!(placement(60).holder, WorkGeometryHolder::User);
    // The origin folder and the coordinate system records take no position.
    assert!(history.placement(41).is_none());
}

#[test]
fn a_work_axis_listed_in_a_work_plane_label_precedes_the_plane() {
    use crate::feature::work_plane::tests::work_plane;
    let (mut inventory, sketches) = work_geometry_inventory();
    let folder = ClassId::try_from("0".repeat(32)).expect("class");
    // User plane 70 is built from user axis 71; the root lists only the plane.
    inventory.labels[0] = label(100, 0, "", folder, &[70, 1, 2, 3, 4, 5, 6]);
    inventory
        .labels
        .push(label(170, 70, "Work Plane2", folder, &[71]));
    inventory
        .labels
        .push(label(171, 71, "Work Axis2", folder, &[]));
    inventory
        .work_planes
        .push(work_plane(70, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
    inventory
        .properties
        .push(work_axis_property(71, [0.0; 3], [1.0, 0.0, 0.0]));
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("history context");
    let history = build(&ctx, "generated", &inventory, &design(), &sketches, &[]).expect("history");
    assert_eq!(history.order[..2], [71, 70]);
    assert_eq!(
        history.placement(71).expect("placed axis").kind,
        HistoryNodeKind::WorkAxis
    );
    assert_eq!(
        history.placement(71).expect("placed axis").holder,
        WorkGeometryHolder::User
    );
}

#[test]
fn origin_membership_wins_wherever_else_a_label_lists_the_item() {
    use crate::feature::work_plane::tests::work_plane;
    let (mut inventory, sketches) = work_geometry_inventory();
    let folder = ClassId::try_from("0".repeat(32)).expect("class");
    // User plane 72 lists origin plane 40 as the plane it is built from, and
    // the root lists the user plane before the origin folder.
    inventory.labels[0] = label(100, 0, "", folder, &[72, 41, 1, 2, 3, 4, 5, 6]);
    inventory
        .labels
        .push(label(172, 72, "Work Plane3", folder, &[40]));
    inventory.work_planes.push(work_plane(
        72,
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    ));
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("history context");
    let history = build(&ctx, "generated", &inventory, &design(), &sketches, &[]).expect("history");
    assert_eq!(history.order[..3], [40, 72, 52]);
    let placed = history.placement(40).expect("placed origin plane");
    assert_eq!(placed.holder, WorkGeometryHolder::OriginFolder);
}

#[test]
fn projection_writes_work_axes_points_and_coordinate_systems_as_datums() {
    let (inventory, sketches) = work_geometry_inventory();
    let projection = project_work_planes(&inventory, sketches);
    let by_name = |name: &str| {
        projection
            .nodes
            .iter()
            .find(|node| node.name.as_deref() == Some(name))
            .expect("named node")
    };
    let NodeKind::WorkAxis(Some(axis)) = &by_name("Work Axis1").kind else {
        panic!("work axis")
    };
    assert_eq!(
        axis.origin.get(),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 10.0)
    );
    assert_eq!(
        cadmpeg_ir::math::Vector3::from(axis.direction),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );
    assert_eq!(by_name("Work Axis1").holder, WorkGeometryHolder::User);
    let NodeKind::WorkPoint(Some(point)) = &by_name("Work Point1").kind else {
        panic!("work point")
    };
    assert_eq!(point.get(), cadmpeg_ir::math::Point3::new(10.0, 20.0, 30.0));
    let NodeKind::WorkFrame(Some(frame)) = &by_name("UCS1").kind else {
        panic!("coordinate system")
    };
    assert_eq!(
        frame.origin.get(),
        cadmpeg_ir::math::Point3::new(10.0, 10.0, 10.0)
    );
    assert_eq!(
        cadmpeg_ir::math::Vector3::from(frame.x_axis),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
    );
    let origin_axis = projection
        .nodes
        .iter()
        .find(|node| node.record == inventory.properties[1].id())
        .expect("origin axis node");
    assert_eq!(origin_axis.holder, WorkGeometryHolder::OriginFolder);
    let ucs_axis = projection
        .nodes
        .iter()
        .find(|node| node.record == inventory.properties[2].id())
        .expect("coordinate-system axis node");
    assert_eq!(ucs_axis.holder, WorkGeometryHolder::CoordinateSystem);
}

/// Seed 2, pattern 3, generated instance 8. The pattern label lists the
/// instance only when `listed`. The document root places the instance only
/// when `placed`.
fn surface_extrusion_pattern(listed: bool, placed: bool, flags: u32) -> FeatureInventory {
    let surface = super::super::SURFACE_EXTRUSION_CLASS_ID;
    let rectangular = super::super::RECTANGULAR_PATTERN_CLASS_ID;
    let mut occurrence = test_feature(8, 4, &[(0, 10), (1, 11), (2, 12), (3, 13)]);
    occurrence.edit(|payload| {
        payload.header.flags = flags;
        payload.outline_value = 3;
    });
    let mut seed = test_feature(2, 0, &[]);
    seed.edit(|payload| payload.header.source_index = 20);
    let mut header = test_header();
    header.source_index = 50;
    let pattern = Located::new(
        crate::feature::PmDcPatternFeaturePayload {
            save_version_major: 19,
            header,
            state: -1,
            outline_value: 0,
            properties: reference_list(&[]),
            value: 0,
            participants: reference_list(&[3]),
            family: crate::feature::PmDcPatternFamily::Rectangular,
            property_slots: Vec::new(),
            control: 0,
            extension_values: Vec::new(),
        },
        RecordTypeId::from_bytes(crate::feature::RECTANGULAR_PATTERN_FEATURE_TYPE),
        token(),
        3,
    );
    let variable = |ordinal, word| {
        crate::feature::tests::test_property(
            ordinal,
            PmDcFeaturePropertyKind::RdxVariable {
                name: String::new(),
                name_value: 0,
                nominal_value: word,
                model_value: word,
            },
        )
    };
    let folder = ClassId::try_from("0".repeat(32)).expect("class");
    let mut root = vec![3];
    if placed {
        root.push(8);
    }
    FeatureInventory {
        features: vec![seed, occurrence],
        pattern_features: vec![pattern],
        properties: vec![
            variable(10, 7),
            variable(11, 20),
            variable(12, 50),
            crate::feature::tests::test_property(
                13,
                PmDcFeaturePropertyKind::SurfaceBody {
                    body: crate::pmdc::PmDcReference::new(1, false).expect("body reference"),
                },
            ),
        ],
        labels: vec![
            label(100, 0, "", folder, &root),
            label(
                102,
                3,
                "Rectangular Pattern1",
                rectangular,
                if listed { &[8] } else { &[] },
            ),
            label(101, 8, "", surface, &[]),
        ],
        ..Default::default()
    }
}

#[test]
fn an_unplaced_rectangular_surface_extrusion_instance_is_not_a_separate_feature() {
    for flags in [0x6200, 0x6604] {
        let inventory = surface_extrusion_pattern(true, false, flags);
        let occurrence = inventory.features[1].id();
        let projection = project_work_planes(&inventory, Vec::new());
        assert!(
            projection
                .nodes
                .iter()
                .all(|node| node.record != occurrence),
            "{flags:#x}"
        );
        assert_eq!(projection.unresolved_features, 2, "{flags:#x}");
    }
}

#[test]
fn a_surface_extrusion_instance_outside_its_pattern_label_stays_unresolved() {
    let inventory = surface_extrusion_pattern(false, false, 0x6200);
    let projection = project_work_planes(&inventory, Vec::new());
    assert_eq!(projection.unresolved_features, 3);
}

#[test]
fn a_browser_placed_surface_extrusion_instance_stays_a_feature() {
    let inventory = surface_extrusion_pattern(true, true, 0x6200);
    let occurrence = inventory.features[1].id();
    let projection = project_work_planes(&inventory, Vec::new());
    assert!(projection
        .nodes
        .iter()
        .any(|node| node.record == occurrence));
    assert_eq!(projection.unresolved_features, 3);
}
