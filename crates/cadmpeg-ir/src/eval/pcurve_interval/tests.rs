// SPDX-License-Identifier: Apache-2.0

use super::{
    break_fractions, periodic_coordinate, retain_distinct_finite, search_seeds,
    surface_parameter_domains,
};
use crate::document::CadIr;
use crate::geometry::nurbs::NurbsSurface;
use crate::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use crate::ids::SurfaceId;
use crate::index::ModelIndex;
use crate::math::{Point2, Point3};

fn model(surface: SurfaceGeometry) -> (CadIr, SurfaceId) {
    let id = SurfaceId::mint("test:model:surface#surface").expect("valid identity");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(id.clone(), surface));
    (ir, id)
}

fn seeds_on(surface: SurfaceGeometry, pcurve: &PcurveGeometry) -> Vec<f64> {
    let (ir, id) = model(surface);
    let index = ModelIndex::new_model_only(&ir);
    search_seeds(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &index,
        &id,
        &ir.geometry.surfaces[0].geometry,
        pcurve,
    )
    .expect("seed collection fits policy")
}

#[test]
fn wide_pcurve_domain_keeps_its_finite_midpoint_seed() {
    let pcurve = Pcurve {
        id: "test:model:pcurve#wide-domain".try_into().unwrap(),
        geometry: PcurveGeometry::Nurbs {
            nurbs: crate::geometry::pcurve::PcurveNurbs::new(
                1,
                vec![-f64::MAX, -f64::MAX, f64::MAX * 0.5, f64::MAX * 0.5],
                crate::geometry::pcurve::PcurveNurbsPoles::Polynomial {
                    points: vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
                },
                false,
            )
            .unwrap(),
        },
        metadata: PcurveMetadata::default(),
    };
    let plane =
        SurfaceGeometry::Solved(crate::test_support::xy_plane_at(Point3::new(0.0, 0.0, 0.0)));
    assert!(seeds_on(plane, &pcurve.geometry).contains(&(-f64::MAX * 0.25)));
}

#[test]
fn large_surface_domain_keeps_its_finite_midpoint_pcurve_seed() {
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            crate::geometry::nurbs::NurbsSurfaceAxis::new(
                1,
                vec![f64::MAX * 0.75, f64::MAX * 0.75, f64::MAX, f64::MAX],
                false,
            ),
            crate::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            crate::geometry::nurbs::NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                ],
                None,
            ),
            false,
        )
        .unwrap(),
    ));
    let pcurve = Pcurve {
        id: "test:model:pcurve#large-surface-domain".try_into().unwrap(),
        geometry: PcurveGeometry::Line(
            crate::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
            )
            .unwrap(),
        ),
        metadata: PcurveMetadata::default(),
    };
    let midpoint = (f64::MAX * 0.75).midpoint(f64::MAX);
    assert!(seeds_on(surface, &pcurve.geometry).contains(&midpoint));
}

fn nurbs_surface_leaf() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Nurbs(crate::test_support::nurbs::bilinear_surface(
        [0.0, 0.0, 1.0, 1.0],
        1.0,
        1.0,
    ))
}

fn placed_nurbs_surface(placements: usize) -> Result<SolvedSurfaceGeometry, &'static str> {
    let mut geometry = nurbs_surface_leaf();
    for _ in 0..placements {
        geometry = SolvedSurfaceGeometry::Transformed(crate::geometry::PlacedSurface::try_new(
            Box::new(geometry),
            crate::transform::Transform::identity(),
        )?);
    }
    Ok(geometry)
}

#[test]
fn surface_parameter_domains_stop_at_the_admitted_nesting_depth() {
    crate::test_support::depth::under_admitted_nesting(|ctx| {
        let accepted =
            placed_nurbs_surface(crate::geometry::MAX_GEOMETRY_NESTING).expect("admitted nesting");
        let (ir, id) = model(SurfaceGeometry::Solved(accepted));
        let index = ModelIndex::new_model_only(&ir);
        let domains =
            surface_parameter_domains(ctx, &index, &id, &ir.geometry.surfaces[0].geometry).unwrap();
        assert!(domains.iter().all(Option::is_some));

        assert_eq!(
            placed_nurbs_surface(crate::geometry::MAX_GEOMETRY_NESTING + 1),
            Err("PlacedSurface.basis nests past the admitted inline basis depth")
        );
    });
}

#[test]
fn pcurve_selection_keeps_interior_knots_and_seeds_in_a_wide_finite_domain() {
    let plane =
        SurfaceGeometry::Solved(crate::test_support::xy_plane_at(Point3::new(0.0, 0.0, 0.0)));
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![-f64::MAX, -f64::MAX, 0.0, f64::MAX, f64::MAX],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(2.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap(),
    };
    assert_eq!(break_fractions(&pcurve, [-f64::MAX, f64::MAX]), vec![0.5]);
    let seeds = seeds_on(plane, &pcurve);
    assert!(seeds
        .iter()
        .any(|seed| (seed / f64::MAX + 0.5).abs() < f64::EPSILON));
    assert!(seeds.iter().all(|seed| seed.is_finite()));
}

#[test]
fn periodic_surface_selection_keeps_quarter_seeds_across_a_wide_domain() {
    let max = f64::MAX;
    let surface = crate::geometry::nurbs::NurbsSurface::from_lanes(
        crate::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![-max, -max, max, max], true),
        crate::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        crate::geometry::nurbs::NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("wide periodic surface");
    let pcurve = PcurveGeometry::Line(
        crate::geometry::pcurve::LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0))
            .expect("line pcurve"),
    );
    let seeds = seeds_on(
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
        &pcurve,
    );
    assert!(seeds
        .iter()
        .any(|seed| (seed / max + 0.5).abs() <= 8.0 * f64::EPSILON));
    assert!(seeds
        .iter()
        .any(|seed| (seed / max - 0.5).abs() <= 8.0 * f64::EPSILON));
}

#[test]
fn a_periodic_seed_lies_inside_a_domain_that_does_not_start_at_zero() {
    assert_eq!(periodic_coordinate([1.0, 3.0], 0.25), Some(1.5));
}

#[test]
fn seed_dedupe_keeps_first_finite_occurrences_in_linear_time() {
    let mut seeds = vec![-0.0, 1.0, f64::NAN, 0.0, f64::INFINITY, 2.0, 1.0];
    retain_distinct_finite(&mut seeds);
    assert_eq!(seeds.len(), 3);
    assert!(seeds[0] == 0.0 && seeds[0].is_sign_negative());
    assert_eq!(seeds[1..], [1.0, 2.0]);

    let count = 1 << 20;
    let mut seeds = (0..count)
        .map(|index| f64::from(index % (count / 2)))
        .collect::<Vec<_>>();
    retain_distinct_finite(&mut seeds);
    assert_eq!(seeds, (0..count / 2).map(f64::from).collect::<Vec<_>>());
}
