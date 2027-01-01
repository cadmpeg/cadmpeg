// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::entity::{entry_payload, FeatureEntityTable, FeatureEntityTableEntry};
use crate::surface::SurfaceKind;
use crate::test_support::{build_prt, curve_topology_row, empty_container_scan, surface_row};

const LOOPS: &[u8] = b"\xe3\x07\xf6\xf8\x02\xf7\x20\xfb\xe3\xf7\x21\
    \x14\x80\xb4\x05Area\0\x14\x14\x00\xf8\x01\x15\xe3\
    \x15\x3e\x05Area\0\x15\x15\x08\xe3";

fn part(scan: &mut ContainerScan) {
    scan.surfaces.rows.extend([
        surface_row(20, SurfaceKind::Plane, 5, 0),
        surface_row(31, SurfaceKind::Plane, 7, 0),
    ]);
    let entry = FeatureEntityTableEntry {
        entity_id: 31,
        payload: entry_payload(214, None, Some(20), Some(0)),
        prefixed: false,
        offset: 0,
        end_offset: 0,
    };
    scan.features.entity_tables.push(FeatureEntityTable::new(
        7,
        29,
        vec![entry],
        &std::collections::BTreeSet::from([31]),
        0,
    ));
}

#[test]
fn designated_area_reads_face_and_sketch_loops_from_mdlrefinfo() {
    let mut scan =
        crate::container::scan_bytes_ok(build_prt("test", &[("MdlRefInfo", LOOPS.to_vec())]));
    part(&mut scan);
    let expected = ClassStep::DesignatedArea {
        face: surface_operand(20),
        made: vec![31],
        loops: Some(SketchLoops {
            feature: 5,
            loops: vec![20],
            curves: vec![21],
        }),
    };
    assert!(expected.losses().is_empty());
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            1242
        ),
        Some(Operation::ClassStep(expected))
    );
    scan.curves
        .topology_rows
        .push(curve_topology_row(40, 7, [31, 20]));
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            1242
        ),
        None
    );
}

#[test]
fn designated_area_reports_unread_loops_on_that_path_only() {
    let mut scan = empty_container_scan();
    part(&mut scan);
    let Some(Operation::ClassStep(step)) = operation(
        &scan,
        &CadIr::empty(),
        &SourceUnitCarriers::default(),
        7,
        1242,
    ) else {
        panic!("area");
    };
    assert_eq!(
        step.losses(),
        [CreoLossCode::FeatureClassOperandsUnresolved]
    );
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            949
        ),
        None
    );
}

#[test]
fn sketch_loop_entries_refuse_mixed_owners_duplicates_and_attributes() {
    let entries = lists::entries(LOOPS, 7);
    let expected = SketchLoops {
        feature: 5,
        loops: vec![20],
        curves: vec![21],
    };
    assert_eq!(lists::sketch_loops(&entries), Some(expected));
    assert!(lists::entries(LOOPS, 5).is_empty());
    let truncated = LOOPS.get(..LOOPS.len().saturating_sub(3)).expect("prefix");
    assert_eq!(lists::sketch_loops(&lists::entries(truncated, 7)), None);
    for (feature, attribute) in [(6, 8), (5, 0)] {
        let mut changed = entries.clone();
        let last = changed.last_mut().expect("curve");
        last.feature = feature;
        last.attribute = attribute;
        assert_eq!(lists::sketch_loops(&changed), None);
    }
    let mut repeated = entries.clone();
    repeated.extend(entries);
    assert_eq!(lists::sketch_loops(&repeated), None);
}

#[test]
fn divide_surface_reads_the_related_face_and_refuses_two_sources() {
    let mut scan = empty_container_scan();
    part(&mut scan);
    scan.curves
        .topology_rows
        .push(curve_topology_row(40, 7, [20, 31]));
    let Some(Operation::ClassStep(step)) = operation(
        &scan,
        &CadIr::empty(),
        &SourceUnitCarriers::default(),
        7,
        962,
    ) else {
        panic!("divide");
    };
    assert_eq!(
        step,
        ClassStep::DivideSurface {
            face: surface_operand(20),
            made: vec![31],
            sketch: None,
            both_kept: true
        }
    );
    assert_eq!(
        step.losses(),
        [CreoLossCode::FeatureClassOperandsUnresolved]
    );
    let duplicate = scan.features.entity_tables.first().expect("table").clone();
    scan.features.entity_tables.push(duplicate);
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            962
        ),
        None
    );
}

#[test]
fn separate_region_keeps_its_face_with_an_unread_boundary() {
    let mut scan = empty_container_scan();
    part(&mut scan);
    let Some(Operation::ClassStep(step)) = operation(
        &scan,
        &CadIr::empty(),
        &SourceUnitCarriers::default(),
        7,
        1266,
    ) else {
        panic!("region");
    };
    assert_eq!(
        step,
        ClassStep::SeparateRegion {
            face: surface_operand(20),
            made: vec![31]
        }
    );
    assert_eq!(
        step.losses(),
        [CreoLossCode::FeatureClassOperandsUnresolved]
    );
    scan.surfaces.rows.clear();
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            1266
        ),
        None
    );
}

#[test]
fn annotation_class_requires_no_geometry() {
    let mut scan = empty_container_scan();
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            1234
        ),
        Some(Operation::TreeNode(TreeNode::Annotations))
    );
    part(&mut scan);
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            1234
        ),
        None
    );
}

#[test]
fn rib_class_requires_owned_surfaces_and_reports_unread_sizes() {
    let mut scan = empty_container_scan();
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            920
        ),
        None
    );
    part(&mut scan);
    let Some(Operation::ClassStep(step)) = operation(
        &scan,
        &CadIr::empty(),
        &SourceUnitCarriers::default(),
        7,
        920,
    ) else {
        panic!("rib");
    };
    assert_eq!(
        step,
        ClassStep::ProfileRib {
            profile: Profile::Unread
        }
    );
    assert_eq!(
        step.losses(),
        [CreoLossCode::FeatureClassOperandsUnresolved]
    );
}

#[test]
fn import_class_retains_only_wholly_owned_bodies() {
    use cadmpeg_ir::ids::{FaceId, RegionId, ShellId, SurfaceId};
    use cadmpeg_ir::topology::{Face, FaceLoops, Region, Sense, Shell};
    let mut scan = empty_container_scan();
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            932
        ),
        None
    );
    part(&mut scan);
    let mut ir = CadIr::empty();
    let shell = ShellId::mint("creo:visibgeom:shell#1").expect("id");
    let region = RegionId::mint("creo:visibgeom:region#1").expect("id");
    let body = BodyId::mint("creo:visibgeom:body#1").expect("id");
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    ir.geometry
        .regions
        .push(Region::new(region, body.clone(), vec![shell.clone()]));
    ir.geometry.faces.push(Face::new(
        FaceId::mint("creo:visibgeom:face#31").expect("id"),
        shell.clone(),
        SurfaceId::mint("creo:visibgeom:surface#31").expect("id"),
        Sense::Forward,
        FaceLoops::Unspecified { loops: Vec::new() },
    ));
    assert_eq!(owned_bodies(&scan, &ir, 7), vec![body]);
    ir.geometry.faces.push(Face::new(
        FaceId::mint("creo:visibgeom:face#20").expect("id"),
        shell,
        SurfaceId::mint("creo:visibgeom:surface#20").expect("id"),
        Sense::Forward,
        FaceLoops::Unspecified { loops: Vec::new() },
    ));
    assert!(owned_bodies(&scan, &ir, 7).is_empty());
}

#[test]
fn dividing_tool_assumption_is_charged_only_for_a_read_sketch() {
    let sketch = SketchId::mint("creo:model:sketch#2").expect("id");
    for (sketch, expected) in [
        (None, vec![CreoLossCode::FeatureClassOperandsUnresolved]),
        (Some(sketch), vec![CreoLossCode::FeatureDivideToolInferred]),
    ] {
        assert_eq!(
            ClassStep::DivideSurface {
                face: surface_operand(20),
                made: vec![31],
                sketch,
                both_kept: true
            }
            .losses(),
            expected
        );
    }
}

const SIZES: &[u8] = b"\xe3\x07\x03\xe1\x00\xf8\x04\xf7\x16\xfb\xe3\xf7\x17\
    MAJOR_DIAMETER\0\x27\x88\x00\xe3\x32\x2f\x08\x00\xe3\
    MINOR_DIAMETER\0\x27\x88\x00\xe3\x32\x2f\x04\x00\xe3\
    PITCH\0\x27\x88\x00\xe3\x32\x0e\xe3\
    METRIC\0\x27\x88\x00\xe3\x35\x01\xe3";

#[test]
fn thread_reads_metric_symbol_values_and_refuses_nonmetric_units() {
    use crate::feature::operations::symbols::{parameters, Value};
    use cadmpeg_ir::scalar::PositiveLength;
    assert_eq!(
        parameters(SIZES, 7),
        Some(vec![
            ("MAJOR_DIAMETER".to_owned(), Value::Real(3.0)),
            ("MINOR_DIAMETER".to_owned(), Value::Real(2.5)),
            ("PITCH".to_owned(), Value::Real(0.5)),
            ("METRIC".to_owned(), Value::Logical(true)),
        ])
    );
    assert_eq!(parameters(SIZES, 5), None);
    let mut duplicate = SIZES.to_vec();
    duplicate.extend_from_slice(SIZES);
    assert_eq!(parameters(&duplicate, 7), None);
    let mut scan =
        crate::container::scan_bytes_ok(build_prt("test", &[("LargeText", SIZES.to_vec())]));
    scan.framing.principal_unit = Some(crate::legacy::PrincipalUnitSystem::MillimeterNewtonSecond);
    assert_eq!(
        thread_sizes(&scan, 7),
        [
            PositiveLength::new(3.0),
            PositiveLength::new(2.5),
            PositiveLength::new(0.5)
        ]
    );
    scan.framing.principal_unit = Some(crate::legacy::PrincipalUnitSystem::InchPoundMassSecond);
    assert_eq!(thread_sizes(&scan, 7), [None; 3]);
    for length in 0..SIZES.len().saturating_sub(1) {
        assert_eq!(parameters(SIZES.get(..length).expect("prefix"), 7), None);
    }
}

#[test]
fn cosmetic_thread_requires_a_cosmetic_cylinder_and_infers_only_two_face_roles() {
    const FACES: &[u8] = b"\xe3\x07\xf6\xf8\x02\xf7\x20\xfb\xe3\xf7\x21\
        \x14\x05\x05Plane\0\x14\x14\x00\xf8\x01\x14\xe3\
        \x15\x05\x05Cylinder\0\x15\x15\x00\xf8\x01\x15\xe3";
    let mut scan =
        crate::container::scan_bytes_ok(build_prt("test", &[("MdlRefInfo", FACES.to_vec())]));
    part(&mut scan);
    scan.surfaces
        .rows
        .push(surface_row(21, SurfaceKind::Cylinder, 5, 0));
    let own = scan
        .surfaces
        .rows
        .iter_mut()
        .find(|row| row.id == 31)
        .expect("own");
    own.kind = SurfaceKind::Cylinder;
    own.boundary_type = crate::surface::BoundaryType::Code01;
    let Some(Operation::ClassStep(step)) = operation(
        &scan,
        &CadIr::empty(),
        &SourceUnitCarriers::default(),
        7,
        1070,
    ) else {
        panic!("thread");
    };
    assert!(
        matches!(&step, ClassStep::CosmeticThread { faces: Some((cylinder, plane)), .. } if *cylinder == surface_operand(21) && *plane == surface_operand(20))
    );
    assert_eq!(
        step.losses(),
        [
            CreoLossCode::FeatureClassOperandsUnresolved,
            CreoLossCode::FeatureThreadFacesInferred
        ]
    );
    scan.surfaces.rows.retain(|row| row.id != 21);
    assert_eq!(thread_faces(&scan, 7), None);
    assert_eq!(
        ClassStep::CosmeticThread {
            faces: None,
            major: None,
            minor: None,
            pitch: None
        }
        .losses(),
        [CreoLossCode::FeatureClassOperandsUnresolved]
    );
    scan.surfaces
        .rows
        .iter_mut()
        .find(|row| row.id == 31)
        .expect("own")
        .boundary_type = crate::surface::BoundaryType::Code00;
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            1070
        ),
        None
    );
}

#[test]
fn nameless_designated_area_is_admitted_by_its_feature_list_owner() {
    const ROW: &[u8] = b"\x07\x90\x00\x00\xe6\xe3\xf6\x84\xda\xe1\x00\xe3";
    let scan = crate::container::scan_bytes_ok(build_prt(
        "test",
        &[("AllFeatur", ROW.to_vec()), ("MdlRefInfo", LOOPS.to_vec())],
    ));
    assert!(scan.features.rows.iter().any(|row| row.feature_id == 7
        && row.root_schema_class == Some(crate::feature::schema::SchemaClass::from(1242))));
    let operation = crate::decode::tests::service_schema_operation(
        &scan,
        &CadIr::empty(),
        7,
        Some(crate::feature::schema::SchemaClass::from(1242)),
        "Native Feature",
    );
    assert!(matches!(
        operation,
        Operation::ClassStep(ClassStep::DesignatedArea { loops: Some(_), .. })
    ));
    let refused =
        crate::container::scan_bytes_ok(build_prt("test", &[("AllFeatur", ROW.to_vec())]));
    assert!(!refused.features.rows.iter().any(|row| row.feature_id == 7));
}

#[test]
fn dividing_sketch_uses_the_existing_unique_feature_section_join() {
    const CHAIN: &[u8] = b"\xe3\x07\xf6\xf8\x01\xf7\x20\xfb\xe3\xf7\x21\
        \x05\x03\x05Path\0\x05\x05\x00\xf8\x02\x0b\x0c\xe3";
    let mut scan =
        crate::container::scan_bytes_ok(build_prt("test", &[("MdlRefInfo", CHAIN.to_vec())]));
    let definition = crate::test_support::blank_definition(40, Some(5));
    scan.features.definitions.push(definition);
    let definition = scan.features.definitions.first().expect("definition");
    let sketch = crate::decode::sketch_ids::model_sketch_id_with_counts(
        &crate::decode::sketch_ids::definition_id_counts(&scan),
        definition,
    )
    .expect("sketch");
    let section =
        crate::decode::section::test_support::section(&sketch, Vec::new(), vec![Vec::new()]);
    let carriers = crate::decode::section::test_support::carriers(section);
    let refs = references(&scan, 7);
    assert_eq!(dividing_sketch(&scan, &carriers, &refs), Some(sketch));
    assert_eq!(
        dividing_sketch(&scan, &SourceUnitCarriers::default(), &refs),
        None
    );
    let duplicate = scan
        .features
        .definitions
        .first()
        .expect("definition")
        .clone();
    scan.features.definitions.push(duplicate);
    let refs = references(&scan, 7);
    assert_eq!(dividing_sketch(&scan, &carriers, &refs), None);
}

#[test]
fn packed_designated_area_identifiers_stay_in_their_list_and_row_lanes() {
    const LIST: &[u8] = b"\xe3\xc0\x40\x10\xf6\xf8\x02\xf7\x20\xfb\xe3\xf7\x21\
        \xc0\x40\x11\x80\xb4\xc0\x40\x12\x41\x72\x65\x61\x00\xc0\x40\x11\xc0\x40\x11\x00\xe3\
        \xc0\x40\x13\x3e\xc0\x40\x12\x41\x72\x65\x61\x00\xc0\x40\x13\xc0\x40\x13\x08\xe3";
    const ROW: &[u8] = b"\xc0\x40\x10\x90\x00\x00\xe6\xe3\xf6\x84\xda\xe1\x00\xe3";
    let refs = lists::entries(LIST, 0x4010);
    assert_eq!(
        lists::sketch_loops(&refs),
        Some(SketchLoops {
            feature: 0x4012,
            loops: vec![0x4011],
            curves: vec![0x4013]
        })
    );
    let scan = crate::container::scan_bytes_ok(build_prt(
        "test",
        &[("AllFeatur", ROW.to_vec()), ("MdlRefInfo", LIST.to_vec())],
    ));
    assert!(scan
        .features
        .rows
        .iter()
        .any(|row| row.feature_id == 0x4010));
    let mut invalid = LIST.to_vec();
    *invalid.get_mut(2).expect("high identity byte") = 0;
    assert!(lists::entries(&invalid, 0x10).is_empty());
}

#[test]
fn surface_relation_requires_one_entry_before_resolving_its_source() {
    let mut scan = empty_container_scan();
    part(&mut scan);
    assert_eq!(face_part(&scan, 7), Some((20, 31)));
    let table = scan.features.entity_tables.first().expect("table").clone();
    let mut extra = table;
    extra.entries.first_mut().expect("entry").payload = entry_payload(214, None, Some(99), Some(0));
    scan.features.entity_tables.push(extra);
    assert_eq!(face_part(&scan, 7), None);
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            962
        ),
        None
    );
}

#[test]
fn sketch_loop_list_requires_the_declared_entry_count() {
    assert!(lists::sketch_loops(&lists::entries(LOOPS, 7)).is_some());
    let mut incomplete = LOOPS.to_vec();
    *incomplete.get_mut(4).expect("count") = 3;
    assert!(lists::entries(&incomplete, 7).is_empty());
    assert_eq!(lists::sketch_loops(&lists::entries(&incomplete, 7)), None);
}

#[test]
fn repeated_definition_classes_keep_distinct_sketches_and_native_operations() {
    let mut scan = empty_container_scan();
    for (owner, offset) in [(5, 120), (7, 140)] {
        let mut definition = crate::test_support::blank_definition(949, Some(owner));
        definition.offset = offset;
        scan.features.definitions.push(definition);
    }
    for definition in &scan.features.definitions {
        let expected = format!("creo:model:sketch#offset:{}", definition.offset);
        assert_eq!(
            crate::decode::sketch_ids::model_sketch_id_with_counts(
                &crate::decode::sketch_ids::definition_id_counts(&scan),
                definition
            ),
            Some(SketchId::mint(expected).expect("sketch id"))
        );
        let owner = definition.identity.owner_feature_id().expect("owner");
        assert_eq!(
            operation(
                &scan,
                &CadIr::empty(),
                &SourceUnitCarriers::default(),
                owner,
                949
            ),
            None
        );
        assert!(matches!(
            crate::decode::tests::service_schema_operation(
                &scan,
                &CadIr::empty(),
                owner,
                Some(crate::feature::schema::SchemaClass::from(949)),
                "Native Feature"
            ),
            Operation::Native { .. }
        ));
    }
}

#[test]
fn annotation_class_refuses_nonvisible_surfaces() {
    let mut scan = empty_container_scan();
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            1234
        ),
        Some(Operation::TreeNode(TreeNode::Annotations))
    );
    scan.surfaces
        .nonvisible_rows
        .push(surface_row(31, SurfaceKind::Plane, 7, 0));
    assert_eq!(
        operation(
            &scan,
            &CadIr::empty(),
            &SourceUnitCarriers::default(),
            7,
            1234
        ),
        None
    );
}
