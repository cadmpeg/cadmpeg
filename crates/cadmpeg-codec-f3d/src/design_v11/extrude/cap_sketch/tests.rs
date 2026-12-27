// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_f3d_native::records::feature::extrude::cap_profile::{
    DesignExtrudeCapCurve, DesignExtrudeCapProfile,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignScopePayloadMut,
};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::FinitePoint2;

fn along(curve: PlanarCurve) -> DesignExtrudeCapCurve {
    DesignExtrudeCapCurve {
        curve,
        reversed: false,
    }
}

fn circle(radius: f64) -> PlanarCurve {
    PlanarCurve::Circle {
        center: FinitePoint2::ZERO,
        radius: PositiveLength::try_from(radius).unwrap(),
    }
}

fn line(from: f64, to: f64) -> PlanarCurve {
    let point = |u| FinitePoint2::new(Point2::new(u, u * u)).unwrap();
    PlanarCurve::Line {
        start: point(from),
        end: point(to),
    }
}

fn scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::Extrude,
        10,
    )
    .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope")
    };
    *payload = Some(DesignExtrudeScope {
        extrude_cap_profile: Some(DesignExtrudeCapProfile {
            origin: Point3::new(0.0, 0.0, 4.0),
            normal: Vector3::new(0.0, 0.0, 1.0),
            u_axis: Vector3::new(1.0, 0.0, 0.0),
            regions: vec![
                DesignExtrudeCapRegion {
                    outer: vec![along(circle(5.0))],
                    holes: vec![
                        vec![DesignExtrudeCapCurve {
                            curve: circle(1.0),
                            reversed: true,
                        }],
                        vec![along(circle(2.0))],
                    ],
                },
                DesignExtrudeCapRegion {
                    outer: [(7.0, 8.0), (8.0, 9.0), (9.0, 7.0)]
                        .map(|(from, to)| along(line(from, to)))
                        .to_vec(),
                    holes: Vec::new(),
                },
            ],
        }),
        ..DesignExtrudeScope::default()
    });
    scope
}

#[test]
fn each_region_picks_its_own_curves_of_the_owned_sketch() {
    let scope = scope();
    let owner = crate::record_ids::neutral_feature_id(&scope);
    let (sketch, entities) = owned(&scope, &owner).unwrap();
    assert_eq!(sketch.owner, owner);
    let Picks::Named(picks) = profile(&scope).unwrap().picks else {
        panic!("named picks")
    };
    let curves = picks
        .as_slice()
        .iter()
        .map(|pick| {
            let PickTarget::SketchRegion { sketch: of, region } = &pick.target else {
                panic!("a region")
            };
            assert_eq!(*of, sketch.id);
            std::iter::once(&region.outer)
                .chain(&region.holes)
                .map(|ring| {
                    ring.iter()
                        .map(|usage| {
                            let at = entities
                                .iter()
                                .position(|entity| entity.id == usage.entity)
                                .unwrap();
                            assert_eq!(usage.reversed, Some(at == 1));
                            at
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        curves,
        [vec![vec![0], vec![1], vec![2]], vec![vec![3, 4, 5]]]
    );
    let EntityDefinition::Free(third) = &entities[2].definition else {
        panic!("a free curve")
    };
    assert_eq!(*third, circle(2.0));
}

#[test]
fn a_scope_without_a_cap_profile_owns_no_sketch() {
    let mut scope = scope();
    scope.extrude_mut().unwrap().extrude_cap_profile = None;
    assert!(profile(&scope).is_none());
    let owner = crate::record_ids::neutral_feature_id(&scope);
    assert!(owned(&scope, &owner).is_none());
}
