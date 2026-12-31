// SPDX-License-Identifier: Apache-2.0
//! Unit tests for Revit placement, nesting, linking, coordinates, levels,
//! phases, design options, worksets, and the exactly-once occurrence tree.

use std::collections::BTreeMap;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::dialect::DocumentKind;
use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::metadata::{ExternalFileReference, TransmissionMetadata};
use crate::model::RvtModel;
use crate::space;

use super::visibility::{
    active_group_members, active_site_shared_pose, element_phase_status,
    fallback_level_for_elevation, relative_transform, resolve_design_options, room_phase_visible,
    validate_nesting, PhaseStatus,
};
use super::{
    emit_structure, ActiveGeoTracker, AssemblyRecord, AssemblyTypeRecord, BasePointRecord,
    DesignOptionSetRecord, FamilyInstanceRecord, FamilyMetaRecord, GeoLocationRecord,
    GeoSiteRecord, GroupRecord, GroupTypeRecord, LevelRecord, LinkInstanceRecord, LinkSymbolRecord,
    PhaseRecord, PlacementData, SketchPlaneRecord, StructureInputs, SymbolRecord,
};
use crate::release::streams::parse_partition_table;

fn decode_ctx() -> DecodeContext<'static> {
    let arena = Box::leak(Box::new(DecodeArena::new()));
    DecodeContext::new(arena, &DecodePolicy::default(), DecodeDemand::everything())
}

fn world_transforms(ir: &CadIr) -> BTreeMap<String, Vec<Transform>> {
    let defs: BTreeMap<&str, &ProductDefinition> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| (d.id.as_str(), d))
        .collect();
    let occs: BTreeMap<&str, &_> = ir
        .model
        .occurrences
        .iter()
        .map(|o| (o.id.as_str(), o))
        .collect();
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .expect("root def");

    let mut out: BTreeMap<String, Vec<Transform>> = BTreeMap::new();
    let mut stack: Vec<(&ProductDefinition, Transform)> = vec![(root, Transform::identity())];
    while let Some((def, acc)) = stack.pop() {
        for oid in &def.occurrences {
            let occ = occs[oid.as_str()];
            let local = occ.transform.unwrap_or_else(Transform::identity);
            let world = space::compose(acc, local).expect("compose world");
            if let Some(name) = &occ.name {
                out.entry(name.clone()).or_default().push(world);
            }
            if let Some(proto) = defs.get(occ.prototype.as_str()) {
                if !proto.occurrences.is_empty() {
                    stack.push((proto, world));
                }
            }
        }
    }
    out
}

fn approx_eq(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn link_transform_rotation_mirror_and_attached_nesting_place_once() {
    let mut placement = PlacementData::default();
    placement.link_symbols.insert(
        100,
        LinkSymbolRecord {
            id: 100,
            name: Some("wing-a.rvt".to_owned()),
            saved_path: Some("links/wing-a.rvt".to_owned()),
            is_relative: true,
            should_load_source: Some(true),
            ..LinkSymbolRecord::default()
        },
    );
    placement.link_symbols.insert(
        101,
        LinkSymbolRecord {
            id: 101,
            name: Some("wing-b.rvt".to_owned()),
            saved_path: Some("links/wing-b.rvt".to_owned()),
            is_attachment: true,
            should_load_source: Some(true),
            ..LinkSymbolRecord::default()
        },
    );
    placement.link_symbols.insert(
        102,
        LinkSymbolRecord {
            id: 102,
            name: Some("wing-unloaded.rvt".to_owned()),
            saved_path: Some("C:\\models\\wing-unloaded.rvt".to_owned()),
            should_load_source: Some(false),
            ..LinkSymbolRecord::default()
        },
    );

    // Rotated + translated holding link (30 deg CCW, origin (30, 5, 0) ft).
    let angle = core::f64::consts::FRAC_PI_6;
    let c = angle.cos();
    let s = angle.sin();
    let parent_xf = space::transform_from_rows_ft(
        [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
        [30.0, 5.0, 0.0],
    )
    .expect("parent xf");
    // Attached child link stores world transform (same rotation, origin (50, 15, 2) ft).
    let child_world = space::transform_from_rows_ft(
        [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
        [50.0, 15.0, 2.0],
    )
    .expect("child xf");
    // Mirrored link (`det = -1`).
    let mirror_xf = space::transform_from_rows_ft(
        [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [200.0, 0.0, 0.0],
    )
    .expect("mirror xf");

    placement.link_instances.insert(
        200,
        LinkInstanceRecord {
            id: 200,
            symbol_id: Some(100),
            instance_name: Some("1".to_owned()),
            transform_mm: Some(parent_xf),
            child_instance_ids: vec![201],
            ..LinkInstanceRecord::default()
        },
    );
    placement.link_instances.insert(
        201,
        LinkInstanceRecord {
            id: 201,
            symbol_id: Some(101),
            parent_instance_id: Some(200),
            transform_mm: Some(child_world),
            ..LinkInstanceRecord::default()
        },
    );
    placement.link_instances.insert(
        202,
        LinkInstanceRecord {
            id: 202,
            symbol_id: Some(102),
            instance_name: Some("2".to_owned()),
            transform_mm: Some(mirror_xf),
            ..LinkInstanceRecord::default()
        },
    );

    let tx = TransmissionMetadata {
        version: Some("5".to_owned()),
        is_transmitted: Some("false".to_owned()),
        references: vec![ExternalFileReference {
            element_id: Some("102".to_owned()),
            load_state: Some("Unloaded".to_owned()),
            ..ExternalFileReference::default()
        }],
        encoding_replaced: false,
    };

    let ctx = decode_ctx();
    let model = RvtModel::default();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit_structure(
        &ctx,
        &StructureInputs {
            kind: DocumentKind::Project,
            model: &model,
            placement: &placement,
            elem_geoms: &BTreeMap::new(),
            extra_placements: &[],
            transmission: Some(&tx),
        },
        &mut ir,
        &mut losses,
    )
    .expect("emit structure");

    // External definitions must remain empty.
    for def in &ir.model.product_definitions {
        if matches!(def.storage, Storage::External(_)) {
            assert!(def.bodies.is_empty());
            assert!(def.occurrences.is_empty());
        }
    }

    let worlds = world_transforms(&ir);
    // Child link placed exactly once with exact world transform (no double-transform!).
    let child_xfs = &worlds["wing-b.rvt:201"];
    assert_eq!(child_xfs.len(), 1);
    let p_child = child_xfs[0]
        .apply_point(Point3::new(0.0, 0.0, 0.0))
        .expect("finite child point");
    assert!(approx_eq(p_child.x, 50.0 * 304.8, 1.0e-6));
    assert!(approx_eq(p_child.y, 15.0 * 304.8, 1.0e-6));
    assert!(approx_eq(p_child.z, 2.0 * 304.8, 1.0e-6));

    // Mirrored link preserves negative determinant.
    let mirror_xfs = &worlds["wing-unloaded.rvt:2"];
    assert_eq!(mirror_xfs.len(), 1);
    assert!(space::is_mirrored(mirror_xfs[0]));

    crate::decode::sort_and_dedup_ir(&mut ir);
    let report = validate_neutral(&ir).expect("validate");
    assert!(
        report.findings.is_empty(),
        "findings: {:?}",
        report.findings
    );
}

#[test]
fn nested_shared_family_instances_compose_world_once_and_respect_groups_and_assemblies() {
    let mut placement = PlacementData::default();
    placement.levels.insert(
        10,
        LevelRecord {
            id: 10,
            name: Some("Level 1".to_owned()),
            elevation_ft: Some(0.0),
            is_building_story: Some(true),
            room_computation_offset_ft: None,
        },
    );
    placement.families.insert(
        20,
        FamilyMetaRecord {
            name: Some("Window".to_owned()),
            category_id: Some(-2_000_014),
        },
    );
    placement.symbols.insert(
        30,
        SymbolRecord {
            class_name: "FamilySymbol".to_owned(),
            name: Some("Fixed".to_owned()),
            family_id: Some(20),
            category_id: Some(-2_000_014),
            ..SymbolRecord::default()
        },
    );
    placement.symbols.insert(
        31,
        SymbolRecord {
            class_name: "FamilySymbol".to_owned(),
            name: Some("Trim".to_owned()),
            family_id: Some(20),
            category_id: Some(-2_000_014),
            ..SymbolRecord::default()
        },
    );

    let outer_xf = space::translation_ft([10.0, 20.0, 0.0]).expect("outer");
    let mid_xf = space::translation_ft([11.0, 20.0, 3.0]).expect("mid");
    let leaf_xf = space::translation_ft([11.5, 20.25, 4.0]).expect("leaf");

    placement.family_instances.insert(
        1000,
        FamilyInstanceRecord {
            id: 1000,
            master_symbol_id: Some(30),
            drawn_symbol_id: Some(30),
            transform_mm: Some(outer_xf),
            level_id: Some(10),
            sub_instance_ids: vec![1001],
            flipped_x: Some(true),
            flipped_y: Some(false),
            host_id: Some(500),
            ..FamilyInstanceRecord::default()
        },
    );
    placement.family_instances.insert(
        1001,
        FamilyInstanceRecord {
            id: 1001,
            master_symbol_id: Some(31),
            drawn_symbol_id: Some(31),
            transform_mm: Some(mid_xf),
            level_id: Some(10),
            super_instance_id: Some(1000),
            sub_instance_ids: vec![1002],
            flags: FamilyInstanceRecord::FLAG_HAS_OWN_GEOMETRY,
            ..FamilyInstanceRecord::default()
        },
    );
    placement.family_instances.insert(
        1002,
        FamilyInstanceRecord {
            id: 1002,
            master_symbol_id: Some(31),
            drawn_symbol_id: Some(31),
            transform_mm: Some(leaf_xf),
            level_id: Some(10),
            super_instance_id: Some(1001),
            ..FamilyInstanceRecord::default()
        },
    );
    placement.sketch_planes.insert(
        500,
        SketchPlaneRecord {
            face_host_elem_id: Some(400),
            datum_plane_id: Some(10),
        },
    );

    // Group with one active member (1000) and one excluded member (2000).
    placement.group_types.insert(
        600,
        GroupTypeRecord {
            name: Some("Unit A".to_owned()),
            is_model_group: true,
            ..GroupTypeRecord::default()
        },
    );
    placement.groups.insert(
        601,
        GroupRecord {
            type_id: Some(600),
            members: vec![(1000, Some(0)), (2000, Some(1))],
            excluded_indices: [1].into_iter().collect(),
            level_id: Some(10),
            ..GroupRecord::default()
        },
    );
    placement.family_instances.insert(
        2000,
        FamilyInstanceRecord {
            id: 2000,
            master_symbol_id: Some(30),
            drawn_symbol_id: Some(30),
            transform_mm: Some(space::translation_ft([0.0, 0.0, 0.0]).expect("origin")),
            level_id: Some(10),
            ..FamilyInstanceRecord::default()
        },
    );

    // Assembly containing element 3000.
    placement.assembly_types.insert(
        700,
        AssemblyTypeRecord {
            name: Some("Frame 1".to_owned()),
        },
    );
    placement.assembly_type_of_instance.insert(701, 700);
    placement.assemblies.insert(
        701,
        AssemblyRecord {
            naming_category_id: Some(-2_001_330),
            member_ids: vec![3000],
            level_id: Some(10),
            ..AssemblyRecord::default()
        },
    );
    placement.family_instances.insert(
        3000,
        FamilyInstanceRecord {
            id: 3000,
            master_symbol_id: Some(30),
            drawn_symbol_id: Some(30),
            transform_mm: Some(space::translation_ft([5.0, 0.0, 0.0]).expect("asm mem")),
            level_id: Some(10),
            ..FamilyInstanceRecord::default()
        },
    );

    let ctx = decode_ctx();
    let model = RvtModel::default();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit_structure(
        &ctx,
        &StructureInputs {
            kind: DocumentKind::Project,
            model: &model,
            placement: &placement,
            elem_geoms: &BTreeMap::new(),
            extra_placements: &[],
            transmission: None,
        },
        &mut ir,
        &mut losses,
    )
    .expect("emit structure");

    let worlds = world_transforms(&ir);
    // 3-level nested shared family leaf placed ONCE at exact world coordinates.
    let leaf_xfs = &worlds["Window:Trim:1002"];
    assert_eq!(leaf_xfs.len(), 1);
    let p_leaf = leaf_xfs[0]
        .apply_point(Point3::new(0.0, 0.0, 0.0))
        .expect("finite leaf point");
    assert!(approx_eq(p_leaf.x, 11.5 * 304.8, 1.0e-6));
    assert!(approx_eq(p_leaf.y, 20.25 * 304.8, 1.0e-6));
    assert!(approx_eq(p_leaf.z, 4.0 * 304.8, 1.0e-6));

    // Mid instance has CopyGeomToInstGStep -> own ProductDefinition AND world
    // identity placement (saved solid is already in world coordinates).
    let mid_xfs = &worlds["Window:Trim:1001"];
    assert_eq!(mid_xfs.len(), 1);
    let p_mid = mid_xfs[0]
        .apply_point(Point3::new(0.0, 0.0, 0.0))
        .expect("finite mid point");
    assert!(approx_eq(p_mid.x, 0.0, 1.0e-6));
    assert!(approx_eq(p_mid.y, 0.0, 1.0e-6));
    assert!(approx_eq(p_mid.z, 0.0, 1.0e-6));

    // Group name carries " (members excluded)" suffix.
    assert!(worlds.contains_key("Model Group:Unit A:601 (members excluded)"));
    assert_eq!(worlds["Window:Fixed:1000"].len(), 1);
    assert_eq!(worlds["Window:Fixed:3000"].len(), 1);
    assert!(worlds.contains_key("Structural Columns Assembly:Frame 1:701"));

    // Mid instance has CopyGeomToInstGStep -> own ProductDefinition (not shared type).
    let own_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("Window:Trim:1001"));
    assert!(own_def.is_some());

    crate::decode::sort_and_dedup_ir(&mut ir);
    let report = validate_neutral(&ir).expect("validate");
    assert!(
        report.findings.is_empty(),
        "findings: {:?}",
        report.findings
    );
}

#[test]
fn phases_design_options_site_and_visibility_work_as_specified() {
    let mut placement = PlacementData {
        project_phase_order: vec![1, 2],
        ..PlacementData::default()
    };
    placement.phases.insert(
        1,
        PhaseRecord {
            name: Some("Existing".to_owned()),
        },
    );
    placement.phases.insert(
        2,
        PhaseRecord {
            name: Some("New Construction".to_owned()),
        },
    );
    assert_eq!(
        element_phase_status(&[1, 2], Some(1), Some(2)),
        Some(PhaseStatus::Demolished)
    );
    assert_eq!(
        element_phase_status(&[1, 2], Some(1), None),
        Some(PhaseStatus::Existing)
    );
    assert_eq!(
        element_phase_status(&[1, 2], Some(2), None),
        Some(PhaseStatus::New)
    );
    assert!(!room_phase_visible(&[1, 2], Some(1)));
    assert!(room_phase_visible(&[1, 2], Some(2)));
    assert!(room_phase_visible(&[1, 2], None));

    // Design option sets: one resolved, one unresolved.
    placement.design_option_sets.insert(
        50,
        DesignOptionSetRecord {
            id: 50,
            name: Some("Facade".to_owned()),
            option_ids: vec![51, 52],
            main_option_id: Some(52),
        },
    );
    placement.design_option_sets.insert(
        60,
        DesignOptionSetRecord {
            id: 60,
            name: Some("Unresolved".to_owned()),
            option_ids: vec![61, 62],
            main_option_id: None,
        },
    );
    let resolved = resolve_design_options(&placement.design_option_sets);
    assert!(resolved.primary_options.contains(&52));
    assert!(resolved.non_primary_options.contains(&51));
    assert_eq!(resolved.unresolved_sets, vec![60]);

    // Active site transform and base points.
    placement.active_geo_count = 1;
    placement.active_geo = Some(ActiveGeoTracker {
        active_location_id: Some(80),
    });
    placement.geo_locations.insert(
        80,
        GeoLocationRecord {
            name: Some("Site A".to_owned()),
            site_id: Some(90),
            shared_to_internal_rows: Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
            shared_to_internal_origin_ft: Some([-10.0, 20.0, -3.0]),
        },
    );
    placement.geo_sites.insert(
        90,
        GeoSiteRecord {
            latitude_rad: Some(0.7),
            longitude_rad: Some(-1.2),
            elevation_ft: Some(100.0),
            ..GeoSiteRecord::default()
        },
    );
    placement.base_points.insert(
        91,
        BasePointRecord {
            location_type: Some(0),
            position_ft: Some([1.0, 2.0, 3.0]),
            clipped_to_shared: Some(true),
        },
    );
    placement.true_north_angle_rad = Some(0.25);

    let (pos, turn) = active_site_shared_pose(
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [-10.0, 20.0, -3.0],
    )
    .expect("site pose");
    assert_eq!(pos, [10.0, -20.0, 3.0]);
    assert!(approx_eq(turn, 0.0, 1.0e-12));

    // Demolished + secondary-option elements are retained with visible = Some(false).
    placement.levels.insert(
        10,
        LevelRecord {
            id: 10,
            name: Some("Ground".to_owned()),
            elevation_ft: Some(0.0),
            is_building_story: Some(true),
            room_computation_offset_ft: None,
        },
    );
    placement.symbols.insert(
        30,
        SymbolRecord {
            class_name: "FamilySymbol".to_owned(),
            name: Some("Chair".to_owned()),
            ..SymbolRecord::default()
        },
    );
    placement.family_instances.insert(
        100,
        FamilyInstanceRecord {
            id: 100,
            master_symbol_id: Some(30),
            drawn_symbol_id: Some(30),
            transform_mm: Some(Transform::identity()),
            created_phase_id: Some(1),
            demolished_phase_id: Some(2),
            ..FamilyInstanceRecord::default()
        },
    );
    placement.family_instances.insert(
        101,
        FamilyInstanceRecord {
            id: 101,
            master_symbol_id: Some(30),
            drawn_symbol_id: Some(30),
            transform_mm: Some(Transform::identity()),
            design_option_id: Some(51),
            ..FamilyInstanceRecord::default()
        },
    );
    placement.family_instances.insert(
        102,
        FamilyInstanceRecord {
            id: 102,
            master_symbol_id: Some(30),
            drawn_symbol_id: Some(30),
            transform_mm: Some(Transform::identity()),
            design_option_id: Some(61),
            ..FamilyInstanceRecord::default()
        },
    );

    let ctx = decode_ctx();
    let model = RvtModel::default();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit_structure(
        &ctx,
        &StructureInputs {
            kind: DocumentKind::Project,
            model: &model,
            placement: &placement,
            elem_geoms: &BTreeMap::new(),
            extra_placements: &[],
            transmission: None,
        },
        &mut ir,
        &mut losses,
    )
    .expect("emit structure");

    let vis_of = |name: &str| {
        ir.model
            .occurrences
            .iter()
            .find(|o| o.name.as_deref() == Some(name))
            .expect(name)
            .visible
    };
    assert_eq!(vis_of("Chair:100"), Some(false));
    assert_eq!(vis_of("Chair:101"), Some(false));
    assert_eq!(vis_of("Chair:102"), None);
    assert!(losses
        .iter()
        .any(|n| RvtLossCode::DesignOptionUnresolved.matches(n)));
    crate::decode::sort_and_dedup_ir(&mut ir);
    let report = validate_neutral(&ir).expect("validate");
    assert!(
        report.findings.is_empty(),
        "findings: {:?}",
        report.findings
    );
}

#[test]
fn cycle_guard_relative_transform_fallback_level_and_partition_table() {
    let mut links = BTreeMap::new();
    links.insert(1, 2);
    links.insert(2, 1);
    let (accepted, cycles) = validate_nesting(&links);
    assert!(accepted.is_empty());
    assert_eq!(cycles, vec![1, 2]);

    let p = space::translation_ft([10.0, 0.0, 0.0]).expect("p");
    let c = space::translation_ft([15.0, 5.0, 0.0]).expect("c");
    let rel = relative_transform(p, c).expect("rel");
    let pt = rel
        .apply_point(Point3::new(0.0, 0.0, 0.0))
        .expect("finite rel point");
    assert!(approx_eq(pt.x, 5.0 * 304.8, 1.0e-6));
    assert!(approx_eq(pt.y, 5.0 * 304.8, 1.0e-6));

    let mut levels = BTreeMap::new();
    levels.insert(
        1,
        LevelRecord {
            id: 1,
            name: Some("L1".to_owned()),
            elevation_ft: Some(0.0),
            is_building_story: Some(true),
            room_computation_offset_ft: None,
        },
    );
    levels.insert(
        2,
        LevelRecord {
            id: 2,
            name: Some("L2".to_owned()),
            elevation_ft: Some(10.0),
            is_building_story: Some(true),
            room_computation_offset_ft: None,
        },
    );
    levels.insert(
        3,
        LevelRecord {
            id: 3,
            name: Some("Datum".to_owned()),
            elevation_ft: Some(5.0),
            is_building_story: Some(false),
            room_computation_offset_ft: None,
        },
    );
    assert_eq!(fallback_level_for_elevation(&levels, 9.7), Some(2));
    assert_eq!(fallback_level_for_elevation(&levels, 5.0), Some(1));
    assert_eq!(fallback_level_for_elevation(&levels, -5.0), Some(1));

    // Synthetic 2-entry PartitionTable payload.
    let mut buf = Vec::new();
    buf.extend_from_slice(&0x0001_0c40_u32.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&2_u32.to_le_bytes());
    for (id, name) in [(0_u32, "Workset1"), (1_u32, "Shared")] {
        buf.extend_from_slice(&[0x11; 16]);
        buf.extend_from_slice(&id.to_le_bytes());
        buf.extend_from_slice(&[0_u8; 16]);
        buf.push(0);
        let units: Vec<u16> = name.encode_utf16().collect();
        buf.extend_from_slice(&u32::try_from(units.len()).unwrap_or(0).to_le_bytes());
        for u in units {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf.extend_from_slice(&[0_u8; 20]);
    }
    let pt = parse_partition_table(&buf).expect("parse partition table");
    assert_eq!(pt.entries.len(), 2);
    assert_eq!(pt.entries[0].name, "Workset1");
    assert_eq!(pt.entries[0].id, 0);
    assert_eq!(pt.entries[1].name, "Shared");
    assert_eq!(pt.entries[1].id, 1);

    // Group exclusion filtering uses m_index.
    let group = GroupRecord {
        members: vec![(10, Some(0)), (11, Some(3)), (12, Some(5))],
        excluded_indices: [3].into_iter().collect(),
        ..GroupRecord::default()
    };
    assert_eq!(active_group_members(&group), vec![10, 12]);
}

#[test]
fn group_level_alias_and_curtain_symbol_master_name_resolve() {
    let mut placement = PlacementData::default();
    placement.levels.insert(
        10,
        LevelRecord {
            id: 10,
            name: Some("Level 1".to_owned()),
            elevation_ft: Some(0.0),
            is_building_story: Some(true),
            room_computation_offset_ft: None,
        },
    );
    placement.level_aliases.insert(
        99,
        super::LevelAliasRecord {
            name: Some("Level 1".to_owned()),
            elevation_ft: Some(0.0),
        },
    );
    placement.families.insert(
        20,
        FamilyMetaRecord {
            name: Some("System Panel".to_owned()),
            category_id: Some(-2_000_170),
        },
    );
    placement.symbols.insert(
        30,
        SymbolRecord {
            class_name: "SysPanelFamSym".to_owned(),
            name: Some("Glazed".to_owned()),
            family_id: Some(20),
            category_id: Some(-2_000_170),
            ..SymbolRecord::default()
        },
    );
    // Per-instance curtain symbol has empty name and delegates via master_id.
    placement.symbols.insert(
        31,
        SymbolRecord {
            class_name: "SysPanelFamSym".to_owned(),
            name: None,
            family_id: Some(20),
            master_id: Some(30),
            ..SymbolRecord::default()
        },
    );
    placement.group_types.insert(
        50,
        GroupTypeRecord {
            name: Some("Facade Unit".to_owned()),
            is_model_group: true,
            ..GroupTypeRecord::default()
        },
    );
    placement.groups.insert(
        51,
        GroupRecord {
            type_id: Some(50),
            members: vec![(100, Some(0))],
            level_id: Some(99),
            ..GroupRecord::default()
        },
    );
    placement.family_instances.insert(
        100,
        FamilyInstanceRecord {
            id: 100,
            master_symbol_id: Some(31),
            drawn_symbol_id: Some(31),
            transform_mm: Some(Transform::identity()),
            unplaced_owner_id: Some(50),
            ..FamilyInstanceRecord::default()
        },
    );

    let ctx = decode_ctx();
    let model = RvtModel::default();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit_structure(
        &ctx,
        &StructureInputs {
            kind: DocumentKind::Project,
            model: &model,
            placement: &placement,
            elem_geoms: &BTreeMap::new(),
            extra_placements: &[],
            transmission: None,
        },
        &mut ir,
        &mut losses,
    )
    .expect("emit structure");

    // Panel inherits "Glazed" from master symbol 30.
    assert!(ir
        .model
        .occurrences
        .iter()
        .any(|o| o.name.as_deref() == Some("System Panel:Glazed:100")));
    // Group referencing alias level 99 is attached under standalone "Level 1" storey.
    let level1_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("Level 1"))
        .expect("Level 1 storey");
    let groups_cat_occ = level1_def
        .occurrences
        .iter()
        .find_map(|oid| {
            ir.model
                .occurrences
                .iter()
                .find(|o| o.id == *oid && o.name.as_deref() == Some("Model Groups"))
        })
        .expect("Model Groups under Level 1");
    let groups_cat_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.id == groups_cat_occ.prototype)
        .expect("groups cat def");
    assert_eq!(groups_cat_def.occurrences.len(), 1);

    crate::decode::sort_and_dedup_ir(&mut ir);
    let report = validate_neutral(&ir).expect("validate");
    assert!(
        report.findings.is_empty(),
        "findings: {:?}",
        report.findings
    );
}

#[test]
fn uncut_family_instance_prefers_drawn_symbol_over_master() {
    let mut placement = PlacementData::default();
    placement.symbols.insert(
        30,
        SymbolRecord {
            class_name: "FamilySymbol".to_owned(),
            name: Some("Master Type".to_owned()),
            family_id: Some(20),
            category_id: Some(-2_000_080),
            ..SymbolRecord::default()
        },
    );
    placement.symbols.insert(
        32,
        SymbolRecord {
            class_name: "FamilySymbol".to_owned(),
            name: Some("Drawn Variant".to_owned()),
            family_id: Some(20),
            master_id: Some(30),
            category_id: Some(-2_000_080),
            ..SymbolRecord::default()
        },
    );
    placement.family_instances.insert(
        200,
        FamilyInstanceRecord {
            id: 200,
            master_symbol_id: Some(30),
            drawn_symbol_id: Some(32),
            transform_mm: Some(Transform::identity()),
            ..FamilyInstanceRecord::default()
        },
    );
    // Unresolved drawn_symbol_id falls back to master_symbol_id.
    placement.family_instances.insert(
        201,
        FamilyInstanceRecord {
            id: 201,
            master_symbol_id: Some(30),
            drawn_symbol_id: Some(999),
            transform_mm: Some(Transform::identity()),
            ..FamilyInstanceRecord::default()
        },
    );

    let ctx = decode_ctx();
    let model = RvtModel::default();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    emit_structure(
        &ctx,
        &StructureInputs {
            kind: DocumentKind::Project,
            model: &model,
            placement: &placement,
            elem_geoms: &BTreeMap::new(),
            extra_placements: &[],
            transmission: None,
        },
        &mut ir,
        &mut losses,
    )
    .expect("emit structure");

    let occ_200 = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.id == ids::occurrence_id(DocKey::Main, 200, 0))
        .expect("occ 200");
    assert_eq!(
        occ_200.prototype,
        ids::family_type_definition_id(DocKey::Main, 32)
    );
    let occ_201 = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.id == ids::occurrence_id(DocKey::Main, 201, 0))
        .expect("occ 201");
    assert_eq!(
        occ_201.prototype,
        ids::family_type_definition_id(DocKey::Main, 30)
    );

    crate::decode::sort_and_dedup_ir(&mut ir);
    let report = validate_neutral(&ir).expect("validate");
    assert!(
        report.findings.is_empty(),
        "findings: {:?}",
        report.findings
    );
}
