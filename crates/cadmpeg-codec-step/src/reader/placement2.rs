// SPDX-License-Identifier: Apache-2.0
//! `AXIS2_PLACEMENT_2D` and the two-dimensional records that it names.

use cadmpeg_ir::units::HypotDirection2;

use super::{named_parameter, ValueExt};
use crate::parse::{Exchange, RawRecord, Value};

/// A placement on a plane.
#[derive(Clone, Copy)]
pub(super) struct Placement2 {
    pub(super) origin: [f64; 2],
    pub(super) x_axis: [f64; 2],
}

impl Placement2 {
    /// Whether these are the axes of the frame itself.
    pub(super) fn is_frame(self) -> bool {
        self.origin == [0.0, 0.0] && self.x_axis == [1.0, 0.0]
    }
}

/// The location that an `AXIS2_PLACEMENT_2D` names, and the direction of its
/// x axis where it states one.
pub(super) fn placement2_references(record: &RawRecord) -> Option<(u64, Option<u64>)> {
    let location = named_parameter(record, "AXIS2_PLACEMENT_2D", 1)?.reference()?;
    let direction = match named_parameter(record, "AXIS2_PLACEMENT_2D", 2) {
        Some(Value::Omitted) | None => None,
        Some(value) => Some(value.reference()?),
    };
    Some((location, direction))
}

/// The `AXIS2_PLACEMENT_2D` `id` with its origin scaled by `unit`.
pub(super) fn placement2(exchange: &Exchange, id: u64, unit: f64) -> Option<Placement2> {
    let (location, x_axis) = placement2_references(exchange.records().get(id)?)?;
    Some(Placement2 {
        origin: point2(exchange, location, unit)?,
        x_axis: match x_axis {
            Some(x_axis) => direction2(exchange, x_axis)?,
            None => HypotDirection2::X_AXIS.get(),
        },
    })
}

/// A two-dimensional `CARTESIAN_POINT` scaled by `unit`.
pub(super) fn point2(exchange: &Exchange, id: u64, unit: f64) -> Option<[f64; 2]> {
    let point = exchange.records().get(id)?;
    match named_parameter(point, "CARTESIAN_POINT", 1)?.list()? {
        [x, y] => Some([x.typed_number()? * unit, y.typed_number()? * unit]),
        _ => None,
    }
}

/// A two-dimensional `DIRECTION` of unit length.
pub(super) fn direction2(exchange: &Exchange, id: u64) -> Option<[f64; 2]> {
    let direction = exchange.records().get(id)?;
    match named_parameter(direction, "DIRECTION", 1)?.list()? {
        [x, y] => HypotDirection2::normalized_with_length([x.typed_number()?, y.typed_number()?])
            .map(|(direction, _)| direction.get()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::placement2;

    /// `ref_direction` is optional, and a value that is no direction is not
    /// an omitted one.
    #[test]
    fn a_placement_without_a_direction_has_the_first_axis_and_a_wrong_direction_has_none() {
        let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=CARTESIAN_POINT('',(1.,2.));#2=DIRECTION('',(0.,5.));#3=AXIS2_PLACEMENT_2D('',#1,#2);#4=AXIS2_PLACEMENT_2D('',#1,$);#5=AXIS2_PLACEMENT_2D('',#1,.T.);#6=DIRECTION('',(0.,0.));#7=AXIS2_PLACEMENT_2D('',#1,#6);ENDSEC;END-ISO-10303-21;";
        let (exchange, _) =
            crate::test_support::with_service_context(source, crate::parse::parse_inner)
                .expect("valid placements");
        let read = |id| {
            placement2(&exchange, id, 10.0).map(|placement| (placement.origin, placement.x_axis))
        };
        assert_eq!(read(3), Some(([10.0, 20.0], [0.0, 1.0])));
        assert_eq!(read(4), Some(([10.0, 20.0], [1.0, 0.0])));
        assert_eq!(read(5), None);
        assert_eq!(read(7), None);
    }
}
