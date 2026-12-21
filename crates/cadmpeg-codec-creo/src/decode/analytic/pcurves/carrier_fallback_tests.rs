use super::transfer_analytic_pcurve_carriers;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};

#[test]
fn sampled_intersection_disagreement_keeps_legacy_linear_fallback() {
    let surface = |id: u32, geometry: SolvedSurfaceGeometry| Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(geometry),
        source_object: None,
    };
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
        SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("unit cylinder fixture"),
        ),
    );
    let sphere = surface(
        11,
        SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                sphere_radius,
            )
            .expect("sphere fixture"),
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
