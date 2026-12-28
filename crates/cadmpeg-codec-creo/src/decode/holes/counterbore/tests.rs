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
fn counterbore_dimensions_scope_class_911_tables_to_owner_feature() {
    let mut scan = crate::test_support::empty_container_scan();
    let ir = cadmpeg_ir::document::CadIr::empty();
    let carriers = SourceUnitCarriers::default();
    let make_def =
        |owner, bore, placement, depth, cbore| crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(911),
                owner_feature_id: Some(owner),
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
                (2, bore, 0),
                (2, placement, 1),
                (1, depth, 2),
                (2, cbore, 3),
            ])),
            relations: None,
            saved_section: None,
            offset: usize::try_from(owner).expect("owner fits usize"),
        };
    scan.features
        .definitions
        .push(make_def(10, 4.0, 10.0, 12.0, 8.0));
    scan.features
        .definitions
        .push(make_def(20, 5.0, 10.0, 15.0, 10.0));
    let entry = |entity_id, source_id| crate::feature::entity::FeatureEntityTableEntry {
        entity_id,
        payload: crate::feature::entity::entry_payload(200, Some(source_id), None, None),
        prefixed: false,
        offset: usize::try_from(entity_id).expect("id fits usize"),
        end_offset: usize::try_from(entity_id).expect("id fits usize") + 1,
    };
    scan.features.entity_tables.push(
        feature_entity_table(
            10,
            29,
            vec![entry(1, 100), entry(2, 100), entry(3, 101), entry(4, 101)],
        )
        .with_surface_ids([1, 2, 3, 4]),
    );
    for id in 1..=4 {
        scan.surfaces.rows.push(surface_row(
            id,
            crate::surface::SurfaceKind::Cylinder,
            10,
            usize::try_from(id).expect("id fits usize"),
        ));
    }
    let dims = super::counterbore_dimensions(&scan, &ir, &carriers, 10);
    assert_eq!(dims, Some((8.0, 16.0, 12.0)));
}
