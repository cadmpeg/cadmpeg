// SPDX-License-Identifier: Apache-2.0
//! A first-order carrier walk states the point and first partials of the
//! second-order walk, bit for bit.

use crate::eval::admission::EvaluationAdmission;
use crate::eval::model_surface_partials_by_id;
use crate::eval::{model_surface_jet, SurfaceOrder};
use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::surface_payloads::OffsetSurfaceConstruction;
use crate::geometry::{ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use crate::ids::{ProceduralSurfaceId, SurfaceId};
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::units::FiniteVector3;
use crate::CadIr;

fn rational_bicubic() -> NurbsSurface {
    let knots = vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0];
    let points = (0..5)
        .map(|i| {
            (0..5)
                .map(|j| {
                    let (i, j) = (f64::from(i), f64::from(j));
                    Point3::new(
                        i.mul_add(2.5, 0.1 * j),
                        j.mul_add(1.75, -0.3 * i),
                        (i * j).mul_add(0.37, 1.0e3),
                    )
                })
                .collect()
        })
        .collect();
    let weights = (0..5)
        .map(|i| {
            (0..5)
                .map(|j| 1.0 + 0.125 * f64::from((i + 2 * j) % 3))
                .collect()
        })
        .collect();
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, knots.clone(), false),
        NurbsSurfaceAxis::new(3, knots, false),
        NurbsSurfaceLanes::new(points, Some(weights)),
        false,
    )
    .expect("rational bicubic fixture")
}

#[test]
fn first_order_walk_has_the_bits_of_the_second_order_walk() {
    let support = SurfaceId::mint("test:model:surface#support").expect("valid identity");
    let offset = SurfaceId::mint("test:model:surface#offset").expect("valid identity");
    let construction =
        ProceduralSurfaceId::mint("test:model:procedural#offset").expect("valid identity");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        Surface {
            id: support.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(rational_bicubic())),
            source_object: None,
        },
        Surface {
            id: offset.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            source_object: None,
        },
    ]);
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            support.clone(),
            FiniteReal::new(0.75).expect("finite distance"),
        )),
        None,
    ));
    let index = crate::index::ModelIndex::build(&ir);
    let bits = |vector: Vector3| [vector.x.to_bits(), vector.y.to_bits(), vector.z.to_bits()];
    let point = |point: Point3| bits(Vector3::new(point.x, point.y, point.z));
    for surface in [&support, &offset] {
        for step_u in 0..=24 {
            for step_v in 0..=24 {
                let u = f64::from(step_u) / 24.0;
                let v = f64::from(step_v) / 24.0;
                let first = model_surface_partials_by_id(
                    EvaluationAdmission::Standard,
                    &index,
                    surface,
                    u,
                    v,
                )
                .expect("first partials")
                .into_raw();
                let jet = EvaluationAdmission::Standard
                    .within_model(|admission| {
                        let order = SurfaceOrder::Second;
                        model_surface_jet(admission, &index, surface, u, v, order, None)
                    })
                    .expect("a point");
                let [du, dv] = FiniteVector3::raw_array(jet.first.expect("first partials"));
                assert_eq!(
                    [point(first.point), bits(first.du), bits(first.dv)],
                    [point(jet.point.get()), bits(du), bits(dv)],
                    "{surface:?} at ({u}, {v})"
                );
                // Those of an offset read the third partials of its support.
                assert_eq!(jet.second.is_ok(), *surface == support);
            }
        }
    }
}
