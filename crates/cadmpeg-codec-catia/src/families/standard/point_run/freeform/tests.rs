// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;

use crate::families::standard::point_run::{decode, PointRunModel};
use crate::families::standard::records::StandardSurfaceRecord;
use crate::test_support::test_point_run::CylinderStore;

fn cylinder(radius: f64) -> SurfaceGeometry {
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("cylinder"),
    ))
}

/// The store of one cylinder whose `+y` face names `radius` by its tag.
fn bound_to(radius: f64) -> PointRunModel {
    let mut store = CylinderStore::new([0.0; 3]);
    store.freeform_side = true;
    let (main, surfaces) = CylinderStore::streams(&[store]);
    let mut model = decode(&main, &surfaces)
        .expect("valid identities")
        .expect("closed cylinder");
    let records = model.freeform_records();
    let [StandardSurfaceRecord::Freeform { tag, .. }] = records.as_slice() else {
        panic!("one freeform face");
    };
    let named = HashMap::from([(*tag, cylinder(radius))]);
    crate::test_support::with_service_context(|ctx| model.bind_freeform(ctx, &named))
        .expect("bind the named surface");
    model
}

#[test]
fn a_freeform_face_takes_the_surface_that_holds_its_triangles() {
    let model = bound_to(10.0);
    assert!(model.freeform.is_empty());
    assert_eq!(model.ir.geometry.surfaces[2].geometry, cylinder(10.0));
    assert_eq!(model.ir.geometry.faces[2].sense, Sense::Forward);
}

#[test]
fn a_named_surface_off_the_triangles_does_not_bind() {
    let model = bound_to(20.0);
    assert_eq!(model.freeform.len(), 1);
    assert!(matches!(
        model.ir.geometry.surfaces[2].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    ));
}
