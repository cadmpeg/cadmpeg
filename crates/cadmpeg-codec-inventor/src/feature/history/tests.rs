// SPDX-License-Identifier: Apache-2.0
use crate::feature::history::History;
use crate::feature::operation::{Operation, SplitTool};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::{build, HistoryNodeKind, WorkGeometryHolder};
use crate::design::scope::{BrepSegmentName, BrepSegmentRole, PmDcModelRoot, PmDcModelRootPayload};
use crate::design::DesignInventory;
use crate::feature::tests::{
    label_payload, reference, reference_list, segment, test_feature, test_header, work_axis,
    work_point,
};
use crate::feature::{
    ClassId, FeatureInventory, PmDcFeatureLabel, PmDcFeaturePropertyKind, PmDcFeatureTerminator,
    PmDcFeatureTerminatorPayload, FEATURE_LABEL_TYPE, FEATURE_TYPE, ORIGIN_FOLDER_TYPE,
    USER_COORDINATE_SYSTEM_TYPE,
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
        label_payload(19, owner, record, &one_based, name.to_owned(), class_id),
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

/// The history of `inventory` with the records of `design`.
fn history_of(
    inventory: &FeatureInventory,
    design: &DesignInventory,
    sketches: &[crate::sketch::PmDcSketch],
) -> History {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("history context");
    build(&ctx, "generated", inventory, design, sketches, &[]).expect("history")
}

#[test]
fn history_follows_browser_order_and_end_of_part() {
    let (inventory, sketches) = inventory();
    let history = history_of(&inventory, &design(), &sketches);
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
    let history = history_of(&inventory, &design(), &sketches);
    assert_eq!(history.order, vec![7, 2, 11, 21]);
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
        work_axis(50, [0.0, 0.0, 1.0], [0.0, 0.0, 2.0]),
        work_axis(52, [-1.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        work_axis(64, [0.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        work_axis(65, [0.0, 0.0, 0.0], [0.0, 2.0, 0.0]),
        work_axis(66, [0.0, 0.0, 0.0], [0.0, 0.0, 2.0]),
        work_point(51, [1.0, 2.0, 3.0]),
        work_point(53, [0.0; 3]),
        work_point(67, [1.0; 3]),
    ];
    inventory.origin_folders = vec![folder_identity(41, ORIGIN_FOLDER_TYPE)];
    inventory.user_coordinate_systems = vec![folder_identity(60, USER_COORDINATE_SYSTEM_TYPE)];
    (inventory, sketches)
}

#[test]
fn history_places_work_axes_points_and_coordinate_systems_with_their_holders() {
    let (inventory, sketches) = work_geometry_inventory();
    let history = history_of(&inventory, &design(), &sketches);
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
    let history = history_of(&inventory, &design(), &sketches);
    assert_eq!(history.order[..3], [40, 72, 52]);
    let placed = history.placement(40).expect("placed origin plane");
    assert_eq!(placed.holder, WorkGeometryHolder::OriginFolder);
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
