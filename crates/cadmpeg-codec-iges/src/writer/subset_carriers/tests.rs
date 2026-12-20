// SPDX-License-Identifier: Apache-2.0
//! Which carriers of subset constructions the pass bounds.

use std::borrow::Cow;

use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::CadIr;

use super::bound_subset_carriers;

fn curve_id(key: &str) -> CurveId {
    CurveId::try_from(format!("test:model:curve#{key}")).expect("identity grammar")
}

fn construction_id() -> ProceduralCurveId {
    ProceduralCurveId::try_from("test:model:construction#cut".to_owned()).expect("identity grammar")
}

/// A document with the line `cut.source` along x, and the curve `cut`, its
/// subset over `[2, 5]` carried by the subset's local cache with no
/// interval.
fn subset() -> (CadIr, CurveId) {
    let mut ir = CadIr::empty();
    let source_id = curve_id("cut.source");
    let source = SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
            .expect("a line"),
    );
    let subset = SubsetCurveConstruction::try_new(source_id.clone(), [2.0, 5.0], true, None)
        .expect("a subset of the source");
    let cache = subset.local_cache(&source).expect("a local cache");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: source_id,
        geometry: CurveGeometry::Solved(source),
        source_object: None,
    });
    let id = curve_id("cut");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: id.clone(),
        geometry: CurveGeometry::Solved(cache),
        source_object: None,
    });
    ir.geometry
        .add_procedural_curve(
            &id,
            ProceduralCurve::new(construction_id(), ProceduralCurveDefinition::Subset(subset)),
        )
        .expect("the construction defines the curve");
    (ir, id)
}

fn carrier<'a>(ir: &'a mut CadIr, id: &CurveId) -> &'a mut Curve {
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == *id)
        .expect("the carrier")
}

#[test]
fn the_local_cache_runs_from_zero_over_the_subset_length() {
    let (ir, id) = subset();
    let Cow::Owned(bounded) = bound_subset_carriers(&ir) else {
        panic!("the pass bounds the carrier");
    };
    let range = bounded
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == id)
        .and_then(|curve| curve.parameter_range);
    assert_eq!(range, IncreasingParameterInterval::new([0.0, 3.0]));
}

#[test]
fn a_cache_other_than_the_local_cache_stays_unbounded() {
    let (mut ir, id) = subset();
    let CurveGeometry::Procedural { cache, .. } = &mut carrier(&mut ir, &id).geometry else {
        panic!("the construction owns the carrier");
    };
    *cache = Some(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 1.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
            .expect("a line"),
    ));
    assert_eq!(
        ir.geometry.procedural_curve_owner(&construction_id()),
        Some(&id)
    );
    assert!(matches!(bound_subset_carriers(&ir), Cow::Borrowed(_)));
}

#[test]
fn a_stated_interval_is_kept() {
    let (mut ir, id) = subset();
    carrier(&mut ir, &id).parameter_range = IncreasingParameterInterval::new([2.0, 5.0]);
    assert!(matches!(bound_subset_carriers(&ir), Cow::Borrowed(_)));
}

#[test]
fn a_construction_with_two_carriers_bounds_neither() {
    let (mut ir, id) = subset();
    let mut second = carrier(&mut ir, &id).clone();
    second.id = curve_id("cut.copy");
    ir.geometry.curves.push(second);
    assert_eq!(ir.geometry.procedural_curve_owner(&construction_id()), None);
    assert!(matches!(bound_subset_carriers(&ir), Cow::Borrowed(_)));
}

#[test]
fn the_directrix_of_an_extrusion_stays_unbounded() {
    let (mut ir, id) = subset();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        ProceduralSurfaceId::try_from("test:model:procedural#sweep".to_owned())
            .expect("identity grammar"),
        ProceduralSurfaceDefinition::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                id,
                Some([0.0, 1.0]),
                Vector3::new(0.0, 0.0, 1.0),
                None,
                None,
            )
            .expect("an extrusion"),
        ),
        None,
    ));
    assert!(matches!(bound_subset_carriers(&ir), Cow::Borrowed(_)));
}
