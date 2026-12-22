// SPDX-License-Identifier: Apache-2.0
//! Faces on an extrusion construction.

use cadmpeg_ir::geometry::legacy_cache::{CacheContract, FitTolerance, LegacyCache};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::revision_forms::{
    RevisionCacheForm, RevisionSurfaceForm, RevisionSurfaceParameterization,
};
use cadmpeg_ir::geometry::surface_payloads::{
    ExtrusionSurfaceConstruction, LinearSweepSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    PlacedSurface, ProceduralSurface, RecordBounds, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveI64;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT};

use super::super::{export, Chart, EdgeUses, Exporter};
use crate::brep::{AnalyticCurve, AnalyticSurface, Reference};

/// The record of a surface, its chart, and the analytic surfaces and
/// curves that the export holds after it.
type SideRecord = (Reference, Chart, Vec<AnalyticSurface>, Vec<AnalyticCurve>);

/// The bottom circle of [`solid_cylinder`].
fn bottom() -> CurveId {
    CurveId::mint("test:model:curve#bottom".to_owned()).expect("identity")
}

/// The sweep of the bottom circle up to the top of [`solid_cylinder`].
fn up() -> Vector3 {
    Vector3::new(0.0, 0.0, CYLINDER_HEIGHT)
}

/// [`solid_cylinder`] whose side surface is `definition`, with record
/// bounds `bounds`. The cylinder of the side is its solved cache when
/// `cached` is true.
fn side_on(
    definition: ProceduralSurfaceDefinition,
    bounds: Option<RecordBounds>,
    cached: bool,
) -> CadIr {
    let mut ir = solid_cylinder();
    let construction =
        ProceduralSurfaceId::mint("test:model:construction#side".to_owned()).expect("identity");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        bounds,
    ));
    let side = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id.as_str().ends_with("#side"))
        .expect("the side surface");
    let SurfaceGeometry::Solved(cylinder) = side.geometry.clone() else {
        panic!("the side is a solved cylinder");
    };
    side.geometry = SurfaceGeometry::Procedural {
        construction,
        cache: cached.then_some(cylinder),
    };
    ir
}

/// `ir` with `cache` as the solved cache of its procedural side surface.
fn with_side_cache(mut ir: CadIr, cache: SolvedSurfaceGeometry) -> CadIr {
    let side = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id.as_str().ends_with("#side"))
        .expect("the side surface");
    let SurfaceGeometry::Procedural { cache: slot, .. } = &mut side.geometry else {
        panic!("the side is procedural");
    };
    *slot = Some(cache);
    ir
}

/// The side cylinder of [`solid_cylinder`] stretched to twice its height,
/// which no similarity maps to a cylinder record.
fn stretched_side() -> SolvedSurfaceGeometry {
    let ir = solid_cylinder();
    let side = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str().ends_with("#side"))
        .expect("the side surface");
    let SurfaceGeometry::Solved(cylinder) = side.geometry.clone() else {
        panic!("the side is a solved cylinder");
    };
    let stretch = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ])
    .expect("finite");
    SolvedSurfaceGeometry::Transformed(
        PlacedSurface::try_new(Box::new(cylinder), stretch).expect("one placement"),
    )
}

/// An extrusion of the bottom circle along `direction`.
fn extrusion(
    interval: Option<[f64; 2]>,
    direction: Vector3,
    native_position: Option<Point3>,
    cache: Option<CacheContract<RevisionSurfaceForm>>,
) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::Extrusion(
        ExtrusionSurfaceConstruction::try_new(
            bottom(),
            interval,
            direction,
            native_position,
            cache,
        )
        .expect("extrusion"),
    )
}

/// An extrusion of the bottom circle up the side, with no interval and no
/// cache contract.
fn plain_extrusion() -> ProceduralSurfaceDefinition {
    extrusion(None, up(), None, None)
}

fn linear_sweep() -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::LinearSweep(
        LinearSweepSurfaceConstruction::try_new(bottom(), up()).expect("linear sweep"),
    )
}

/// A revision form whose directrix is not reversed.
fn revision_form() -> RevisionSurfaceForm {
    RevisionSurfaceForm {
        revision: PositiveI64::new(1).expect("positive revision"),
        support_bounds: [None; 4],
        reference_endpoints: [None; 2],
        second_endpoints: [None; 2],
        flags: vec![false],
        cache: RevisionCacheForm::Parameterization(RevisionSurfaceParameterization::default()),
        discontinuities: Default::default(),
        tail_flag: false,
        trailing_flags: Vec::new(),
    }
}

/// The record of the side surface of `ir`, its chart, and the analytic
/// surfaces and curves that the record writes.
fn side_record(ir: &CadIr) -> Option<SideRecord> {
    let index = ModelIndex::new_model_only(ir);
    let edge_uses = EdgeUses::default();
    let mut exporter = Exporter::new((&index, &edge_uses));
    let side = SurfaceId::mint("test:model:surface#side".to_owned()).expect("identity");
    let (reference, chart) = exporter.surface(&side)?;
    Some((
        reference,
        chart,
        exporter.brep.analytic_surfaces.clone(),
        exporter.brep.analytic_curves.clone(),
    ))
}

/// The count of faces of the body of `ir` that [`export`] writes with no
/// surface record, and whether the B-rep stays valid.
fn unwritten_faces(ir: &CadIr) -> (usize, bool) {
    let index = ModelIndex::new_model_only(ir);
    let mut tessellator =
        cadmpeg_tessellate::Tessellator::new(ir, cadmpeg_tessellate::Options::default());
    let exported = export(
        (&index, &EdgeUses::default()),
        &ir.geometry.bodies[0],
        &mut tessellator.batch(),
    )
    .expect("the body has faces");
    (exported.unwritten.faces, exported.brep.valid)
}

#[test]
fn an_extrusion_with_no_interval_form_or_cache_record_is_written_as_the_linear_sweep_is() {
    let sweep = side_record(&side_on(linear_sweep(), None, false)).expect("the sweep record");
    let legacy = CacheContract::Legacy {
        cache: LegacyCache::new(FitTolerance::try_new(1.0e-6).expect("tolerance")),
    };
    let bounds = RecordBounds::try_new([Some(0.0), Some(std::f64::consts::TAU), None, None])
        .expect("finite");
    for ir in [
        side_on(plain_extrusion(), None, false),
        side_on(plain_extrusion(), Some(bounds), false),
        side_on(
            extrusion(None, up(), Some(Point3::new(0.0, 0.0, 1.0)), None),
            None,
            false,
        ),
        side_on(extrusion(None, up(), None, Some(legacy)), None, false),
        with_side_cache(
            side_on(plain_extrusion(), None, false),
            SolvedSurfaceGeometry::Unknown { record: None },
        ),
    ] {
        assert_eq!(side_record(&ir).as_ref(), Some(&sweep));
        assert_eq!(unwritten_faces(&ir), (0, true));
    }
}

#[test]
fn an_extrusion_with_a_solved_cache_keeps_the_record_of_the_cache() {
    let cylinder = side_record(&solid_cylinder()).expect("the cylinder record");
    for ir in [
        side_on(plain_extrusion(), None, true),
        side_on(extrusion(Some([0.0, 1.0]), up(), None, None), None, true),
    ] {
        assert_eq!(side_record(&ir).as_ref(), Some(&cylinder));
    }
}

#[test]
fn an_extrusion_outside_the_linear_sweep_form_with_no_cache_record_has_no_surface_record() {
    let missing = ProceduralSurfaceDefinition::Extrusion(
        ExtrusionSurfaceConstruction::try_new(
            CurveId::mint("test:model:curve#missing".to_owned()).expect("identity"),
            None,
            up(),
            None,
            None,
        )
        .expect("extrusion"),
    );
    for ir in [
        side_on(extrusion(Some([0.0, 1.0]), up(), None, None), None, false),
        side_on(
            extrusion(
                None,
                up(),
                None,
                CacheContract::from_form(Some(revision_form())),
            ),
            None,
            false,
        ),
        side_on(
            extrusion(None, Vector3::new(0.0, 0.0, 0.0), None, None),
            None,
            false,
        ),
        side_on(missing, None, false),
        with_side_cache(side_on(plain_extrusion(), None, false), stretched_side()),
    ] {
        assert_eq!(side_record(&ir), None);
        assert_eq!(unwritten_faces(&ir), (1, false));
    }
}
