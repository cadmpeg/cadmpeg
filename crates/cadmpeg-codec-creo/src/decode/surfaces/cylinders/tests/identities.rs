// SPDX-License-Identifier: Apache-2.0

use crate::test_support::feature_row;
use crate::test_support::resolved_surface_parameters;
use crate::test_support::run_transfer;
use crate::test_support::surface_row;
use crate::test_support::table_entry;
use crate::test_support::two_cap_hole_scan;

fn hole_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = two_cap_hole_scan();
    scan.features.rows.push(feature_row(
        7,
        Some(crate::feature::schema::SchemaClass::Hole),
    ));
    scan
}

fn circular_sweep_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(feature_row(
        40,
        Some(crate::feature::schema::SchemaClass::Protrusion),
    ));
    scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
            40,
            29,
            vec![
                table_entry(43, 204, None),
                table_entry(46, 203, None),
                table_entry(49, 200, Some(4)),
                table_entry(51, 200, None),
            ],
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids([43, 46, 51]),
    );
    for (id, y) in [(43, 4.0), (46, -4.0)] {
        scan.surfaces.rows.push(surface_row(
            id,
            crate::surface::SurfaceKind::Plane,
            40,
            usize::try_from(id).expect("fixture index fits usize"),
        ));
        scan.planes.outlines.push(crate::surface::OutlinePlane {
            surface_id: id,
            origin: [0.0, y, 0.0],
            normal: cadmpeg_ir::units::UnitVector3::Y_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
            offset: usize::try_from(id).expect("fixture index fits usize"),
        });
    }
    scan.surfaces.rows.push(surface_row(
        51,
        crate::surface::SurfaceKind::Cylinder,
        40,
        51,
    ));
    scan.planes
        .envelopes
        .push(crate::surface::PlaneEnvelopeRecord {
            surface_id: 46,
            body: Vec::new(),
            envelope: crate::surface::PlaneEnvelope::Standard {
                bounds_2d: [[None; 2]; 2],
                corners_3d: [
                    [Some(-1.0), Some(-4.0), Some(-1.0)],
                    [Some(1.0), Some(-4.0), Some(1.0)],
                ],
            },
            corner_coordinate_equal: [Some(false), Some(true), Some(false)],
            scalar_tokens: Vec::new(),
            row_offset: 0,
            offset: 0,
        });
    scan
}

#[test]
fn hole_and_circular_sweep_identities_preserve_service_geometry() {
    let hole = hole_scan();
    let mut hole_ir = cadmpeg_ir::document::CadIr::empty();
    let hole_count = run_transfer(super::super::transfer_hole_cylinders, &hole, &mut hole_ir)
        .expect("hole cylinders admitted");
    assert_eq!(hole_count, 2);
    assert_eq!(
        hole_ir.geometry.surfaces[0].id.as_str(),
        "creo:visibgeom:surface#13"
    );
    assert_eq!(
        hole_ir.geometry.surfaces[0]
            .source_object
            .as_ref()
            .expect("source")
            .object_id,
        "VisibGeom:13"
    );

    let sweep = circular_sweep_scan();
    let mut sweep_ir = cadmpeg_ir::document::CadIr::empty();
    let sweep_count = run_transfer(
        super::super::transfer_circular_sweep_cylinders,
        &sweep,
        &mut sweep_ir,
    )
    .expect("circular sweep cylinder admitted");
    assert_eq!(sweep_count, 1);
    assert_eq!(
        sweep_ir.geometry.surfaces[0].id.as_str(),
        "creo:visibgeom:surface#51"
    );
    assert_eq!(
        sweep_ir.geometry.surfaces[0]
            .source_object
            .as_ref()
            .expect("source")
            .object_id,
        "VisibGeom:51"
    );
}

fn cross_section_plane_scan(local_system: bool) -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    if local_system {
        scan.planes
            .cross_section_local_systems
            .push(crate::surface::PlaneLocalSystem {
                surface_id: 7,
                body: Vec::new(),
                slots: [
                    0.0, 0.0, 1.0, 0.0, 0.0, 0.0, diagonal, diagonal, 0.0, 0.0, 0.0, 0.0,
                ]
                .map(Some),
                layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
                classification: crate::surface::LocalSystemClassification::Simple,
                row_offset: 0,
                offset: 0,
            });
    } else {
        scan.planes
            .cross_section_outlines
            .push(crate::surface::OutlinePlane {
                surface_id: 7,
                origin: [0.0, 0.0, 0.0],
                normal: cadmpeg_ir::units::UnitVector3::new(cadmpeg_ir::math::Vector3::from([
                    diagonal, diagonal, 0.0,
                ]))
                .expect("unit diagonal normal"),
                u_axis: cadmpeg_ir::units::UnitVector3::Z_AXIS,
                offset: 0,
            });
    }
    scan
}

#[track_caller]
fn assert_first_surface_identity(ir: &cadmpeg_ir::document::CadIr, id: &str, object_id: &str) {
    let surface = &ir.geometry.surfaces[0];
    assert_eq!(surface.id.as_str(), id);
    assert_eq!(
        surface
            .source_object
            .as_ref()
            .expect("source object")
            .object_id,
        object_id
    );
}

#[test]
fn cross_section_plane_identities_preserve_service_geometry() {
    for local_system in [true, false] {
        let scan = cross_section_plane_scan(local_system);
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let count = run_transfer(super::super::transfer_cross_section_planes, &scan, &mut ir)
            .expect("cross-section plane admitted");
        assert_eq!(count, 1);
        assert_first_surface_identity(&ir, "creo:cross_section_geometry:surface#7", "Xsections:7");
    }
}

fn positional_cone_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces
        .rows
        .push(surface_row(7, crate::surface::SurfaceKind::Cone, 1, 7));
    scan.surfaces.parameters.push(resolved_surface_parameters(
        7,
        7,
        crate::surface::InlineSurfaceCarrier::Cone(
            crate::surface::PositionalConeFrame::new(
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                crate::surface::ApexConeHalfAngle::new(std::f64::consts::FRAC_PI_4)
                    .expect("valid cone half angle"),
            )
            .expect("valid positional cone frame"),
        ),
    ));
    scan
}

#[test]
fn positional_cone_identity_preserves_service_geometry() {
    let scan = positional_cone_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let count = run_transfer(super::super::transfer_positional_cones, &scan, &mut ir)
        .expect("positional cone admitted");
    assert_eq!(count, 1);
    assert_first_surface_identity(&ir, "creo:visibgeom:surface#7", "VisibGeom:7");
}
