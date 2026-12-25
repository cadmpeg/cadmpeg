// SPDX-License-Identifier: Apache-2.0
//! Tests: blind circular.

use super::parameter_slot;
use super::service_schema_operation;
use crate::decode::feature_history::round::round_observed_radii;
use crate::decode::feature_history::round::round_support_radius;
use crate::decode::holes::sweep::extrusion_extent_and_direction;
use crate::decode::operation::ExtrudeExtent;
use crate::decode::operation::Operation;
use crate::decode::operation::Round;
use crate::decode::tests::service_constant_radius;
use crate::feature::schema::SchemaClass;
use crate::test_support::cylinder_geometry;
use crate::test_support::geometry_affected_ids;
use crate::test_support::model_surface;
use crate::test_support::plane_geometry;
use crate::test_support::surface_row;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::scalar::NonZeroLength;

fn push_round_support_planes(ir: &mut CadIr) {
    ir.geometry.surfaces.extend(
        [
            (1, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            (2, [0.0, 5.0, 0.0], [0.0, 1.0, 0.0]),
            (3, [-9.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            (4, [-8.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ]
        .map(|(id, origin, normal)| {
            model_surface(id, plane_geometry(origin, normal, [0.0, 0.0, 1.0]))
        }),
    );
}

#[test]
fn mixed_round_families_reconcile_placed_cylinders_and_prototype_tori() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    scan.framing.sections.push(
        crate::container::Section::scan("VisibGeom".to_string(), 0, 1_000, None, &[0u8; 1_000])
            .expect("section extent")
            .section,
    );
    scan.surfaces.rows.extend([
        surface_row(11, crate::surface::SurfaceKind::Cylinder, 913, 100),
        surface_row(12, crate::surface::SurfaceKind::TorusOrSphere, 913, 200),
    ]);
    let replay_frame = crate::surface::SurfaceParameterScalarFrame {
        offset: 0,
        slots: vec![parameter_slot(0.5)],
    };
    scan.surfaces
        .parameters
        .push(crate::surface::SurfaceParameterRecord {
            surface_id: 12,
            body: vec![0],
            scalar_tokens: replay_frame.slots.clone(),
            opaque_spans: Vec::new(),
            scalar_frames: vec![replay_frame.clone()],
            carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
                crate::surface::SurfaceKind::TorusOrSphere,
            ),
            boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
            offset: 200,
            type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
            body_offset: 201,
        });
    let scalar = |name: &str, value: f64| crate::surface::SurfaceNamedParameter {
        name: name.to_string(),
        value: crate::surface::SurfaceNamedValue::ScalarSequence(vec![value]),
        body: Vec::new(),
        offset: 150,
        value_offset: 150,
    };
    scan.surfaces
        .prototype_records
        .push(crate::surface::SurfacePrototypeRecord {
            family: crate::surface::SurfacePrototypeFamily::Torus(
                crate::surface::TorusLabel::Torus,
            ),
            parameters: vec![scalar("radius1", 10.0), scalar("radius2", 0.5)],
            offset: 150,
        });

    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(model_surface(
        11,
        cylinder_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.5),
    ));
    scan.features
        .affected_ids
        .push(geometry_affected_ids(913, vec![1, 2, 3, 4]));
    for (id, x) in [(3, -9.0), (4, -8.0)] {
        ir.geometry.surfaces.push(model_surface(
            id,
            plane_geometry([x, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ));
    }

    assert_eq!(service_constant_radius(&scan, &ir, 913), Some(0.5));

    if let Some(Surface {
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
        ..
    }) = ir.geometry.surfaces.first_mut()
    {
        let origin = cylinder_surface.origin();
        let axis = cylinder_surface.frame().axis().as_raw();
        let ref_direction = cylinder_surface.frame().reference().as_raw();

        let radius = 0.75;
        *cylinder_surface = cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            *origin,
            *axis,
            *ref_direction,
            radius,
        )
        .expect("valid CylinderSurface fixture");
    }
    assert_eq!(service_constant_radius(&scan, &ir, 913), None);
}

#[test]
fn unequal_round_samples_are_not_hidden_by_support_radius() {
    let mut scan = crate::test_support::empty_container_scan();
    for (id, parameter) in [(11, Some(15.0)), (12, Some(1.0)), (13, None)] {
        scan.surfaces.rows.push(surface_row(
            id,
            crate::surface::SurfaceKind::Cylinder,
            5,
            usize::try_from(id).expect("fixture index fits usize"),
        ));
        if let Some(radius) = parameter {
            let first = crate::surface::SurfaceParameterScalar {
                offset: 1,
                ..parameter_slot(1.0)
            };
            let second = crate::surface::SurfaceParameterScalar {
                offset: 3,
                ..parameter_slot(1.0 + 2.0 * radius)
            };
            let extent = [0.0, 0.0, 0.0, 2.0 * radius, 0.0, 0.0]
                .into_iter()
                .zip(4..)
                .map(|(value, offset)| crate::surface::SurfaceParameterScalar {
                    offset,
                    ..parameter_slot(value)
                });
            scan.surfaces
                .parameters
                .push(crate::surface::SurfaceParameterRecord {
                    surface_id: id,
                    body: vec![0x11, 0x00, 0x11, 0, 0, 0, 0, 0, 0, 0],
                    scalar_tokens: Vec::new(),
                    opaque_spans: Vec::new(),
                    scalar_frames: vec![
                        crate::surface::SurfaceParameterScalarFrame {
                            offset: 1,
                            slots: vec![first],
                        },
                        crate::surface::SurfaceParameterScalarFrame {
                            offset: 3,
                            slots: std::iter::once(second).chain(extent).collect(),
                        },
                    ],
                    carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
                        crate::surface::SurfaceKind::Cylinder,
                    ),
                    boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
                    offset: usize::try_from(id).expect("fixture index fits usize"),
                    type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
                    body_offset: usize::try_from(id).expect("fixture index fits usize") + 1,
                });
        }
    }
    scan.features
        .affected_ids
        .push(geometry_affected_ids(5, vec![1, 2, 3, 4]));

    let mut ir = CadIr::empty();
    push_round_support_planes(&mut ir);

    assert_eq!(round_observed_radii(&scan, 5), [15.0, 1.0]);
    assert_eq!(
        round_support_radius(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            5
        )
        .expect("round support admitted"),
        Some(0.5)
    );
    assert_eq!(service_constant_radius(&scan, &ir, 5), None);
    assert!(matches!(
        service_schema_operation(&scan, &ir, 5, Some(SchemaClass::Round), "Round"),
        Operation::Round(Round { radius: None, .. })
    ));
}

#[test]
fn asymmetric_cap_planes_define_two_sided_extent() {
    assert_eq!(
        extrusion_extent_and_direction(
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [
                ([0.0, 0.0, -2.0], [0.0, 0.0, 1.0]),
                ([0.0, 0.0, 3.0], [0.0, 0.0, 1.0]),
            ],
        ),
        Some((
            ExtrudeExtent::TwoSided {
                first: NonZeroLength::new(3.0).expect("nonzero length fixture"),
                second: NonZeroLength::new(2.0).expect("nonzero length fixture"),
            },
            [0.0, 0.0, 1.0],
        ))
    );
}

#[test]
fn interior_axis_normal_planes_do_not_shorten_blind_extent() {
    assert_eq!(
        extrusion_extent_and_direction(
            [0.0; 3],
            [0.0, -1.0, 0.0],
            [
                ([0.0, 38.0, 0.0], [0.0, 1.0, 0.0]),
                ([3.0, 2.5, 7.0], [0.0, -1.0, 0.0]),
                ([-4.0, 5.75, 1.0], [0.0, 1.0, 0.0]),
            ],
        ),
        Some((
            ExtrudeExtent::OneSided(NonZeroLength::new(38.0).expect("nonzero length fixture")),
            [-0.0, 1.0, -0.0],
        ))
    );
}
