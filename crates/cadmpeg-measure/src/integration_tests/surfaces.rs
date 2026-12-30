// SPDX-License-Identifier: Apache-2.0
//! Surface rows: carrier parameters only, in model space, with expectations
//! from the stored carriers and body placements.

use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ParallelOffsetSurfaceConstruction;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, ProceduralSurfaceId, RegionId, ShellId, SurfaceId};
use cadmpeg_ir::topology::{Body, BodyKind, Region, Sense, Shell};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::cylinders::seam_cut_side;
use crate::reason::{Category, UnavailableReason};
use crate::report::{CarrierParameters, RowPlacement, RowStatus, SurfaceMeasures};
use crate::select::{Selection, SurfaceKind};
use crate::test_support::builders::{assert_measured, measure};
use crate::value::Quantity;

const RADIUS: f64 = 10.0;

fn surface_row(ir: &CadIr, surface: &SurfaceId) -> SurfaceMeasures {
    let report = measure(
        ir,
        &Selection {
            surfaces: vec![surface.clone(), surface.clone()],
            ..Selection::default()
        },
    );
    assert!(report.bodies().is_empty());
    assert!(report.faces().is_empty());
    assert_eq!(*report.document().surfaces(), 1);
    let [row] = report.surfaces().as_slice() else {
        panic!("one surface row");
    };
    row.clone()
}

fn point(quantity: &Quantity<crate::value::Point>) -> [f64; 3] {
    let point = quantity
        .measured()
        .expect("a measured point")
        .value()
        .value
        .get();
    [point.x, point.y, point.z]
}

#[test]
fn a_surface_row_reports_the_carrier_and_the_faces_that_use_it() {
    let (ir, surface) = seam_cut_side(Sense::Forward);
    let row = surface_row(&ir, &surface);
    assert_eq!(row.carrier().surface(), surface.as_str());
    assert_eq!(*row.carrier().kind(), SurfaceKind::Cylinder);
    let CarrierParameters::Cylinder {
        radius,
        diameter,
        axis_point,
        axis_direction,
        ..
    } = row.carrier().parameters()
    else {
        panic!("cylinder parameters");
    };
    assert_measured(radius, RADIUS, RADIUS);
    assert_measured(diameter, 2.0 * RADIUS, RADIUS);
    assert_eq!(point(axis_point), [0.0; 3]);
    assert_eq!(point(axis_direction), [0.0, 0.0, 1.0]);
    assert_eq!(row.faces(), &[ir.geometry.faces[0].id.as_str().to_owned()]);
    assert_eq!(
        row.bodies(),
        &[ir.geometry.bodies[0].id.as_str().to_owned()]
    );
    assert!(row.unresolved().is_none());
    assert_eq!(*row.status(), RowStatus::Measured);
}

#[test]
fn a_surface_row_is_placed_by_the_body_that_uses_it() {
    let (mut ir, surface) = seam_cut_side(Sense::Forward);
    ir.geometry.bodies[0].transform = Some(
        Transform::affine([
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, -2.0],
            [0.0, 0.0, 1.0, 7.0],
        ])
        .expect("translation"),
    );
    let row = surface_row(&ir, &surface);
    let CarrierParameters::Cylinder { axis_point, .. } = row.carrier().parameters() else {
        panic!("cylinder parameters");
    };
    assert_eq!(point(axis_point), [5.0, -2.0, 7.0]);
}

fn shared_by_two_placements() -> (CadIr, SurfaceId) {
    let (mut ir, surface) = seam_cut_side(Sense::Forward);
    let mut face = ir.geometry.faces[0].clone();
    let shell = ShellId::mint("test:model:shell#second").expect("identity");
    let region = RegionId::mint("test:model:region#second").expect("identity");
    let body = BodyId::mint("test:model:body#second").expect("identity");
    face.id = cadmpeg_ir::ids::FaceId::mint("test:model:face#second").expect("identity");
    face.shell = shell.clone();
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    ir.geometry.faces.push(face);
    ir.geometry
        .regions
        .push(Region::new(region.clone(), body.clone(), vec![shell]));
    ir.geometry.bodies.push(Body {
        transform: Transform::affine([
            [1.0, 0.0, 0.0, 40.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]),
        ..Body::new(body, BodyKind::Sheet)
    });
    ir.finalize();
    (ir, surface)
}

#[test]
fn a_surface_shared_by_bodies_with_different_placements_has_no_placed_parameters() {
    let (ir, surface) = shared_by_two_placements();
    let row = surface_row(&ir, &surface);
    assert_eq!(*row.carrier().kind(), SurfaceKind::Cylinder);
    assert!(matches!(
        row.carrier().parameters(),
        CarrierParameters::None {}
    ));
    assert_eq!(row.bodies().len(), 2);
    assert_eq!(row.faces().len(), 2);
    let unresolved = row.unresolved().as_ref().expect("unresolved");
    assert_eq!(
        unresolved.reason(),
        UnavailableReason::PlacementCarrierShared
    );
    assert_eq!(unresolved.category(), Category::Placement);
    assert_eq!(row.unavailable_codes(), ["placement.carrier-shared"]);
    assert_eq!(*row.status(), RowStatus::Unavailable);
}

#[test]
fn a_shared_surface_with_identity_and_non_finite_placement_is_order_independent() {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};

    let run = |failing_name: &str, identity_name: &str| {
        let (mut ir, surface) = seam_cut_side(Sense::Forward);
        let identity_body = BodyId::mint(format!("test:model:body#{identity_name}")).unwrap();
        let failing_body = BodyId::mint(format!("test:model:body#{failing_name}")).unwrap();
        ir.geometry.bodies[0].id = identity_body.clone();
        let shell_a = ir.geometry.shells[0].id.clone();
        ir.geometry.regions[0].body = identity_body.clone();
        ir.geometry.faces[0].shell = shell_a;

        let mut face_b = ir.geometry.faces[0].clone();
        let shell_b = ShellId::mint("test:model:shell#second").unwrap();
        let region_b = RegionId::mint("test:model:region#second").unwrap();
        face_b.id = cadmpeg_ir::ids::FaceId::mint("test:model:face#second").unwrap();
        face_b.shell = shell_b.clone();
        ir.geometry
            .shells
            .push(Shell::new(shell_b.clone(), region_b.clone()));
        ir.geometry.faces.push(face_b);
        ir.geometry
            .regions
            .push(Region::new(region_b, failing_body.clone(), vec![shell_b]));
        let shift_pos = Transform::affine([
            [1.0, 0.0, 0.0, 1.0e308],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        let shift_neg = Transform::affine([
            [1.0, 0.0, 0.0, -1.0e308],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        ir.geometry.bodies[0].transform = Some(shift_neg);
        ir.geometry.bodies.push(Body {
            transform: Some(shift_pos),
            ..Body::new(failing_body.clone(), BodyKind::Sheet)
        });

        let def_id = ProductDefinitionId::mint("test:model:product-definition#part").unwrap();
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Part);
        def.bodies = vec![identity_body, failing_body];
        let occ_id = OccurrenceId::mint("test:model:occurrence#inst").unwrap();
        ir.model.occurrences.push(Occurrence::new(
            occ_id.clone(),
            def_id.clone(),
            Some(shift_pos),
        ));
        let root_id = ProductDefinitionId::mint("test:model:product-definition#root").unwrap();
        let mut root = ProductDefinition::root(root_id, cadmpeg_ir::ExternalDocument::default());
        root.occurrences.push(occ_id.clone());
        ir.model.product_definitions.push(def);
        ir.model.product_definitions.push(root);
        ir.finalize();

        let report = measure(
            &ir,
            &Selection {
                occurrence: Some(occ_id),
                surfaces: vec![surface],
                ..Selection::default()
            },
        );
        report.surfaces()[0]
            .unresolved()
            .as_ref()
            .map(crate::value::Unavailable::reason)
    };
    let identity_first = run("b_fail", "a_id");
    let failing_first = run("a_fail", "b_id");
    assert_eq!(identity_first, failing_first);
    assert!(matches!(
        identity_first,
        Some(UnavailableReason::PlacementCarrierShared | UnavailableReason::PlacementNonFinite)
    ));
}

fn with_unused_plane() -> (CadIr, SurfaceId) {
    let (mut ir, _) = seam_cut_side(Sense::Forward);
    let mut builder_surface = ir.geometry.surfaces[0].clone();
    builder_surface.id = SurfaceId::mint("test:model:surface#unused").expect("identity");
    builder_surface.geometry = cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("plane"),
        ),
    );
    let id = builder_surface.id.clone();
    ir.geometry.surfaces.push(builder_surface);
    ir.finalize();
    (ir, id)
}

#[test]
fn a_surface_no_face_uses_is_reported_as_stored() {
    let (mut ir, surface) = with_unused_plane();
    ir.geometry.bodies[0].transform = Some(
        Transform::affine([
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("translation"),
    );
    let row = surface_row(&ir, &surface);
    let CarrierParameters::Plane { origin, .. } = row.carrier().parameters() else {
        panic!("plane parameters");
    };
    assert_eq!(point(origin), [1.0, 2.0, 3.0]);
    assert!(row.faces().is_empty());
    assert!(row.bodies().is_empty());
    assert_eq!(*row.placement(), RowPlacement::Stored {});
}

fn offset_side() -> (CadIr, SurfaceId, SurfaceId) {
    let (mut ir, cylinder) = seam_cut_side(Sense::Forward);
    let offset = SurfaceId::mint("test:model:surface#offset").expect("identity");
    ir.geometry.surfaces.push(Surface::new(
        offset.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
    ));
    let definition = ParallelOffsetSurfaceConstruction::try_new(cylinder.clone(), 1.0, Some(false))
        .expect("finite distance");
    ir.geometry
        .add_procedural_surface(
            &offset,
            ProceduralSurface::new(
                ProceduralSurfaceId::mint("test:construction:offset_surface#offset")
                    .expect("identity"),
                ProceduralSurfaceDefinition::ParallelOffset(definition),
                None,
            ),
        )
        .expect("admitted construction");
    ir.geometry.faces[0].surface = offset.clone();
    ir.finalize();
    (ir, offset, cylinder)
}

#[test]
fn a_procedural_surface_row_states_why_it_has_no_parameters() {
    let (ir, offset, cylinder) = offset_side();
    let row = surface_row(&ir, &offset);
    assert!(matches!(
        row.carrier().parameters(),
        CarrierParameters::None {}
    ));
    let unresolved = row.unresolved().as_ref().expect("a reason");
    assert_eq!(
        unresolved.reason(),
        UnavailableReason::CarrierProceduralUnevaluated
    );
    assert_eq!(*row.status(), RowStatus::Unavailable);
    assert_eq!(row.faces(), &[ir.geometry.faces[0].id.as_str().to_owned()]);
    assert_eq!(*row.placement(), RowPlacement::Model {});

    let support = surface_row(&ir, &cylinder);
    assert!(support.faces().is_empty());
    assert_eq!(*support.placement(), RowPlacement::Stored {});
    let CarrierParameters::Cylinder { axis_point, .. } = support.carrier().parameters() else {
        panic!("cylinder parameters");
    };
    assert_eq!(point(axis_point), [0.0, 0.0, 0.0]);
}

#[test]
fn a_surface_outside_the_body_scope_is_refused() {
    let (ir, surface) = with_unused_plane();
    let ctx = crate::test_support::builders::service_context();
    let input = crate::session::MeasureInput {
        ir: &ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let refused = crate::session::Measurer::new(input, crate::session::MeasureOptions::default())
        .measure(
            &ctx,
            &Selection {
                bodies: vec![ir.geometry.bodies[0].id.clone()],
                surfaces: vec![surface],
                ..Selection::default()
            },
        );
    assert!(matches!(
        refused,
        Err(crate::session::MeasureError::OutsideScope { .. })
    ));
}
