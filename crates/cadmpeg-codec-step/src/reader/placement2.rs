// SPDX-License-Identifier: Apache-2.0
//! `AXIS2_PLACEMENT_2D` and the two-dimensional records that it names.

use cadmpeg_ir::scalar::HypotDirection2;

use super::{named_parameter, ValueExt};
use crate::parse::{Exchange, RawRecord, Value};

#[derive(Clone, Copy)]
pub(super) struct Placement2 {
    pub(super) origin: [f64; 2],
    pub(super) x_axis: [f64; 2],
}

impl Placement2 {
    pub(super) fn is_frame(self) -> bool {
        self.origin == [0.0, 0.0] && self.x_axis == [1.0, 0.0]
    }
}

pub(super) fn placement2_references(record: &RawRecord) -> Option<(u64, Option<u64>)> {
    let location = named_parameter(record, "AXIS2_PLACEMENT_2D", 1)?.reference()?;
    let direction = match named_parameter(record, "AXIS2_PLACEMENT_2D", 2) {
        Some(Value::Omitted) | None => None,
        Some(value) => Some(value.reference()?),
    };
    Some((location, direction))
}

pub(super) fn resolve_placement2<P>(
    record: &RawRecord,
    point: impl FnOnce(u64) -> Option<P>,
    direction_of: impl FnOnce(u64) -> Option<HypotDirection2>,
) -> Option<(P, HypotDirection2)> {
    let (location, x_axis) = placement2_references(record)?;
    let origin = point(location)?;
    let x_axis = match x_axis {
        Some(x_axis) => direction_of(x_axis)?,
        None => HypotDirection2::X_AXIS,
    };
    Some((origin, x_axis))
}

pub(super) fn pair2(record: &RawRecord, entity: &str) -> Option<[f64; 2]> {
    match named_parameter(record, entity, 1)?.list()? {
        [x, y] => Some([x.typed_number()?, y.typed_number()?]),
        _ => None,
    }
}

pub(super) fn direction2_of(record: &RawRecord) -> Option<HypotDirection2> {
    HypotDirection2::normalized_with_length(pair2(record, "DIRECTION")?)
        .map(|(direction, _)| direction)
}

pub(super) fn placement2(exchange: &Exchange, id: u64, unit: f64) -> Option<Placement2> {
    let (origin, x_axis) = resolve_placement2(
        exchange.records().get(id)?,
        |location| point2(exchange, location, unit),
        |x_axis| direction2_of(exchange.records().get(x_axis)?),
    )?;
    Some(Placement2 {
        origin,
        x_axis: x_axis.get(),
    })
}

pub(super) fn point2(exchange: &Exchange, id: u64, unit: f64) -> Option<[f64; 2]> {
    let [x, y] = pair2(exchange.records().get(id)?, "CARTESIAN_POINT")?;
    Some([x * unit, y * unit])
}

pub(super) fn direction2(exchange: &Exchange, id: u64) -> Option<[f64; 2]> {
    direction2_of(exchange.records().get(id)?).map(HypotDirection2::get)
}

#[cfg(test)]
mod tests {
    use super::placement2;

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
