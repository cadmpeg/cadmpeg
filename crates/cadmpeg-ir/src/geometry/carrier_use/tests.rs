// SPDX-License-Identifier: Apache-2.0

use super::{
    drop_unused_carriers, reach_named_carriers, Carrier, CarrierArena, DroppedCarrier, ReachedIds,
};
use crate::document::CadIr;
use crate::ids::Identity;
use crate::test_support::with_depth_limit;
use crate::topology::{CoedgeUseCurve, ParameterInterval};

const DEPTH: u64 = 64;

fn dropped(ir: &mut CadIr, starts: impl Fn(Carrier<'_>) -> bool) -> Vec<DroppedCarrier> {
    with_depth_limit(DEPTH, |ctx| drop_unused_carriers(ctx, ir, &[], starts))
        .expect("the reference walk stays within its nesting limit")
}

/// The unit cube, and beside it a surface that sums two curves.
fn cube_beside_a_sum_surface() -> CadIr {
    let mut ir = crate::examples::unit_cube().expect("the example builds");
    let sum = crate::examples::directed_subd_sum().expect("the example builds");
    ir.geometry.curves.extend(sum.geometry.curves);
    ir.geometry.surfaces.extend(sum.geometry.surfaces);
    ir.geometry
        .procedural_surfaces
        .extend(sum.geometry.procedural_surfaces);
    ir
}

#[test]
fn a_surface_takes_its_construction_and_the_curves_of_that_with_it() {
    let mut ir = cube_beside_a_sum_surface();
    let cube = crate::examples::unit_cube().expect("the example builds");
    let surface: Identity = ir.geometry.surfaces[cube.geometry.surfaces.len()]
        .id
        .clone()
        .into();
    let construction: Identity = ir.geometry.procedural_surfaces[0].id.clone().into();
    let removed = dropped(&mut ir, |carrier| matches!(carrier, Carrier::Surface(_)));
    assert_eq!(
        removed[..2],
        [
            DroppedCarrier {
                arena: CarrierArena::Surfaces,
                id: surface.clone(),
                freed_by: None,
            },
            DroppedCarrier {
                arena: CarrierArena::ProceduralSurfaces,
                id: construction.clone(),
                freed_by: Some(surface),
            },
        ]
    );
    assert_eq!(removed.len(), 4);
    for curve in &removed[2..] {
        assert_eq!(curve.arena, CarrierArena::Curves);
        assert_eq!(curve.freed_by.as_ref(), Some(&construction));
    }
    assert_eq!(ir.geometry, cube.geometry);
}

#[test]
fn a_construction_in_use_keeps_the_curves_it_names() {
    let mut ir = cube_beside_a_sum_surface();
    let surface = ir.geometry.surfaces.last().expect("a surface").id.clone();
    let curves = ir.geometry.curves.clone();
    ir.geometry.faces[0].surface = surface;
    let removed = dropped(&mut ir, |_| true);
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].arena, CarrierArena::Surfaces);
    assert_eq!(ir.geometry.curves, curves);
}

#[test]
fn a_curve_that_only_a_coedge_uses_stays() {
    let mut ir = cube_beside_a_sum_surface();
    let curve = ir.geometry.curves.last().expect("a curve").id.clone();
    ir.geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
        curve: curve.clone(),
        parameter_range: ParameterInterval::UNIT,
    });
    dropped(&mut ir, |_| true);
    assert_eq!(ir.geometry.curves.last().map(|kept| &kept.id), Some(&curve));
}

#[test]
fn a_parameter_curve_reaches_its_support_and_what_that_is_built_from() {
    use crate::geometry::pcurve::{
        LinePcurve, Pcurve, PcurveGeneralForm, PcurveGeometry, PcurveMetadata,
    };
    use crate::math::Point2;

    let mut ir = cube_beside_a_sum_surface();
    let cube = crate::examples::unit_cube().expect("the example builds");
    let pcurve = crate::ids::PcurveId::mint("test:model:pcurve#0").expect("identity grammar");
    let mut form = PcurveGeneralForm::new(None, None, None);
    form.support_surface = ir.geometry.surfaces.last().map(|sum| sum.id.clone());
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).expect("a direction"),
        ),
        metadata: PcurveMetadata::General { form },
    });
    let mut reached = ReachedIds::from_iter([pcurve.as_str()]);
    with_depth_limit(DEPTH, |ctx| {
        reach_named_carriers(ctx, &ir.geometry, &mut reached)
    })
    .expect("the reference walk stays within its nesting limit");
    let beside: ReachedIds<'_> = (ir.geometry.curves[cube.geometry.curves.len()..].iter())
        .map(|curve| curve.id.as_str())
        .chain((ir.geometry.surfaces.last()).map(|surface| surface.id.as_str()))
        .chain(
            ir.geometry
                .procedural_surfaces
                .iter()
                .map(|row| row.id.as_str()),
        )
        .chain([pcurve.as_str()])
        .collect();
    assert_eq!(reached, beside);
}
