// SPDX-License-Identifier: Apache-2.0

use crate::test_support::blank_definition;
use crate::test_support::curve_topology_row;
use crate::test_support::cylinder_geometry;
use crate::test_support::dimension_table;
use crate::test_support::feature_entity_table;
use crate::test_support::feature_row;
use crate::test_support::geometry_affected_ids;
use crate::test_support::model_surface;
use crate::test_support::one_surface_feature_scan;
use crate::test_support::plane_geometry;
use crate::test_support::positional_cylinder_frame;
use crate::test_support::resolved_surface_parameters;
use crate::test_support::run_transfer;
use crate::test_support::surface_row;
use crate::test_support::z_outline_plane;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::scalar::PositiveLength;

use super::{unique_support_tangent_cylinder_frame, unique_tangent_axial_interval_corner_frame};
use crate::decode::analytic::equations::PlaneEquation;

const EPS_TEST_GEOMETRY: f64 = 1.0e-12;

fn run_positional(
    scan: &crate::container::ContainerScan<'_>,
    ir: &mut cadmpeg_ir::document::CadIr,
) -> Result<super::PositionalCylinderTransferSummary, cadmpeg_core::CodecError> {
    crate::decode::with_service_context(|ctx| {
        super::transfer_positional_cylinders(
            ctx,
            scan,
            ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
}

#[test]
fn hole_cylinders_with_duplicate_feature_rows_transfer_nothing() {
    let mut scan = crate::test_support::empty_container_scan();
    let row = feature_row(40, Some(crate::feature::schema::SchemaClass::Hole));
    scan.features.rows.extend([row.clone(), row]);
    assert_eq!(
        run_transfer(
            super::transfer_hole_cylinders,
            &scan,
            &mut cadmpeg_ir::document::CadIr::empty()
        )
        .expect("duplicate ID reuses its node"),
        0
    );
}

fn axial_interval_candidate(origin: [f64; 3]) -> crate::surface::PositionalCylinderFrame {
    positional_cylinder_frame(origin, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 4.0, Some(6.0))
}

#[test]
fn axial_interval_corner_frame_requires_a_unique_tangent_maximum() {
    let candidates = [
        axial_interval_candidate([10.0, 7.0, 9.0]),
        axial_interval_candidate([10.0, 7.0, 5.0]),
        axial_interval_candidate([10.0, 3.0, 5.0]),
        axial_interval_candidate([10.0, 3.0, 9.0]),
    ];
    let y_support = PlaneEquation {
        origin: [0.0, 3.0, 0.0],
        normal: [0.0, 1.0, 0.0],
    };
    let z_support = PlaneEquation {
        origin: [0.0, 0.0, 5.0],
        normal: [0.0, 0.0, 1.0],
    };
    let cap = PlaneEquation {
        origin: [10.0, 0.0, 0.0],
        normal: [1.0, 0.0, 0.0],
    };

    assert_eq!(
        unique_tangent_axial_interval_corner_frame(&candidates, &[y_support, z_support, cap]),
        Some(candidates[0])
    );
    assert!(unique_tangent_axial_interval_corner_frame(&candidates, &[y_support]).is_none());
}

#[test]
fn support_tangent_frame_selects_the_uniquely_witnessed_origin_sign() {
    let stored = positional_cylinder_frame(
        [-29.8, 5.25, 6.76],
        [1.0, 0.0, 0.0],
        [0.0, -1.0, 0.0],
        0.25,
        None,
    );
    let tangent = PlaneEquation {
        origin: [0.0, -5.5, 0.0],
        normal: [0.0, 1.0, 0.0],
    };
    let unrelated_parallel = PlaneEquation {
        origin: [0.0, 6.51, 0.0],
        normal: [0.0, 1.0, 0.0],
    };

    let selected =
        { unique_support_tangent_cylinder_frame(stored, &[tangent, unrelated_parallel]) }
            .expect("find the unique support tangent cylinder frame");
    assert_eq!(selected.frame().origin(), [-29.8, -5.25, 6.76]);
}

#[test]
fn support_tangent_frame_requires_a_matching_axis_aligned_support() {
    let stored = axial_interval_candidate([10.0, 7.0, 9.0]);
    let unmatched = PlaneEquation {
        origin: [0.0, 20.0, 0.0],
        normal: [0.0, 1.0, 0.0],
    };
    let oblique = PlaneEquation {
        origin: [0.0, 3.0, 0.0],
        normal: [0.0, 1.0, 1.0],
    };

    assert!(unique_support_tangent_cylinder_frame(stored, &[unmatched]).is_none());
    assert!(unique_support_tangent_cylinder_frame(stored, &[oblique]).is_none());
}

fn slot_fillet_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(feature_row(
        913,
        Some(crate::feature::schema::SchemaClass::Round),
    ));
    scan.features
        .affected_ids
        .push(geometry_affected_ids(913, vec![1, 2, 3, 4, 5, 6]));
    scan.surfaces.rows.push(surface_row(
        7,
        crate::surface::SurfaceKind::Cylinder,
        913,
        7,
    ));
    scan.planes.positional_frames.extend([
        crate::surface::OutlinePlane {
            surface_id: 1,
            origin: [0.0, 0.0, 0.0],
            normal: cadmpeg_ir::units::UnitVector3::X_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::Y_AXIS,
            offset: 1,
        },
        crate::surface::OutlinePlane {
            surface_id: 2,
            origin: [1.0, 0.0, 0.0],
            normal: cadmpeg_ir::units::UnitVector3::X_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::Y_AXIS,
            offset: 2,
        },
        crate::surface::OutlinePlane {
            surface_id: 3,
            origin: [0.0, -1.0, 0.0],
            normal: cadmpeg_ir::units::UnitVector3::Y_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
            offset: 3,
        },
        crate::surface::OutlinePlane {
            surface_id: 4,
            origin: [0.0, 1.0, 0.0],
            normal: cadmpeg_ir::units::UnitVector3::Y_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
            offset: 4,
        },
        z_outline_plane(5, -1.0, 5),
        z_outline_plane(6, 1.0, 6),
    ]);
    scan
}

fn model_plane(id: u32, origin: [f64; 3], normal: [f64; 3]) -> cadmpeg_ir::geometry::Surface {
    let u_axis = if normal[0].abs() > 0.5 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    model_surface(id, plane_geometry(origin, normal, u_axis))
}

fn model_cylinder(id: u32, radius: f64) -> cadmpeg_ir::geometry::Surface {
    model_surface(
        id,
        cylinder_geometry([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], radius),
    )
}

fn cylinder_carrier(
    origin: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    length: f64,
) -> crate::surface::InlineSurfaceCarrier {
    crate::surface::InlineSurfaceCarrier::Cylinder {
        frame: positional_cylinder_frame(origin, axis, [1.0, 0.0, 0.0], radius, Some(length)),
        split_bounds: None,
    }
}

fn z_cylinder_carrier(radius: f64) -> crate::surface::InlineSurfaceCarrier {
    cylinder_carrier([0.0; 3], [0.0, 0.0, 1.0], radius, 2.0)
}

fn split_outline_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.extend([
        surface_row(1, crate::surface::SurfaceKind::Plane, 10, 1),
        surface_row(2, crate::surface::SurfaceKind::Cylinder, 10, 2),
        surface_row(3, crate::surface::SurfaceKind::Cylinder, 10, 3),
    ]);
    scan.curves.topology_rows.extend([
        crate::curve::CurveTopologyRow {
            offset: 11,
            ..curve_topology_row(11, 10, [1, 2])
        },
        crate::curve::CurveTopologyRow {
            offset: 12,
            ..curve_topology_row(12, 10, [1, 3])
        },
    ]);
    let parameter = |surface_id, bounds| {
        resolved_surface_parameters(
            surface_id,
            usize::try_from(surface_id).expect("fixture index fits usize"),
            crate::surface::InlineSurfaceCarrier::CylinderBounds(bounds),
        )
    };
    scan.surfaces.parameters.extend([
        parameter(2, [[-0.3125, 1.3125], [0.3125, 1.625]]),
        parameter(3, [[-0.3125, 1.625], [0.3125, 1.9375]]),
    ]);
    scan.planes
        .positional_frames
        .push(z_outline_plane(1, -1.0, 1));
    scan
}

#[test]
fn constrained_slot_fillet_uses_native_plane_carriers_when_model_planes_are_absent() {
    let scan = slot_fillet_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let transferred = run_transfer(
        super::transfer_constrained_slot_fillet_cylinders,
        &scan,
        &mut ir,
    )
    .expect("valid source object identity");

    assert_eq!(transferred, 1);
    let [surface] = ir.geometry.surfaces.as_slice() else {
        panic!("one generated cylinder");
    };
    let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved() else {
        panic!("generated cylinder: {:?}", surface.geometry);
    };
    let origin = cylinder_surface.origin().get();
    let axis = *cylinder_surface.frame().axis().as_raw();
    let radius = cylinder_surface.radius().get();
    assert_eq!(origin, [0.0, 0.0, 0.0].into());
    assert_eq!(axis, [1.0, 0.0, 0.0].into());
    assert_eq!(radius, 1.0);
}

#[test]
fn constrained_slot_cylinder_radius_is_in_millimeters_at_ir_admission() {
    let mut scan = slot_fillet_scan();
    scan.framing.principal_unit = Some(crate::legacy::PrincipalUnitSystem::InchPoundMassSecond);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::new(
        cadmpeg_ir::scalar::PositiveReal::new(25.4),
    );
    crate::decode::with_service_context(|ctx| {
        super::transfer_constrained_slot_fillet_cylinders(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::annotations::AnnotationBuilder::new(),
            &mut source_carriers,
        )
        .expect("constrained slot cylinder transfer");
    });
    let surface = ir.geometry.surfaces.first().expect("transferred cylinder");
    let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = surface.geometry.solved() else {
        panic!("transferred surface changed family");
    };
    assert_eq!(cylinder.radius().get(), 25.4);
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(source_cylinder)) =
        source_carriers.surface_geometry(surface)
    else {
        panic!("source carrier changed family");
    };
    assert_eq!(source_cylinder.radius().get(), 1.0);
}

#[test]
fn split_outline_uses_native_plane_carrier_when_model_plane_is_absent() {
    let scan = split_outline_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();

    assert_eq!(
        run_transfer(super::transfer_split_outline_cylinders, &scan, &mut ir)
            .expect("valid source object identity"),
        2
    );
    assert!(ir.geometry.surfaces.iter().all(|surface| {
        matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface))
                if {
                    let origin = cylinder_surface.origin();
        let axis = cylinder_surface.frame().axis().as_raw();
        let radius = cylinder_surface.radius().get();
                    radius == 0.3125
                        && *origin == [0.0, 1.625, -1.0].into()
                        && *axis == [0.0, 0.0, 1.0].into()
                })
    }));
}

#[test]
fn split_outline_rejects_duplicate_surface_rows() {
    let mut scan = split_outline_scan();
    let duplicate = scan.surfaces.rows[1].clone();
    scan.surfaces.rows.push(duplicate);
    let mut ir = cadmpeg_ir::document::CadIr::empty();

    assert_eq!(
        run_transfer(super::transfer_split_outline_cylinders, &scan, &mut ir)
            .expect("valid source object identity"),
        0
    );
    assert!(ir.geometry.surfaces.is_empty());
}

#[test]
fn section_feature_type24_frame_is_not_admitted_as_round_cylinder() {
    let mut scan = one_surface_feature_scan(
        916,
        crate::feature::schema::SchemaClass::Cut,
        crate::surface::SurfaceKind::Cylinder,
    );
    scan.surfaces
        .parameters
        .push(resolved_surface_parameters(7, 7, z_cylinder_carrier(1.0)));
    let mut ir = cadmpeg_ir::document::CadIr::empty();

    assert_eq!(
        run_positional(&scan, &mut ir)
            .expect("valid source object identity")
            .transferred,
        0
    );
    assert!(ir.geometry.surfaces.is_empty());
}

#[test]
fn unresolved_round_type24_frame_is_not_admitted_as_constant_cylinder() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(feature_row(
        913,
        Some(crate::feature::schema::SchemaClass::Round),
    ));
    scan.surfaces.rows.extend([
        surface_row(7, crate::surface::SurfaceKind::Cylinder, 913, 7),
        surface_row(8, crate::surface::SurfaceKind::Cylinder, 913, 8),
    ]);
    let parameter = |surface_id, radius| {
        resolved_surface_parameters(
            surface_id,
            usize::try_from(surface_id).expect("fixture index fits usize"),
            z_cylinder_carrier(radius),
        )
    };
    scan.surfaces
        .parameters
        .extend([parameter(7, 1.0), parameter(8, 2.0)]);
    let mut ir = cadmpeg_ir::document::CadIr::empty();

    assert_eq!(
        run_positional(&scan, &mut ir)
            .expect("valid source object identity")
            .transferred,
        0
    );
    assert!(ir.geometry.surfaces.is_empty());
}

fn inline_type24_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = one_surface_feature_scan(
        913,
        crate::feature::schema::SchemaClass::Round,
        crate::surface::SurfaceKind::Cylinder,
    );
    scan.surfaces
        .parameters
        .push(crate::surface::SurfaceParameterRecord {
            body: vec![0x0f, 0x12, 0xe3, 0x0f],
            ..resolved_surface_parameters(7, 7, z_cylinder_carrier(1.0))
        });
    scan
}

#[test]
fn inline_type24_frame_is_admitted_in_a_round_feature() {
    let scan = inline_type24_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();

    assert_eq!(
        run_positional(&scan, &mut ir)
            .expect("valid source object identity")
            .transferred,
        1
    );
    assert!(ir
        .geometry
        .surfaces
        .iter()
        .any(|surface| { surface.id.as_str() == "creo:visibgeom:surface#7" }));
}

#[test]
fn bounded_positional_frame_is_admitted_in_a_round_feature() {
    let mut scan = inline_type24_scan();
    scan.surfaces.parameters[0].body = Vec::new();
    let slots = cadmpeg_ir::units::FiniteVector::new([
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
    ])
    .expect("finite frame");
    let frame = crate::surface::cylinder_frame_readers::bounded_rotation_cylinder_frame(
        [0.0, 0.0, std::f64::consts::FRAC_PI_2, 10.0],
        [-1.0, -1.0, 0.0, 1.0, 1.0, 10.0],
        slots,
        1.0,
    )
    .expect("bounded cylinder frame");
    scan.surfaces.parameters[0].carrier = crate::surface::SurfaceParameterCarrier::Resolved(
        crate::surface::InlineSurfaceCarrier::Cylinder {
            frame,
            split_bounds: None,
        },
    );
    let mut ir = cadmpeg_ir::document::CadIr::empty();

    assert_eq!(
        run_positional(&scan, &mut ir)
            .expect("valid source object identity")
            .transferred,
        1
    );
    assert!(ir
        .geometry
        .surfaces
        .iter()
        .any(|surface| surface.id.as_str() == "creo:visibgeom:surface#7"));
}

#[test]
fn positional_frame_reconciles_an_existing_model_cylinder() {
    let mut scan = one_surface_feature_scan(
        917,
        crate::feature::schema::SchemaClass::Protrusion,
        crate::surface::SurfaceKind::Cylinder,
    );
    scan.surfaces.parameters.push(resolved_surface_parameters(
        7,
        7,
        cylinder_carrier([-12.5, 4.0, 0.0], [0.0, 1.0, 0.0], 0.75, 34.0),
    ));
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let existing = model_cylinder(7, 0.75);
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    source_carriers.record_surface(&existing);
    ir.geometry.surfaces.push(existing);

    let summary = crate::decode::with_service_context(|ctx| {
        super::transfer_positional_cylinders(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut source_carriers,
        )
    })
    .expect("valid source object identity");
    assert_eq!(summary.transferred, 0);
    let [surface] = ir.geometry.surfaces.as_slice() else {
        panic!("one reconciled cylinder");
    };
    let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved() else {
        panic!("reconciled cylinder: {:?}", surface.geometry);
    };
    let origin = cylinder_surface.origin().get();
    let axis = *cylinder_surface.frame().axis().as_raw();
    let ref_direction = *cylinder_surface.frame().reference().as_raw();
    let radius = cylinder_surface.radius().get();
    assert_eq!(origin, [-12.5, 4.0, 0.0].into());
    assert_eq!(axis, [0.0, 1.0, 0.0].into());
    assert_eq!(ref_direction, [1.0, 0.0, 0.0].into());
    assert_eq!(radius, 0.75);
}

fn offset_round_edge_envelope() -> crate::surface::Type24RoundEdgeEnvelope {
    crate::surface::Type24RoundEdgeEnvelope {
        parameter_interval: [0.25, 5.25],
        vertices: [[1.0, 0.2, 3.0], [1.2, 0.0, 8.0]],
        generated_entity_reference: None,
    }
}

fn perpendicular_supports() -> [PlaneEquation; 2] {
    [
        PlaneEquation {
            origin: [1.0, 0.0, 0.0],
            normal: [1.0, 0.0, 0.0],
        },
        PlaneEquation {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 1.0, 0.0],
        },
    ]
}

#[test]
fn round_edge_support_frame_selects_one_offset_line() {
    let frame = super::round_edge_cylinder_frame(
        offset_round_edge_envelope(),
        0.2,
        &perpendicular_supports(),
    )
    .expect("one offset round-edge cylinder");

    assert_eq!(frame.frame().origin(), [1.2, 0.2, 0.0]);
    assert_eq!(frame.frame().axis(), [0.0, 0.0, 1.0]);
    assert_eq!(frame.frame().ref_direction(), [-1.0, 0.0, 0.0]);
    assert_eq!(frame.radius().get(), 0.2);
    assert_eq!(frame.length().map(PositiveLength::get), Some(5.0));
}

#[test]
fn perpendicular_round_edge_supports_solve_their_radius() {
    let frame = super::perpendicular_round_edge_cylinder_frame(
        offset_round_edge_envelope(),
        &perpendicular_supports(),
    )
    .expect("one endpoint-solved perpendicular round cylinder");

    assert!(frame
        .frame()
        .origin()
        .into_iter()
        .zip([1.2, 0.2, 0.0])
        .all(|(actual, expected)| (actual - expected).abs() < EPS_TEST_GEOMETRY));
    assert_eq!(frame.frame().axis(), [0.0, 0.0, 1.0]);
    assert!((frame.radius().get() - 0.2).abs() < EPS_TEST_GEOMETRY);
    assert_eq!(frame.length().map(PositiveLength::get), Some(5.0));
}

#[test]
fn round_edge_support_frame_rejects_parallel_supports() {
    assert!(super::round_edge_cylinder_frame(
        crate::surface::Type24RoundEdgeEnvelope {
            parameter_interval: [0.0, 1.0],
            vertices: [[1.0, 0.2, 0.0], [1.0, 0.0, 1.0]],
            generated_entity_reference: Some(17),
        },
        0.2,
        &[
            PlaneEquation {
                origin: [1.0, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
            },
            PlaneEquation {
                origin: [2.0, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
            },
        ],
    )
    .is_none());
}

fn counterbore_dimension_gate_scan(radius: f64) -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(feature_row(
        42,
        Some(crate::feature::schema::SchemaClass::Hole),
    ));
    scan.features
        .definitions
        .push(crate::feature::definitions::FeatureDefinition {
            dimensions: Some(dimension_table(&[
                (2, 20.0, 0),
                (2, 1.0, 1),
                (1, 8.0, 2),
                (2, 60.0, 3),
            ])),
            ..blank_definition(911, None)
        });
    scan.surfaces.rows.extend((1..=4).map(|id| {
        surface_row(
            id,
            crate::surface::SurfaceKind::Cylinder,
            42,
            usize::try_from(id).expect("fixture index fits usize"),
        )
    }));
    scan.surfaces.parameters.push(resolved_surface_parameters(
        3,
        3,
        crate::surface::InlineSurfaceCarrier::Cylinder {
            frame: positional_cylinder_frame(
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                radius,
                Some(2.0),
            ),
            split_bounds: None,
        },
    ));
    let entry = |entity_id, source_entity_id| crate::feature::entity::FeatureEntityTableEntry {
        entity_id,
        payload: crate::feature::entity::entry_payload(200, Some(source_entity_id), None, None),
        prefixed: false,
        offset: usize::try_from(entity_id).expect("fixture index fits usize"),
        end_offset: usize::try_from(entity_id).expect("fixture index fits usize") + 1,
    };
    scan.features.entity_tables.push(
        feature_entity_table(
            42,
            29,
            vec![entry(1, 100), entry(2, 100), entry(3, 101), entry(4, 101)],
        )
        .with_surface_ids([1, 2, 3, 4]),
    );
    scan
}

#[test]
fn counterbore_positional_radius_gate_rejects_unrelated_frame() {
    let scan = counterbore_dimension_gate_scan(24.5);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.surfaces.push(model_cylinder(1, 60.0));

    assert_eq!(
        run_positional(&scan, &mut ir)
            .expect("valid source object identity")
            .transferred,
        0
    );
    assert!(ir
        .geometry
        .surfaces
        .iter()
        .all(|surface| surface.id.as_str() != "creo:visibgeom:surface#3"));
}

#[test]
fn counterbore_positional_radius_gate_accepts_declared_source_radius() {
    let scan = counterbore_dimension_gate_scan(20.0);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.surfaces.push(model_cylinder(1, 60.0));

    assert_eq!(
        run_positional(&scan, &mut ir)
            .expect("valid source object identity")
            .transferred,
        1
    );
    assert!(ir
        .geometry
        .surfaces
        .iter()
        .any(|surface| surface.id.as_str() == "creo:visibgeom:surface#3"));
}

#[test]
fn constrained_slot_fillet_uses_transferred_plane_carriers_when_native_planes_are_absent() {
    let mut scan = slot_fillet_scan();
    scan.planes.positional_frames.clear();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.surfaces.extend([
        model_plane(1, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        model_plane(2, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        model_plane(3, [0.0, -1.0, 0.0], [0.0, 1.0, 0.0]),
        model_plane(4, [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]),
        model_plane(5, [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]),
        model_plane(6, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]),
    ]);

    assert_eq!(
        run_transfer(
            super::transfer_constrained_slot_fillet_cylinders,
            &scan,
            &mut ir
        )
        .expect("valid source object identity"),
        1
    );
}

#[test]
fn constrained_slot_fillet_rejects_conflicting_model_plane_carriers() {
    let scan = slot_fillet_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .surfaces
        .push(model_plane(3, [0.0, -0.5, 0.0], [0.0, 1.0, 0.0]));

    assert_eq!(
        run_transfer(
            super::transfer_constrained_slot_fillet_cylinders,
            &scan,
            &mut ir
        )
        .expect("valid source object identity"),
        0
    );
    assert!(ir
        .geometry
        .surfaces
        .iter()
        .all(|surface| { surface.id.as_str() != "creo:visibgeom:surface#7" }));
}

fn rowless_round_identity_input() -> (
    crate::container::ContainerScan<'static>,
    cadmpeg_ir::document::CadIr,
) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(feature_row(
        23,
        Some(crate::feature::schema::SchemaClass::Round),
    ));
    scan.surfaces.rows = [
        (10, crate::surface::SurfaceKind::Plane),
        (11, crate::surface::SurfaceKind::Plane),
        (13, crate::surface::SurfaceKind::Cylinder),
    ]
    .into_iter()
    .map(|(id, kind)| surface_row(id, kind, 23, 0))
    .collect();
    scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
            23,
            80,
            [10, 11, 12, 13]
                .into_iter()
                .map(crate::feature::entity::dummy_table_entry)
                .collect(),
            &std::collections::BTreeSet::new(),
            47,
        )
        .with_surface_ids([10, 11, 13]),
    );
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.surfaces.push(model_cylinder(13, 2.0));
    (scan, ir)
}

fn source_carriers_of(
    ir: &cadmpeg_ir::document::CadIr,
) -> crate::decode::source_carriers::SourceUnitCarriers {
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    for surface in &ir.geometry.surfaces {
        source_carriers.record_surface(surface);
    }
    source_carriers
}

#[test]
fn rowless_round_entry_stays_unresolved_without_owned_geometry() {
    let (scan, ir) = rowless_round_identity_input();
    let mut losses = Vec::new();
    super::report_unresolved_round_carriers(&scan, &source_carriers_of(&ir), &mut losses)
        .expect("round carriers");
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "geometry.round-carrier-owner-unresolved"
    );
    assert_eq!(ir.geometry.surfaces.len(), 1);
    assert_eq!(
        ir.geometry.surfaces[0].id.as_str(),
        "creo:visibgeom:surface#13"
    );
}

#[test]
fn rowless_round_cylinder_rejects_duplicate_materialized_source_rows() {
    let row = |id, kind: crate::surface::SurfaceKind| surface_row(id, kind, 23, 0);
    let table = crate::feature::entity::FeatureEntityTable::new(
        23,
        80,
        vec![
            crate::feature::entity::dummy_table_entry(10),
            crate::feature::entity::dummy_table_entry(11),
            crate::feature::entity::dummy_table_entry(12),
            crate::feature::entity::dummy_table_entry(13),
        ],
        &std::collections::BTreeSet::new(),
        47,
    )
    .with_surface_ids([10, 11, 13]);
    let rows = vec![
        row(10, crate::surface::SurfaceKind::Plane),
        row(11, crate::surface::SurfaceKind::Plane),
        row(13, crate::surface::SurfaceKind::Cylinder),
        row(13, crate::surface::SurfaceKind::Cylinder),
    ];

    assert!(super::rowless_round_table_candidates(
        &std::collections::BTreeSet::from([23]),
        &[table],
        &rows
    )
    .is_empty());
}

fn reference_circle(
    entity_id: u32,
    axis: [f64; 3],
    start: [f64; 3],
    end: [f64; 3],
) -> crate::reference::ReferenceCircle {
    let mut center = start;
    let radial_lane = (0..3)
        .find(|lane| start[*lane] != end[*lane])
        .expect("distinct cap endpoints");
    center[radial_lane] = end[radial_lane];
    crate::reference::ReferenceCircle::try_new(
        entity_id,
        crate::reference::ReferenceCircleCenter::Stored(
            cadmpeg_ir::units::FinitePoint3::new(center.into()).expect("finite circle center"),
        ),
        cadmpeg_ir::scalar::PositiveLength::new(2.0).expect("positive radius"),
        cadmpeg_ir::units::UnitVector3::new(cadmpeg_ir::math::Vector3::from(axis))
            .expect("unit axis"),
        [
            cadmpeg_ir::units::FinitePoint3::new(start.into()).expect("finite start"),
            cadmpeg_ir::units::FinitePoint3::new(end.into()).expect("finite end"),
        ],
        0,
    )
    .expect("checked reference geometry")
}

#[test]
fn round_envelope_rejects_an_extra_reference_circle() {
    let envelope = crate::surface::Type24RoundEnvelope {
        diameter: 2.0,
        extent_endpoints: [[3.5, 8.0, -6.0], [5.5, 10.0, -4.0]],
    };
    let first = reference_circle(367, [0.0, 0.0, 1.0], [3.5, 8.0, -6.0], [5.5, 10.0, -6.0]);
    let second = reference_circle(368, [0.0, 0.0, -1.0], [5.5, 10.0, -4.0], [3.5, 8.0, -4.0]);
    let duplicate_first =
        reference_circle(369, [0.0, 0.0, 1.0], [3.5, 8.0, -6.0], [5.5, 10.0, -6.0]);

    assert!(
        super::reference_cap_bound_round_frame(envelope, &[&first, &second, &duplicate_first],)
            .is_none()
    );
}

#[test]
fn split_outline_rejects_conflicting_model_plane_carrier() {
    let scan = split_outline_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .surfaces
        .push(model_plane(1, [0.0, 0.0, -0.5], [0.0, 0.0, 1.0]));

    assert_eq!(
        run_transfer(super::transfer_split_outline_cylinders, &scan, &mut ir)
            .expect("valid source object identity"),
        0
    );
}
mod sibling_refusal;

#[test]
fn round_cylinder_without_a_replayed_radius_takes_the_frame_of_its_reference_caps() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(feature_row(
        913,
        Some(crate::feature::schema::SchemaClass::Round),
    ));
    scan.surfaces.rows.extend([
        surface_row(7, crate::surface::SurfaceKind::Cylinder, 913, 7),
        surface_row(8, crate::surface::SurfaceKind::Cylinder, 913, 8),
    ]);
    let slot = |offset, value| crate::surface::SurfaceParameterScalar {
        value: Some(value),
        raw: vec![0; 8].into(),
        offset,
    };
    let slots = (1..)
        .step_by(8)
        .zip([0.0, 0.0, 2.0, 3.5, 8.0, -6.0, 5.5, 10.0, -4.0])
        .map(|(offset, value)| slot(offset, value))
        .collect();
    let mut body = vec![0x15];
    body.resize(73, 0);
    scan.surfaces.parameters.extend([
        crate::surface::SurfaceParameterRecord {
            body,
            scalar_frames: vec![crate::surface::SurfaceParameterScalarFrame { offset: 1, slots }],
            carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
                crate::surface::SurfaceKind::Cylinder,
            ),
            ..resolved_surface_parameters(7, 7, z_cylinder_carrier(1.0))
        },
        resolved_surface_parameters(8, 8, z_cylinder_carrier(3.0)),
    ]);
    scan.references.circles.extend([
        reference_circle(367, [0.0, 0.0, 1.0], [3.5, 8.0, -6.0], [5.5, 10.0, -6.0]),
        reference_circle(368, [0.0, 0.0, -1.0], [5.5, 10.0, -4.0], [3.5, 8.0, -4.0]),
    ]);
    scan.features.entity_tables.push(feature_entity_table(
        913,
        80,
        [367, 368]
            .into_iter()
            .map(crate::feature::entity::dummy_table_entry)
            .collect(),
    ));
    let mut ir = cadmpeg_ir::document::CadIr::empty();

    run_positional(&scan, &mut ir).expect("transfer positional cylinders");
    let [surface] = ir.geometry.surfaces.as_slice() else {
        panic!("one round cylinder: {:?}", ir.geometry.surfaces);
    };
    assert_eq!(surface.id.as_str(), "creo:visibgeom:surface#7");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) = &surface.geometry
    else {
        panic!("cylinder carrier");
    };
    assert!((cylinder.radius().get() - 1.0).abs() < EPS_TEST_GEOMETRY);
    let origin = cylinder.origin().get();
    assert!((origin.x - 4.5).abs() < EPS_TEST_GEOMETRY);
    assert!((origin.y - 9.0).abs() < EPS_TEST_GEOMETRY);
}

#[test]
fn active_datum_cylinders_that_share_an_id_give_no_carrier() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.planes.datum_cylinders = [(4, 1.0), (4, 2.0), (6, 3.0)]
        .map(|(id, radius)| crate::datum::DatumCylinder {
            id,
            feature_id: 1,
            reversed: false,
            frame: positional_cylinder_frame(
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                radius,
                None,
            ),
            offset_in_payload: 0,
        })
        .to_vec();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        super::transfer_active_datum_cylinders(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("transfer active datum cylinders");
    let ambiguous = crate::loss::CreoLossCode::VisibGeomSurfaceAmbiguous.kind();
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&ambiguous, &ambiguous]
    );
    let ids: Vec<_> = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| surface.id.as_str())
        .collect();
    assert_eq!(ids, ["creo:actdatums:surface#6"]);
}
