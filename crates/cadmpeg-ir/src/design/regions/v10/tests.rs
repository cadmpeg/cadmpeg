// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::nonblank_literal;

use crate::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve, SketchEntity};
use crate::design::regions::{Arrangement, Bounds, Projected, Slot, TrimmedUse};
use crate::design::selection::SketchRegion;
use crate::features::profiles::SketchProfileBoundaryUse;
use crate::geometry::procedural_curves::DirectedParameterRange;
use crate::math::portable::Portable;
use crate::scalar::{Angle, Length};
use crate::sketches::{self, EllipseRadii, SketchGeometry, SketchGeometryDefinition as Definition};

/// Agreement of two box ends that the same arithmetic reaches.
const EPS_TEST_BOX_MM: f64 = 1.0e-9;

/// The entity of the earlier model that states the same curve.
fn earlier(entity: &SketchEntity<Planar>) -> sketches::SketchEntity {
    let curve = match &entity.definition {
        EntityDefinition::Free(curve) => Some(curve),
        EntityDefinition::Defined { solved, .. } => solved.as_ref(),
    };
    let length = |value: f64| Length::new(value).expect("length");
    let definition = match curve {
        Some(PlanarCurve::Point(position)) => Some(Definition::Point {
            position: position.get(),
        }),
        Some(PlanarCurve::Line { start, end }) => Some(Definition::Line {
            start: start.get(),
            end: end.get(),
        }),
        Some(PlanarCurve::Circle { center, radius }) => Some(Definition::Circle {
            center: center.get(),
            radius: length(radius.get()),
        }),
        Some(PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        }) => Some(Definition::Arc {
            center: center.get(),
            radius: length(radius.get()),
            start_angle: *start,
            end_angle: *end,
        }),
        Some(PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range,
        }) => {
            let [cos, sin] = major.get();
            Some(Definition::Ellipse {
                center: center.get(),
                major_angle: Angle::new(sin.portable_atan2(cos)).expect("angle"),
                radii: EllipseRadii {
                    major_radius: length(radii[0].get()),
                    minor_radius: length(radii[1].get()),
                },
                bounds: *range,
            })
        }
        Some(PlanarCurve::Nurbs(curve)) => {
            return stated(entity, SketchGeometry::nurbs(curve.clone()));
        }
        Some(_) => None,
        None => None,
    };
    let geometry = match definition {
        Some(definition) => SketchGeometry::try_from(definition).expect("geometry"),
        None => SketchGeometry::native(nonblank_literal!("inventor:spline")),
    };
    stated(entity, geometry)
}

fn stated(entity: &SketchEntity<Planar>, geometry: SketchGeometry) -> sketches::SketchEntity {
    sketches::SketchEntity::new(entity.id.clone(), entity.sketch.clone(), geometry)
        .with_construction(entity.construction == Some(true))
}

fn arranged(entities: &[SketchEntity<Planar>]) -> Arrangement {
    let sketch = &entities.first().expect("entities").sketch;
    let entities = entities.iter().map(earlier).collect::<Vec<_>>();
    Arrangement::new(&entities, sketch).expect("arrangement")
}

/// Asserts that the same curves of the earlier model make the same
/// arrangement.
pub(in crate::design::regions) fn assert_same(
    entities: &[SketchEntity<Planar>],
    arrangement: &Arrangement,
) {
    let other = arranged(entities);
    assert_eq!(arrangement.curves, other.curves);
    assert_eq!(arrangement.entities, other.entities);
    let slots = |found: &Arrangement| {
        found
            .slots
            .iter()
            .map(|(id, slot)| {
                let kind = match slot {
                    Slot::Curve(index) => format!("curve {index}"),
                    Slot::Construction => "construction".to_owned(),
                    Slot::Point => "point".to_owned(),
                    Slot::Unread => "unread".to_owned(),
                };
                (id.clone(), kind)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(slots(arrangement), slots(&other));
    assert_eq!(arrangement.unread.len(), other.unread.len());
    for (found, wanted) in arrangement.unread.iter().zip(&other.unread) {
        assert_eq!(found.open, wanted.open);
        let ends = |bounds: Option<Bounds>| {
            bounds.map(|found| [found.low.u, found.low.v, found.high.u, found.high.v])
        };
        match (ends(found.bounds), ends(wanted.bounds)) {
            (Some(found), Some(wanted)) => {
                for (found, wanted) in found.into_iter().zip(wanted) {
                    assert!(
                        (found - wanted).abs() <= EPS_TEST_BOX_MM,
                        "{found} against {wanted}"
                    );
                }
            }
            (found, wanted) => assert_eq!(found, wanted),
        }
    }
    for index in 0..arrangement.curves.len() {
        assert_eq!(arrangement.cuts(index), other.cuts(index));
        assert_eq!(arrangement.pieces(index), other.pieces(index));
    }
    match (arrangement.faces(), other.faces()) {
        (Ok(found), Ok(wanted)) => assert_eq!(found.faces(), wanted.faces()),
        (found, wanted) => assert_eq!(found.err(), wanted.err()),
    }
}

/// Asserts that the same uses of the earlier model map onto the same region.
pub(in crate::design::regions) fn assert_same_region<U>(
    entities: &[SketchEntity<Planar>],
    outer: &[U],
    holes: &[Vec<U>],
    region: &Projected<SketchRegion>,
) where
    for<'a> &'a U: Into<TrimmedUse<'a>>,
{
    let ring = |ring: &[U]| {
        ring.iter()
            .map(|usage| {
                let usage: TrimmedUse<'_> = usage.into();
                SketchProfileBoundaryUse {
                    entity: usage.entity.clone(),
                    parameter_range: DirectedParameterRange::new(usage.interval).expect("range"),
                    reversed: usage.reversed,
                }
            })
            .collect::<Vec<_>>()
    };
    let holes = holes.iter().map(|hole| ring(hole)).collect::<Vec<_>>();
    let found = arranged(entities).region::<SketchProfileBoundaryUse, _>(&ring(outer), &holes);
    assert_eq!(&found, region);
}
