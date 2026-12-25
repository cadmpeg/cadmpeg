// SPDX-License-Identifier: Apache-2.0
//! The side of its axis on which the profile of a revolve lies.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

use super::super::{profile_of_selection, towards_normal};
use super::{revolution, revolve_of, Slot};

#[test]
fn a_construction_curve_shows_no_side_of_the_axis() {
    let result = revolution(2.0, Slot::Dim(FRAC_PI_2), [0.0; 3]);
    let revolve = revolve_of(&result);
    let axis = revolve.axis.as_ref().unwrap().resolved.as_ref().unwrap();
    let mut ir = result.ir().clone();
    let mut mark = ir.design.sketch_entities[0].clone();
    let sketch = mark.sketch.clone();
    mark.id = SketchEntityId::mint("solidedge:test:sketch-entity#mark").unwrap();
    let at = |v| FinitePoint2::new(Point2::new(-10.0, v)).unwrap();
    mark.definition = EntityDefinition::Free(PlanarCurve::Line {
        start: at(0.0),
        end: at(20.0),
    });
    let mut side = |construction| {
        mark.construction = construction;
        ir.design.sketch_entities.truncate(1);
        ir.design.sketch_entities.push(mark.clone());
        let profile = profile_of_selection(&ir, &sketch, &revolve.profile).unwrap();
        towards_normal(axis, &profile, false)
    };
    assert_eq!(side(Some(true)), Ok(-1.0));
    assert!(side(None).is_err());
}
