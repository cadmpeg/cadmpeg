// SPDX-License-Identifier: Apache-2.0

use crate::decode::source_carriers::SourceUnitCarriers;
use crate::test_support::circle_curve;
use crate::test_support::curve_topology_row;
use crate::test_support::dimension_table;
use crate::test_support::feature_entity_table;
use crate::test_support::surface_row;
use crate::test_support::table_entry;
use crate::test_support::z_outline_plane;
use crate::test_support::{cylinder_geometry, model_surface};

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

#[test]
fn overflowing_corner_spans_do_not_match_counterbore_dimensions() {
    let table = dimension_table(&[(1, 8.0, 0), (2, 20.0, 1), (2, 60.0, 2), (2, -295.661, 3)]);
    let corners = [[-f64::MAX, -f64::MAX, 0.0], [f64::MAX, f64::MAX, 0.0]];
    let spans = super::paired_corner_envelope_axis_spans(corners, corners)
        .expect("finite counterbore corner coordinates");

    assert!(super::counterbore_envelope_dimension_values(
        std::iter::once(&table),
        &[Some(spans), None],
    )
    .is_none());
}

fn counterbore_corner_pairs() -> [[[[f64; 3]; 2]; 2]; 2] {
    [
        [
            [[-20.0, 763.0, -160.0], [20.0, 812.0, -140.0]],
            [[-20.0, 763.0, -140.0], [20.0, 812.0, -120.0]],
        ],
        [
            [[-60.0, 812.0, -200.0], [60.0, 820.0, -140.0]],
            [[-60.0, 812.0, -140.0], [60.0, 820.0, -80.0]],
        ],
    ]
}

fn paired_source_counterbore_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    let entry = |entity_id, source_id| crate::feature::entity::FeatureEntityTableEntry {
        entity_id,
        payload: crate::feature::entity::entry_payload(200, Some(source_id), None, None),
        prefixed: false,
        offset: usize::try_from(entity_id).expect("fixture index fits usize"),
        end_offset: usize::try_from(entity_id).expect("fixture index fits usize") + 1,
    };
    scan.features.entity_tables.push(
        feature_entity_table(
            40,
            29,
            vec![entry(1, 100), entry(2, 100), entry(3, 101), entry(4, 101)],
        )
        .with_surface_ids([1, 2, 3, 4]),
    );
    for id in 1..=4 {
        scan.surfaces.rows.push(surface_row(
            id,
            crate::surface::SurfaceKind::Cylinder,
            40,
            usize::try_from(id).expect("fixture index fits usize"),
        ));
    }
    scan.features
        .definitions
        .push(crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(911),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: Some(dimension_table(&[
                (2, 20.0, 0),
                (2, 1.0, 1),
                (1, 8.0, 2),
                (2, 60.0, 3),
            ])),
            relations: None,
            saved_section: None,
            offset: 0,
        });
    scan
}

#[track_caller]
fn assert_counterbore_patches(length_scale_mm: f64) {
    let scan = paired_source_counterbore_scan();
    let mut carriers =
        SourceUnitCarriers::new(cadmpeg_ir::scalar::PositiveReal::new(length_scale_mm));
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    for id in [1, 2] {
        let surface = model_surface(
            id,
            cylinder_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 60.0),
        );
        crate::decode::with_service_context(|ctx| carriers.admit_surface(ctx, &mut ir, surface))
            .expect("admit the counterbore cylinder");
    }
    let patches = super::counterbore_patch_geometries(&scan, &ir, &carriers, 40)
        .expect("compute the counterbore patch geometries")
        .expect("source patches");
    assert_eq!(
        patches
            .iter()
            .map(|(row, cylinder)| (row.id, cylinder.radius().get()))
            .collect::<Vec<_>>(),
        [(1, 60.0), (2, 60.0), (3, 20.0), (4, 20.0)]
    );
}

#[test]
fn counterbore_patches_compare_transferred_cylinders_in_the_unit_of_the_file() {
    assert_counterbore_patches(25.4);
}

#[test]
fn corner_envelopes_construct_dimensioned_source_cylinders() {
    let sources = vec![vec![2636, 2662], vec![2640, 2666]];
    let geometries = super::counterbore_source_corner_patch_geometries(
        &sources,
        &counterbore_corner_pairs(),
        40.0,
        120.0,
        8.0,
    )
    .expect("complete paired corner envelopes select one counterbore assignment");
    let expected = |radius| {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 820.0, -140.0),
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("valid CylinderSurface fixture"),
        ))
    };
    assert_eq!(
        geometries
            .into_iter()
            .map(|(id, geometry)| (
                id,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(geometry))
            ))
            .collect::<Vec<_>>(),
        vec![
            (2636, expected(20.0)),
            (2662, expected(20.0)),
            (2640, expected(60.0)),
            (2666, expected(60.0)),
        ]
    );
}

fn plane_row(id: u32) -> crate::surface::SurfaceRow {
    surface_row(id, crate::surface::SurfaceKind::Plane, 0, 0)
}

fn cylinder_row(id: u32) -> crate::surface::SurfaceRow {
    surface_row(id, crate::surface::SurfaceKind::Cylinder, 42, 0)
}

fn two_circle_counterbore() -> (
    crate::container::ContainerScan<'static>,
    cadmpeg_ir::document::CadIr,
) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.extend([
        plane_row(1),
        plane_row(3),
        plane_row(5),
        cylinder_row(2),
        cylinder_row(4),
        cylinder_row(6),
        cylinder_row(8),
    ]);
    scan.planes.positional_frames.extend([
        z_outline_plane(1, 10.0, 0),
        z_outline_plane(3, 7.0, 0),
        z_outline_plane(5, 0.0, 0),
    ]);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut edge = 20;
    for (cylinder, end, radius, end_height) in [
        (2, 1, 2.0, 10.0),
        (4, 1, 2.0, 10.0),
        (6, 5, 1.0, 0.0),
        (8, 5, 1.0, 0.0),
    ] {
        for (plane, height) in [(3, 7.0), (end, end_height)] {
            scan.curves
                .topology_rows
                .push(curve_topology_row(edge, 42, [cylinder, plane]));
            ir.geometry.curves.push(circle_curve(
                edge,
                [0.0, 0.0, height],
                radius,
                [1.0, 0.0, 0.0],
            ));
            edge += 1;
        }
    }
    for (id, radius) in [(2, 2.0), (4, 2.0), (6, 1.0), (8, 1.0)] {
        ir.geometry.surfaces.push(model_surface(
            id,
            cylinder_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], radius),
        ));
    }
    let entries = [(2, 100), (4, 100), (6, 101), (8, 101)]
        .into_iter()
        .map(|(entity_id, source)| table_entry(entity_id, 200, Some(source)))
        .collect();
    scan.features
        .entity_tables
        .push(feature_entity_table(42, 29, entries).with_surface_ids([2, 4, 6, 8]));
    let dimensions = crate::feature::definitions::FeatureDimensionTable {
        declared_count: 4,
        entity_ref: None,
        rows: [(2, 1.0, 0), (2, 5.0, 1), (1, 3.0, 2), (2, 2.0, 3)]
            .into_iter()
            .map(|(dimension_type, value, external_id)| {
                crate::feature::definitions::FeatureDimension {
                    dimension_type,
                    value: crate::feature::definitions::DimensionValue::Resolved(value),
                    value_body: Vec::new(),
                    direction_byte: 0,
                    auxiliary_value: None,
                    auxiliary_body: Vec::new(),
                    external_id,
                    references: None,
                    offset: 0,
                }
            })
            .collect(),
        offset: 0,
    };
    scan.features
        .definitions
        .push(crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(911),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: Some(dimensions),
            relations: None,
            saved_section: None,
            offset: 0,
        });
    (scan, ir)
}

#[test]
fn a_counterbore_with_two_circles_per_cylinder_gets_its_entry_direction_and_span() {
    let (scan, ir) = two_circle_counterbore();
    let carriers = SourceUnitCarriers::default();
    let placement = super::counterbore_directed_placement(&scan, &ir, &carriers, 42)
        .expect("placement reads")
        .expect("placement found");
    assert_eq!(placement.face, Some(1));
    assert_eq!(placement.position, Point3::new(0.0, 0.0, 10.0));
    assert!((placement.direction.z + 1.0).abs() < 1e-12);
    assert!((placement.extent.get() - 10.0).abs() < 1e-12);
}

#[test]
fn counterbore_dimensions_ignores_another_hole_sharing_cbore_radius() {
    let (scan, ir) = two_counterbores_of_one_outer_radius();
    let carriers = SourceUnitCarriers::default();
    assert_eq!(
        super::counterbore_dimensions(&scan, &ir, &carriers, 40),
        Some((8.0, 20.0, 5.0))
    );
    assert_eq!(
        super::counterbore_dimensions(&scan, &ir, &carriers, 41),
        Some((12.0, 20.0, 5.0))
    );
}

#[test]
fn a_counterbore_without_its_own_table_takes_the_one_that_its_radius_proves() {
    let (mut scan, ir) = two_counterbores_of_one_outer_radius();
    let carriers = SourceUnitCarriers::default();
    scan.features.definitions.remove(0);
    assert_eq!(
        super::counterbore_dimensions(&scan, &ir, &carriers, 40),
        Some((12.0, 20.0, 5.0))
    );
    scan.features.definitions.clear();
    assert_eq!(
        super::counterbore_dimensions(&scan, &ir, &carriers, 40),
        None
    );
}

#[test]
fn a_hole_absent_from_feat_defs_takes_no_counterbore_table() {
    let (mut scan, mut ir) = two_counterbores_of_one_outer_radius();
    // Two tables that both match radius 10 disagree, so the search returns nothing
    // and hides a hole that is not in the entry bytes. One remaining table shows it.
    scan.features.definitions.pop();
    let fid = 99;
    let all_start = scan.features.rows[0].stream_offset;
    let mut entity_table = feature_entity_table(
        fid,
        29,
        vec![
            table_entry(fid * 10 + 1, 200, Some(100)),
            table_entry(fid * 10 + 2, 200, Some(100)),
        ],
    )
    .with_surface_ids([fid * 10 + 1, fid * 10 + 2]);
    entity_table.offset = all_start;
    scan.features.entity_tables.push(entity_table);
    scan.surfaces.rows.push(surface_row(
        fid * 10 + 1,
        crate::surface::SurfaceKind::Cylinder,
        fid,
        0,
    ));
    ir.geometry.surfaces.push(model_surface(
        fid * 10 + 1,
        cylinder_geometry([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 10.0),
    ));
    assert_eq!(
        super::counterbore_dimensions(&scan, &ir, &SourceUnitCarriers::default(), fid),
        None
    );
}

/// Holes 40 and 41 with bore radii 4 and 6 and one counterbore radius.
fn two_counterbores_of_one_outer_radius() -> (
    crate::container::ContainerScan<'static>,
    cadmpeg_ir::document::CadIr,
) {
    let mut scan = crate::test_support::empty_container_scan();
    let entry_end = b"\xe3\x00\x00\xe2\x00\x18\xe5\xe2\x18\x18\x18";
    let mut feat_defs =
        b"\xe0\x00feat_defs_911\0\xf4\x06\xf8\x02\xf7\x01\xfb\xe3\xf7\x03\x28\xf6\x02".to_vec();
    let d1_start = feat_defs.len();
    feat_defs.extend_from_slice(b"\xe3S2D");
    let t1_start = feat_defs.len();
    feat_defs.extend_from_slice(entry_end);
    feat_defs.push(0xe3);
    feat_defs.push(0x29);
    feat_defs.extend_from_slice(b"\xf6\x02");
    let d2_start = feat_defs.len();
    feat_defs.extend_from_slice(b"\xe3S2D");
    let t2_start = feat_defs.len();
    feat_defs.extend_from_slice(entry_end);
    let feat_defs_len = feat_defs.len();
    let all_featur = vec![0u8; 4];
    let mut payload = Vec::new();
    payload.extend_from_slice(&feat_defs);
    let all_start = payload.len();
    payload.extend_from_slice(&all_featur);
    let feat_defs_section =
        crate::container::Section::scan("FeatDefs".to_owned(), 0, feat_defs_len, None, &payload)
            .expect("FeatDefs section")
            .section;
    let all_featur_section = crate::container::Section::scan(
        "AllFeatur".to_owned(),
        all_start,
        all_start + 4,
        None,
        &payload,
    )
    .expect("AllFeatur section")
    .section;
    scan.framing.data = std::borrow::Cow::Owned(payload);
    scan.framing.sections.push(feat_defs_section);
    scan.framing.sections.push(all_featur_section);
    for (fid, bore, cbore, d_off, t_off) in [
        (40u32, 4.0, 10.0, d1_start, t1_start),
        (41u32, 6.0, 10.0, d2_start, t2_start),
    ] {
        scan.features.rows.push(crate::feature::rows::FeatureRow {
            stream_offset: all_start,
            body_offset: all_start,
            body: vec![0; 4].try_into().expect("body"),
            ..crate::test_support::feature_row(fid, Some(crate::feature::schema::SchemaClass::Hole))
        });
        let mut entity_table = feature_entity_table(
            fid,
            29,
            vec![
                table_entry(fid * 10 + 1, 200, Some(100)),
                table_entry(fid * 10 + 2, 200, Some(100)),
            ],
        )
        .with_surface_ids([fid * 10 + 1, fid * 10 + 2]);
        entity_table.offset = all_start;
        scan.features.entity_tables.push(entity_table);
        scan.surfaces.rows.push(surface_row(
            fid * 10 + 1,
            crate::surface::SurfaceKind::Cylinder,
            fid,
            0,
        ));
        let mut table = dimension_table(&[(2, bore, 0), (2, 1.0, 1), (1, 5.0, 2), (2, cbore, 3)]);
        table.offset = t_off;
        scan.features
            .definitions
            .push(crate::feature::definitions::FeatureDefinition {
                identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                    schema_id: std::num::NonZeroU32::new(911),
                    owner_feature_id: None,
                },
                dimensions: Some(table),
                offset: d_off,
                ..crate::test_support::blank_definition(911, None)
            });
    }
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.surfaces.push(model_surface(
        401,
        cylinder_geometry([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 10.0),
    ));
    ir.geometry.surfaces.push(model_surface(
        411,
        cylinder_geometry([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 10.0),
    ));
    (scan, ir)
}
