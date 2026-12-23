use super::transfer_analytic_pcurve_carriers;
use crate::test_support::cylinder_geometry;
use crate::test_support::model_surface;
use crate::test_support::sphere_geometry;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface};

#[test]
fn sampled_intersection_disagreement_keeps_legacy_linear_fallback() {
    let surface = |id: u32, geometry: SolvedSurfaceGeometry| model_surface(id, geometry);
    let transfer = |samples: Vec<[[f64; 2]; 2]>, surfaces: Vec<Surface>| {
        let mut scan = crate::test_support::empty_container_scan();
        scan.curves
            .two_chart_pcurves
            .push(crate::curve::TwoChartPcurveSamples {
                curve_id: 7,
                faces: [10, 11],
                samples,
                offset: 0,
            });
        let mut ir = CadIr::empty();
        ir.geometry.surfaces = surfaces;
        let mut losses = Vec::new();
        let transferred = crate::decode::with_service_context(|ctx| {
            transfer_analytic_pcurve_carriers(
                ctx,
                &scan,
                &mut ir,
                &mut cadmpeg_ir::AnnotationBuilder::new(),
                &mut losses,
                &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
            )
        })
        .expect("transfer sampled carriers");
        (transferred.len(), ir, losses)
    };
    let sphere_radius = 1.0 + 5.0e-10;
    let unit_cylinder = surface(
        10,
        cylinder_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0),
    );
    let sphere = surface(
        11,
        sphere_geometry(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            sphere_radius,
        ),
    );
    let height = (sphere_radius * sphere_radius - 1.0).sqrt();
    let sphere_latitude = (height / sphere_radius).asin();
    let samples: Vec<_> = [0.2_f64, 0.8, 1.4, 2.0, 2.6]
        .into_iter()
        .map(|angle| [[angle, height], [angle, sphere_latitude]])
        .collect();
    let (transferred, ir, losses) = transfer(samples, vec![unit_cylinder, sphere]);
    assert_eq!((transferred, losses.len()), (1, 0));
    assert!(matches!(
        &ir.geometry.curves[0].geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle))
            if (circle.radius().get() - 1.0).abs() < 1.0e-9
    ));
}
