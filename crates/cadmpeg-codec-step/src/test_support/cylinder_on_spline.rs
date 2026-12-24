// SPDX-License-Identifier: Apache-2.0
//! An intersection edge of a cylinder and a free-form surface.

use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::ParameterInterval;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;

/// Lays the first edge of `ir` on the intersection of a unit cylinder about the Z axis and the
/// bicubic spline surface `z = 0.3 x y`. The curve's coarse degree-one chart samples the
/// intersection. The linear tolerance is `1e-5`. `tag` names the added carriers.
pub(crate) fn attach_cylinder_on_spline_edge(ir: &mut CadIr, tag: &str) {
    ir.tolerances.linear = cadmpeg_ir::scalar::PositiveLength::new(1.0e-5).unwrap();
    let grid = [-2.0, -2.0 / 3.0, 2.0 / 3.0, 2.0];
    let spline = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            grid.iter()
                .map(|&x| {
                    grid.iter()
                        .map(|&y| Point3::new(x, y, 0.3 * x * y))
                        .collect()
                })
                .collect(),
            None,
        ),
        false,
    )
    .unwrap();
    let cylinder = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .unwrap();
    let mut add_surface = |name: &str, geometry: SolvedSurfaceGeometry| {
        let id = SurfaceId::mint(name).unwrap();
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
        id
    };
    let cyl_id = add_surface(
        &format!("test:model:surface#{tag}-cylinder"),
        SolvedSurfaceGeometry::Cylinder(cylinder),
    );
    let spline_id = add_surface(
        &format!("test:model:surface#{tag}-spline"),
        SolvedSurfaceGeometry::Nurbs(spline),
    );
    let segments = 8_u32;
    let on_both = |i: u32| {
        let t = 0.3 + 1.6 * f64::from(i) / f64::from(segments);
        Point3::new(t.cos(), t.sin(), 0.15 * (2.0 * t).sin())
    };
    let mut knots = vec![0.0];
    knots.extend((0..=segments).map(f64::from));
    knots.push(f64::from(segments));
    let chart =
        NurbsCurve::from_lanes(1, knots, (0..=segments).map(on_both).collect(), None, false)
            .unwrap();
    let curve_id = CurveId::mint(format!("test:model:curve#{tag}-intersection")).unwrap();
    let proc_id = ProceduralCurveId::mint(format!("test:model:procedural-curve#{tag}")).unwrap();
    let side = |surface| IntcurveSupportSide {
        surface: Some(surface),
        pcurve: None,
    };
    let context = IntcurveSupportContext::try_new(
        [side(cyl_id), side(spline_id)],
        [0.0, f64::from(segments)],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        proc_id.clone(),
        ProceduralCurveDefinition::Intersection {
            context,
            asm: None,
            cache: None,
        },
    ));
    ir.geometry.curves.push(Curve {
        id: curve_id.clone(),
        geometry: CurveGeometry::Procedural {
            construction: proc_id,
            cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        },
        parameter_range: None,
        source_object: None,
    });
    let edge = &mut ir.geometry.edges[0];
    edge.set_curve(Some(curve_id)).unwrap();
    edge.set_param_range(Some(
        ParameterInterval::new([0.0, f64::from(segments)]).unwrap(),
    ));
    let ends: Vec<_> = edge.vertices().cloned().collect();
    for (vertex_id, point) in ends.iter().zip([on_both(0), on_both(segments)]) {
        let point_id = ir
            .geometry
            .vertices
            .iter()
            .find(|v| v.id == *vertex_id)
            .unwrap()
            .point
            .clone();
        ir.geometry
            .points
            .iter_mut()
            .find(|p| p.id == point_id)
            .unwrap()
            .set_position(FinitePoint3::new(point).unwrap());
    }
}
