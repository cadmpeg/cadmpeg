// SPDX-License-Identifier: Apache-2.0
//! Coordinates and placement frames of the `STEP_DATA` feature model, in
//! millimetres, and the records that state them.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::part21::{Part21, Value};
use crate::units::CM_TO_MM;

pub(crate) type Vec2 = [f64; 2];
pub(crate) type Vec3 = [f64; 3];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Frame {
    pub(crate) origin: Vec3,
    pub(crate) x: Vec3,
    pub(crate) y: Vec3,
    pub(crate) z: Vec3,
}

/// The numbers at attribute 1 of the record `id` of the class `entity`.
pub(crate) fn numbers<const N: usize>(part: &Part21, id: u32, entity: &str) -> Option<[f64; N]> {
    let list = part.of(id, entity)?.arg(1)?.as_list()?;
    let values: Vec<f64> = list.iter().map(Value::as_real).collect::<Option<_>>()?;
    values.try_into().ok()
}

pub(crate) fn point<const N: usize>(part: &Part21, id: u32) -> Option<[f64; N]> {
    numbers(part, id, "CARTESIAN_POINT").map(|at| at.map(|value| value * CM_TO_MM))
}

pub(crate) fn direction<const N: usize>(part: &Part21, id: u32) -> Option<[f64; N]> {
    numbers(part, id, "DIRECTION")
}

/// The origin and the direction of the `AXIS1_PLACEMENT` `id`.
pub(crate) fn axis(part: &Part21, id: u32) -> Option<(Vec3, Vec3)> {
    let placement = part.of(id, "AXIS1_PLACEMENT")?;
    Some((
        point(part, placement.arg(1)?.as_ref()?)?,
        direction(part, placement.arg(2)?.as_ref()?)?,
    ))
}

/// The origin, the normal and, where it reads, the reference direction of the
/// placement of the `PLANE` `id`.
pub(crate) fn plane(part: &Part21, id: u32) -> Option<(Vec3, Vec3, Option<Vec3>)> {
    let plane = part.of(id, "PLANE")?;
    let placement = part.of(plane.arg(1)?.as_ref()?, "AXIS2_PLACEMENT_3D")?;
    Some((
        point(part, placement.arg(1)?.as_ref()?)?,
        direction(part, placement.arg(2)?.as_ref()?)?,
        placement
            .arg(3)
            .and_then(Value::as_ref)
            .and_then(|id| direction(part, id)),
    ))
}

#[cfg(test)]
mod tests {
    use super::{axis, direction, plane, point};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    #[test]
    fn placements_read_in_millimetres_and_a_wrong_class_or_count_does_not() {
        let text = b"DATA;
#1=PLANE('',#2);
#2=AXIS2_PLACEMENT_3D('',#3,#4,#5);
#3=CARTESIAN_POINT('',(1.,2.,3));
#4=DIRECTION('',(0.,0.,1.));
#5=DIRECTION('',(1.,0.,0.));
#6=AXIS1_PLACEMENT('',#3,#4);
#7=PLANE('',#8);
#8=AXIS2_PLACEMENT_3D('',#3,#4,$);
ENDSEC;";
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let part = crate::part21::parse(&ctx, text).unwrap();
        let (origin, z, x) = ([10.0, 20.0, 30.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        assert_eq!(point(&part, 3), Some(origin));
        assert_eq!(point::<2>(&part, 3), None);
        assert_eq!(point::<3>(&part, 4), None);
        assert_eq!(direction(&part, 4), Some(z));
        assert_eq!(axis(&part, 6), Some((origin, z)));
        assert_eq!(plane(&part, 1), Some((origin, z, Some(x))));
        assert_eq!(plane(&part, 7), Some((origin, z, None)));
        assert_eq!(plane(&part, 6), None);
    }
}
