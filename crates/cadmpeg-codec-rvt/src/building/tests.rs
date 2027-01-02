// SPDX-License-Identifier: Apache-2.0
//! Unit tests for building-domain emission, derived B-rep validity, and
//! deterministic refusal of ambiguous missing-geometry cases.

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::{CadIr, Exactness, ExternalDocument};

use crate::ids;
use crate::loss::RvtLossCode;
use crate::model::{LevelEntry, MaterialEntry, RvtModel};

use super::mep::{MepConnectorData, MepCurveRecord};
use super::spatial::{PlanCircuitData, RoomPlanRecord, RoomRecord, SpatialKind};
use super::stairs::{
    RailingRecord, StairLandingRecord, StairRecord, StairRunRecord, StairSupportRecord,
};
use super::types::{
    CompoundLayerData, CompoundStructureData, DuctSectionShape, MepTypeRecord, WallTypeRecord,
};
use super::walls::{WallCutStep, WallJoin, WallRecord};
use super::{emit_ir, BuildingModel, Line3Ft};

fn make_ir_with_root() -> CadIr {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(b"", &arena, &DecodePolicy::default()).expect("context");
    let mut ir = CadIr::empty();
    if let Some(root) = ir
        .state_root_definition(&ctx, ids::root_definition_id(), ExternalDocument::default())
        .expect("state root definition")
    {
        root.kind = Some(ProductDefinitionKind::Assembly);
    }
    ir
}

fn make_base_model() -> RvtModel {
    let mut model = RvtModel::default();
    model.levels.insert(
        10,
        LevelEntry {
            name: Some("Level 1".to_owned()),
            elevation_ft: Some(0.0),
        },
    );
    model.materials.insert(
        50,
        MaterialEntry {
            id: 50,
            name: Some("Concrete".to_owned()),
            color_rgb: None,
            transparency: None,
            shininess: None,
            smoothness: None,
            ..MaterialEntry::default()
        },
    );
    model
}

fn basic_wall_type(id: u64, thickness_ft: f64) -> WallTypeRecord {
    WallTypeRecord {
        id,
        class_name: "BasicWallType".to_owned(),
        name: Some("Generic - 200mm".to_owned()),
        function: Some(1),
        compound: Some(CompoundStructureData {
            layers: vec![
                CompoundLayerData {
                    width_ft: thickness_ft * 0.2,
                    function: 4,
                    material_id: None,
                },
                CompoundLayerData {
                    width_ft: thickness_ft * 0.8,
                    function: 1,
                    material_id: Some(50),
                },
            ],
            num_shell_layers_ext: Some(1),
            num_shell_layers_int: Some(0),
            end_cap: Some(1),
            opening_wrapping: Some(0),
        }),
        panel_id: None,
        sub_wall_type_ids: Vec::new(),
    }
}

fn straight_wall(id: u64, type_id: u64, has_saved_geom: bool) -> WallRecord {
    WallRecord {
        id,
        class_name: "SWall".to_owned(),
        type_id: Some(type_id),
        base_level_id: Some(10),
        top_level_id: None,
        base_offset_ft: Some(0.0),
        top_offset_ft: Some(0.0),
        base_extension_ft: Some(0.0),
        top_extension_ft: Some(0.0),
        height_ft: Some(10.0),
        location_line: Some(Line3Ft {
            origin: [0.0, 0.0, 0.0],
            direction: [1.0, 0.0, 0.0],
            start_param: 0.0,
            end_param: 20.0,
        }),
        location_arc: None,
        location_line_mode: Some(0),
        is_flipped: Some(false),
        is_structural: Some(true),
        structural_usage: Some(1),
        cross_section: Some(1),
        has_edited_profile: false,
        joins: Vec::new(),
        cut_steps: Vec::new(),
        has_saved_geom,
        is_curtain_panel_wall: false,
        footing_id: None,
    }
}

#[test]
fn derives_straight_unjoined_wall_and_refuses_joined_or_cut_walls() {
    let model = make_base_model();
    let mut b = BuildingModel::default();
    b.wall_types
        .insert(100, basic_wall_type(100, 0.656_167_979));
    // Wall 101: eligible for derived 6-face prism.
    b.walls.insert(101, straight_wall(101, 100, false));
    // Wall 102: joined — must NOT derive a box.
    let mut joined = straight_wall(102, 100, false);
    joined.joins.push(WallJoin {
        partner_id: 999,
        joined_end: 0,
    });
    b.walls.insert(102, joined);
    // Wall 103: cut by door — must NOT derive a box.
    let mut cut = straight_wall(103, 100, false);
    cut.cut_steps.push(WallCutStep {
        kind: "cutout".to_owned(),
        cutter_id: 500,
        cuts_something: Some(true),
    });
    b.walls.insert(103, cut);
    // decoupled building model

    let mut ir = make_ir_with_root();
    let mut ann = AnnotationBuilder::new();
    let mut losses = Vec::new();
    emit_ir(
        &b,
        &model,
        &std::collections::BTreeMap::new(),
        &mut ir,
        &mut ann,
        &mut losses,
    );
    crate::decode::sort_and_dedup_ir(&mut ir);

    crate::decode::sort_and_dedup_ir(&mut ir);
    let report = validate_neutral(&ir).expect("validate_neutral");
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.vertices.len(), 8);

    let body_id = ir.geometry.bodies[0].id.as_str();
    let built = ann.build();
    let note = built
        .exactness()
        .iter()
        .find(|(k, _)| k.as_str() == body_id)
        .expect("derived body annotated");
    assert_eq!(note.1.entity(), Exactness::Derived);

    assert!(losses
        .iter()
        .any(|l| RvtLossCode::BuildingBodyDerived.matches(l)));
    assert!(losses.iter().any(
        |l| RvtLossCode::BuildingGeometryMissing.matches(l) && l.message.contains("2 `SWall`")
    ));
    assert!(ir.model.attributes.iter().any(|a| {
        a.name == "rvt.compound.layer"
            && a.values
                .iter()
                .any(|v| matches!(v, Some(AttributeValue::String(s)) if s == "Concrete"))
    }));
}

/// The file stores the line, height and layers of the wall, and no B-rep.
#[test]
fn every_record_of_a_derived_wall_body_is_derived() {
    let mut b = BuildingModel::default();
    b.wall_types
        .insert(100, basic_wall_type(100, 0.656_167_979));
    b.walls.insert(101, straight_wall(101, 100, false));
    let mut ir = make_ir_with_root();
    let stored = ids::point_id(ids::DocKey::Main, 7, 0);
    ir.geometry.points.push(Point::new(
        stored.clone(),
        FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).expect("a finite point"),
        None,
    ));
    let mut annotations = AnnotationBuilder::new();
    emit_ir(
        &b,
        &make_base_model(),
        &std::collections::BTreeMap::new(),
        &mut ir,
        &mut annotations,
        &mut Vec::new(),
    );
    let annotations = annotations.build();
    let unmarked: Vec<&str> = ir
        .geometry
        .identities()
        .filter(|id| {
            annotations
                .exactness()
                .get(*id)
                .is_none_or(|note| note.entity() != Exactness::Derived)
        })
        .collect();
    assert_eq!(unmarked, [stored.as_str()]);
    assert_eq!(ir.geometry.bodies.len(), 1);
}

#[test]
fn derives_pipe_cylinder_and_rectangular_duct_prism_and_refuses_oval_duct() {
    let model = make_base_model();
    let mut b = BuildingModel::default();
    b.mep_types.insert(
        200,
        MepTypeRecord {
            id: 200,
            class_name: "AbsDuctType".to_owned(),
            name: Some("Rect Duct".to_owned()),
            duct_shape: Some(DuctSectionShape::Rectangular),
            with_fittings: Some(true),
        },
    );
    b.mep_types.insert(
        201,
        MepTypeRecord {
            id: 201,
            class_name: "AbsDuctType".to_owned(),
            name: Some("Oval Duct".to_owned()),
            duct_shape: Some(DuctSectionShape::Oval),
            with_fittings: Some(true),
        },
    );
    b.mep_types.insert(
        202,
        MepTypeRecord {
            id: 202,
            class_name: "RbsPipeType".to_owned(),
            name: Some("Copper Pipe".to_owned()),
            duct_shape: None,
            with_fittings: Some(true),
        },
    );
    // Pipe along -Y with OD = 2 * 6.35 mm.
    b.mep_curves.insert(
        301,
        MepCurveRecord {
            id: 301,
            class_name: "RbsPipeCurve".to_owned(),
            type_id: Some(202),
            level_id: Some(10),
            system_type_id: Some(20),
            overall_size: Some("12 mm".to_owned()),
            line: Some(Line3Ft {
                origin: [0.0, 0.0, 1.0],
                direction: [0.0, -1.0, 0.0],
                start_param: 0.0,
                end_param: 2.0,
            }),
            width_or_diameter_ft: Some(0.041_666_666_666_666_664),
            height_ft: None,
            outer_diameter_ft: Some(0.041_666_666_666_666_664),
            inner_diameter_ft: Some(0.035),
            insulation_thickness_ft: Some(0.0),
            normal: None,
            connectors: vec![MepConnectorData {
                index: 0,
                direction_code: Some(2),
                system_type_code: Some(20),
                system_id: Some(400),
                flow: Some(0.03),
                joined_element_ids: vec![900],
            }],
            has_saved_geom: false,
        },
    );
    // Non-square rectangular duct W=200mm, H=150mm along +Z, normal=+Y.
    b.mep_curves.insert(
        302,
        MepCurveRecord {
            id: 302,
            class_name: "RbsDuctCurve".to_owned(),
            type_id: Some(200),
            level_id: Some(10),
            system_type_id: Some(2),
            overall_size: None,
            line: Some(Line3Ft {
                origin: [1.0, 2.0, 0.0],
                direction: [0.0, 0.0, 1.0],
                start_param: 0.0,
                end_param: 3.0,
            }),
            width_or_diameter_ft: Some(200.0 / 304.8),
            height_ft: Some(150.0 / 304.8),
            outer_diameter_ft: None,
            inner_diameter_ft: None,
            insulation_thickness_ft: None,
            normal: Some([0.0, 1.0, 0.0]),
            connectors: Vec::new(),
            has_saved_geom: false,
        },
    );
    // Oval duct — must NOT emit a box.
    b.mep_curves.insert(
        303,
        MepCurveRecord {
            id: 303,
            class_name: "RbsDuctCurve".to_owned(),
            type_id: Some(201),
            level_id: Some(10),
            system_type_id: None,
            overall_size: None,
            line: Some(Line3Ft {
                origin: [0.0, 0.0, 0.0],
                direction: [1.0, 0.0, 0.0],
                start_param: 0.0,
                end_param: 3.0,
            }),
            width_or_diameter_ft: Some(1.0),
            height_ft: Some(0.5),
            outer_diameter_ft: None,
            inner_diameter_ft: None,
            insulation_thickness_ft: None,
            normal: Some([0.0, 0.0, 1.0]),
            connectors: Vec::new(),
            has_saved_geom: false,
        },
    );
    // decoupled building model

    let mut ir = make_ir_with_root();
    let mut ann = AnnotationBuilder::new();
    let mut losses = Vec::new();
    emit_ir(
        &b,
        &model,
        &std::collections::BTreeMap::new(),
        &mut ir,
        &mut ann,
        &mut losses,
    );
    crate::decode::sort_and_dedup_ir(&mut ir);

    crate::decode::sort_and_dedup_ir(&mut ir);
    let report = validate_neutral(&ir).expect("validate_neutral");
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
    // Pipe (4 faces) + rectangular duct (6 faces) = 2 bodies, 10 faces.
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_eq!(ir.geometry.faces.len(), 10);
    let built = ann.build();
    for body in &ir.geometry.bodies {
        let note = built
            .exactness()
            .iter()
            .find(|(k, _)| k.as_str() == body.id.as_str())
            .expect("derived mep body annotated");
        assert_eq!(note.1.entity(), Exactness::Derived);
    }
    assert!(losses
        .iter()
        .any(|l| RvtLossCode::BuildingGeometryMissing.matches(l)
            && l.message.contains("1 `RbsDuctCurve`")));
    assert!(ir.model.attributes.iter().any(|a| {
        a.name == "rvt.mep.connector"
            && a.values
                .iter()
                .any(|v| matches!(v, Some(AttributeValue::String(s)) if s == "out"))
            && a.values
                .iter()
                .any(|v| matches!(v, Some(AttributeValue::Integer(900))))
    }));
}

#[test]
fn emits_rooms_without_solids_and_nests_stair_components() {
    let model = make_base_model();
    let mut b = BuildingModel::default();
    b.rooms.insert(
        401,
        RoomRecord {
            id: 401,
            kind: SpatialKind::Room,
            number: Some("101".to_owned()),
            name: Some("Kitchen".to_owned()),
            level_id: Some(10),
            upper_level_id: None,
            height_ft: Some(9.0),
            zone_id: None,
            circuit_id: Some(1),
            is_plenum: Some(false),
            is_occupiable: Some(true),
            bounded_by_link: true,
            bounding_elem_ids: vec![101],
        },
    );
    b.room_plans.insert(
        402,
        RoomPlanRecord {
            level_id: Some(10),
            circuits: vec![
                PlanCircuitData {
                    circuit_id: 0,
                    area_sqft: -1000.0,
                    boundary_loops_ft: Vec::new(),
                },
                PlanCircuitData {
                    circuit_id: 1,
                    area_sqft: 874.4601,
                    boundary_loops_ft: Vec::new(),
                },
            ],
        },
    );
    b.stairs.insert(
        500,
        StairRecord {
            id: 500,
            class_name: "StairsElement".to_owned(),
            type_id: None,
            base_level_id: Some(10),
            top_level_id: None,
            riser_height_ft: Some(0.58),
            tread_depth_ft: Some(0.92),
            riser_count: Some(17),
            stair_height_ft: Some(9.86),
            repeat_level_ids: vec![11, 12],
        },
    );
    b.stair_runs.insert(
        501,
        StairRunRecord {
            id: 501,
            stair_id: Some(500),
            type_id: None,
            width_ft: Some(3.5),
            bottom_elevation_ft: Some(0.0),
            top_elevation_ft: Some(4.93),
            tread_count: 16,
        },
    );
    b.stair_landings.insert(
        502,
        StairLandingRecord {
            id: 502,
            stair_id: Some(500),
            type_id: None,
            base_elevation_ft: Some(4.93),
        },
    );
    b.stair_supports.insert(
        503,
        StairSupportRecord {
            id: 503,
            stair_id: Some(500),
            type_id: None,
        },
    );
    b.railings.insert(
        504,
        RailingRecord {
            id: 504,
            type_id: None,
            level_id: Some(10),
            stair_id: Some(500),
            stair_component_id: None,
        },
    );
    // decoupled building model

    let mut ir = make_ir_with_root();
    let mut ann = AnnotationBuilder::new();
    let mut losses = Vec::new();
    emit_ir(
        &b,
        &model,
        &std::collections::BTreeMap::new(),
        &mut ir,
        &mut ann,
        &mut losses,
    );
    crate::decode::sort_and_dedup_ir(&mut ir);

    crate::decode::sort_and_dedup_ir(&mut ir);
    let report = validate_neutral(&ir).expect("validate_neutral");
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
    // Rooms never produce building solids.
    assert!(ir.geometry.bodies.is_empty());
    // Stair holds all 4 child occurrences (run, landing, support, stair-owned railing).
    let stair_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.label.as_deref() == Some("StairsElement:500"))
        .expect("stair definition");
    assert_eq!(stair_def.occurrences.len(), 4);
    assert!(ir
        .model
        .attributes
        .iter()
        .any(|a| a.name == "rvt.spatial.area_mm2"));
    assert!(ir
        .model
        .attributes
        .iter()
        .any(|a| a.name == "rvt.spatial.bounded_by_link"));
    assert!(ir
        .model
        .attributes
        .iter()
        .any(|a| a.name == "rvt.stair.repeat_level_ids"));
}

#[test]
fn multistory_stair_emits_repeated_level_occurrences() {
    let mut model = make_base_model();
    model.levels.insert(
        11,
        LevelEntry {
            name: Some("Level 2".to_owned()),
            elevation_ft: Some(10.0),
        },
    );
    model.levels.insert(
        12,
        LevelEntry {
            name: Some("Level 3".to_owned()),
            elevation_ft: Some(20.0),
        },
    );
    model.levels.insert(
        13,
        LevelEntry {
            name: Some("Level 4".to_owned()),
            elevation_ft: Some(30.0),
        },
    );
    model.levels.insert(
        14,
        LevelEntry {
            name: Some("Basement".to_owned()),
            elevation_ft: Some(-10.0),
        },
    );

    let mut b = BuildingModel::default();
    b.stairs.insert(
        700,
        StairRecord {
            id: 700,
            class_name: "StairsElement".to_owned(),
            type_id: None,
            base_level_id: Some(10),
            top_level_id: Some(11),
            riser_height_ft: Some(0.5),
            tread_depth_ft: Some(1.0),
            riser_count: Some(20),
            stair_height_ft: Some(10.0),
            repeat_level_ids: vec![10, 11, 12, 13, 14, 11],
        },
    );
    b.multistory_stairs.insert(
        710,
        super::stairs::MultistoryStairRecord {
            id: 710,
            type_id: None,
            standard_stair_id: Some(700),
            ref_level_id: Some(10),
            excluded_base_level_ids: vec![13],
        },
    );

    let mut ir = make_ir_with_root();
    let mut ann = AnnotationBuilder::new();
    let mut losses = Vec::new();
    let placements = emit_ir(
        &b,
        &model,
        &std::collections::BTreeMap::new(),
        &mut ir,
        &mut ann,
        &mut losses,
    );
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let stair_placements: Vec<_> = placements.iter().filter(|p| p.elem_id == 700).collect();
    // Base (10) + repeated (11, 12, 14); level 10 duplicate, excluded 13, and dup 11 skipped.
    assert_eq!(stair_placements.len(), 4);
    assert_eq!(stair_placements[0].level_id, Some(10));
    assert_eq!(stair_placements[0].occ_part, 0);
    assert!(stair_placements[0].transform_mm.is_none());

    let z_shifts: Vec<(Option<u64>, f64)> = stair_placements[1..]
        .iter()
        .map(|p| {
            (
                p.level_id,
                p.transform_mm.expect("repeat transform").rows()[2][3],
            )
        })
        .collect();
    assert_eq!(z_shifts.len(), 3);
    assert_eq!(z_shifts[0].0, Some(11));
    assert!((z_shifts[0].1 - 3048.0).abs() < 1.0e-6);
    assert_eq!(z_shifts[1].0, Some(12));
    assert!((z_shifts[1].1 - 6096.0).abs() < 1.0e-6);
    assert_eq!(z_shifts[2].0, Some(14));
    assert!((z_shifts[2].1 + 3048.0).abs() < 1.0e-6);
}

#[test]
fn emits_wall_location_line_attribute() {
    let model = make_base_model();
    let mut b = BuildingModel::default();
    b.wall_types
        .insert(100, basic_wall_type(100, 0.656_167_979));
    let mut w = straight_wall(101, 100, true);
    w.location_line_mode = Some(3);
    b.walls.insert(101, w);

    let mut ir = make_ir_with_root();
    let mut ann = AnnotationBuilder::new();
    let mut losses = Vec::new();
    emit_ir(
        &b,
        &model,
        &std::collections::BTreeMap::new(),
        &mut ir,
        &mut ann,
        &mut losses,
    );

    let loc_attr = ir
        .model
        .attributes
        .iter()
        .find(|a| a.name == "rvt.wall.location_line")
        .expect("rvt.wall.location_line attribute");
    assert_eq!(loc_attr.values, vec![Some(AttributeValue::Integer(3))]);
}

#[test]
fn extracts_room_boundary_loops_from_plan_topology() {
    use std::sync::Arc;

    use crate::model::ElementSummary;
    use crate::reader::{GraphObject, ObjectGraph};
    use crate::value::{FieldValue, ObjData};

    let obj = |mut pairs: Vec<(&str, FieldValue)>| {
        pairs.sort_by(|a, b| a.0.cmp(b.0));
        let keys: Arc<[Arc<str>]> = pairs
            .iter()
            .map(|(k, _)| Arc::from(*k))
            .collect::<Vec<_>>()
            .into();
        let values = pairs
            .into_iter()
            .map(|(_, v)| v)
            .collect::<Vec<_>>()
            .into_boxed_slice();
        ObjData { keys, values }
    };
    let key = |host: i32, sub: i32| {
        FieldValue::Object(Box::new(obj(vec![
            (
                "m_item",
                FieldValue::Object(Box::new(obj(vec![
                    ("m_linkInstOrHostId", FieldValue::I32(host)),
                    ("m_linkRef", FieldValue::I32(-1)),
                ]))),
            ),
            ("m_majorIndex", FieldValue::I32(0)),
            ("m_subIndex", FieldValue::I32(sub)),
        ])))
    };
    let pt = |x: f64, y: f64| FieldValue::Array(Box::new([FieldValue::F64(x), FieldValue::F64(y)]));
    let seg = |host: i32, sub: i32, a: [f64; 2], b: [f64; 2]| {
        FieldValue::Object(Box::new(obj(vec![
            ("m_key", key(host, sub)),
            (
                "m_info",
                FieldValue::Object(Box::new(obj(vec![(
                    "m_points",
                    FieldValue::Array(Box::new([pt(a[0], a[1]), pt(b[0], b[1])])),
                )]))),
            ),
        ])))
    };

    // Rectangle using one reversed side (`m_subIndex = -1` -> segment 0 reversed).
    let segs = vec![
        seg(10, 0, [0.0, 0.0], [10.0, 0.0]),
        seg(11, 0, [10.0, 0.0], [10.0, 5.0]),
        seg(12, 0, [0.0, 5.0], [10.0, 5.0]),
        seg(13, 0, [0.0, 5.0], [0.0, 0.0]),
    ];
    let circ = FieldValue::Object(Box::new(obj(vec![
        ("m_id", FieldValue::I32(1)),
        ("m_area", FieldValue::F64(50.0)),
        (
            "m_sides",
            FieldValue::Array(Box::new([key(10, 0), key(11, 0), key(12, -1), key(13, 0)])),
        ),
    ])));
    let graph = ObjectGraph::from_test_parts(
        vec![GraphObject {
            class_tag: 12,
            class_name: Arc::from("PlanTopology"),
            token: 0,
            fields: obj(vec![
                ("m_levelId", FieldValue::I32(10)),
                ("m_segments", FieldValue::Array(segs.into_boxed_slice())),
                ("m_circuits", FieldValue::Array(Box::new([circ]))),
            ]),
        }],
        Vec::new(),
    );

    let mut b = BuildingModel::default();
    super::spatial::handle_level_room_plan(
        &ElementSummary {
            id: 402,
            class_name: "LevelRoomPlan".to_owned(),
            level_id: Some(10),
            ..ElementSummary::default()
        },
        &graph,
        &mut b,
    );
    b.rooms.insert(
        401,
        RoomRecord {
            id: 401,
            kind: SpatialKind::Room,
            number: Some("101".to_owned()),
            name: Some("Studio".to_owned()),
            level_id: Some(10),
            upper_level_id: None,
            height_ft: Some(9.0),
            zone_id: None,
            circuit_id: Some(1),
            is_plenum: None,
            is_occupiable: None,
            bounded_by_link: false,
            bounding_elem_ids: Vec::new(),
        },
    );

    let model = make_base_model();
    let mut ir = make_ir_with_root();
    let mut ann = AnnotationBuilder::new();
    let mut losses = Vec::new();
    emit_ir(
        &b,
        &model,
        &std::collections::BTreeMap::new(),
        &mut ir,
        &mut ann,
        &mut losses,
    );

    let loop_attr = ir
        .model
        .attributes
        .iter()
        .find(|a| a.name == "rvt.spatial.boundary_loop_mm")
        .expect("rvt.spatial.boundary_loop_mm attribute");
    assert_eq!(loop_attr.values.len(), 4);
    let expected = [[0.0, 0.0], [3048.0, 0.0], [3048.0, 1524.0], [0.0, 1524.0]];
    for (val, exp) in loop_attr.values.iter().zip(expected.iter()) {
        match val {
            Some(AttributeValue::Vector(v)) => {
                assert_eq!(v.len(), 2);
                assert!((v[0].get() - exp[0]).abs() < 1e-6);
                assert!((v[1].get() - exp[1]).abs() < 1e-6);
            }
            other => panic!("expected 2D vector, got {other:?}"),
        }
    }
}
