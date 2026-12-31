// SPDX-License-Identifier: Apache-2.0
//! The operation of a flex.

use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::{Flex, FlexKind};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::sizes::{ANGLE, LENGTH};
use super::Reader;
use crate::carchive::flex::WalkedFlex;
use crate::history::literals::{half_unit, DisplayNumber};

/// The kind of a bend.
const BEND: u32 = 20200;
const NATIVE_TO_IR: f64 = 1000.0;
/// How far the axes by rows can lie from those by columns, and from a right-handed frame.
const EPS_FLEX_AXES: f64 = 1.0e-6;
/// How far a dimension can lie from the trim that the object stores, in millimetres.
const EPS_FLEX_TRIM_MM: f64 = 1.0e-6;
/// The decimal places of an angle that the history shows, in degrees.
const FLEX_ANGLE_PLACES: u32 = 2;

pub(super) fn flex(mut reader: Reader<'_>) -> FeatureOperation {
    let walked = reader.context.read.flex(reader.record).cloned();
    let Some(walked) = walked.filter(|flex| flex.kind == BEND) else {
        return super::body::flex(reader);
    };
    let kind = bend(&mut reader, &walked);
    let mut native_options = NativeOptions::new();
    let trims = walked.trims_m.map(|trims| {
        let mut inward = [None, None];
        let named = [
            ("D1", cadmpeg_ir::codec_name!("sldprt:trim_1")),
            ("D2", cadmpeg_ir::codec_name!("sldprt:trim_2")),
        ];
        for ((stored, trim), (dimension, name)) in trims.iter().zip(&mut inward).zip(named) {
            *trim = trim_inward(&mut reader, *stored, dimension, name, &mut native_options);
        }
        inward
    });
    if kind.is_none() || trims.is_none() {
        reader.unread("the deformation and the trim planes of a flex");
    }
    let frame = match frame(&walked) {
        Some(frame) => Construction::new(Vec::new(), Some(frame)),
        None => reader.unread_construction("the frame of a flex"),
    };
    let stored = reader.body_selection().cloned();
    FeatureOperation::Flex(Box::new(Flex {
        native_options,
        ..Flex::new(
            reader.bodies(stored.as_ref()),
            frame,
            trims.unwrap_or_default(),
            kind.unwrap_or(FlexKind::Native(cadmpeg_core::nonblank_literal!(
                "sldprt:flex"
            ))),
        )
    }))
}

/// The bend of `flex`, whose angle is that of `D0` where the dimension holds it.
fn bend(reader: &mut Reader<'_>, flex: &WalkedFlex) -> Option<FlexKind> {
    let angle = Angle::new(flex.angle)?;
    let radius = PositiveLength::new((flex.length_m * NATIVE_TO_IR / flex.angle).abs())?;
    let shown = reader.value("D0", &ANGLE, Angle::new);
    let shown = shown.and_then(|shown| shown.0);
    let held = shown
        .zip(half_unit(FLEX_ANGLE_PLACES))
        .is_some_and(|(shown, rounding)| {
            let number = shown.get().to_degrees();
            DisplayNumber { number, rounding }.shows(flex.angle.to_degrees())
        });
    let angle = if held {
        reader.bind("D0", &ANGLE, Some(angle))
    } else {
        Some(Dimension::Literal(angle))
    };
    Some(FlexKind::Bend {
        angle,
        radius: Some(Dimension::Literal(radius)),
    })
}

/// The trim of `stored` metres, by its dimension where that holds its size. A trim plane outside
/// the bodies has no trim inward, and `options` keeps its distance under `name`.
fn trim_inward(
    reader: &mut Reader<'_>,
    stored: f64,
    dimension: &str,
    name: CodecName,
    options: &mut NativeOptions,
) -> Option<Dimension<NonNegativeLength>> {
    let size = (stored * NATIVE_TO_IR).abs();
    let shown = reader.value(dimension, &LENGTH, Length::new);
    let shown = shown.and_then(|shown| shown.0);
    let held = shown.is_some_and(|shown| (shown.get() - size).abs() <= EPS_FLEX_TRIM_MM);
    if stored >= 0.0 {
        let trim = NonNegativeLength::new(size)?;
        return if held {
            reader.bind(dimension, &LENGTH, Some(trim))
        } else {
            Some(Dimension::Literal(trim))
        };
    }
    let outside = Length::new(size)?;
    let outside = if held {
        reader.bind(dimension, &LENGTH, Some(outside))?
    } else {
        Dimension::Literal(outside)
    };
    let outside = outside.opposite(Length::negated);
    options.insert(name, NativeOption::Length(outside));
    let feature = reader.feature.id.clone();
    if !reader.out.flex_trims.contains(&feature) {
        reader.out.flex_trims.push(feature);
    }
    None
}

/// The frame of `flex`: the axis of its bend is x, the normal of its trim planes z and that of
/// its neutral plane y. `None` where the rows and the columns of its axes give two frames.
fn frame(flex: &WalkedFlex) -> Option<FrameValue> {
    let [x, z, y] = flex.axes;
    let [columns_x, columns_z, columns_y] =
        [0, 1, 2].map(|column| [x[column], z[column], y[column]]);
    let near = |own: [f64; 3], other: [f64; 3]| {
        let mut parts = own.iter().zip(other);
        parts.all(|(own, other)| (own - other).abs() <= EPS_FLEX_AXES)
    };
    let cross = [
        z[1] * x[2] - z[2] * x[1],
        z[2] * x[0] - z[0] * x[2],
        z[0] * x[1] - z[1] * x[0],
    ];
    if !near(x, columns_x) || !near(z, columns_z) || !near(y, columns_y) || !near(cross, y) {
        return None;
    }
    let axis = |[x, y, z]: [f64; 3]| UnitVector3::normalized(Vector3::new(x, y, z));
    let [px, py, pz] = flex.origin_m.map(|value| value * NATIVE_TO_IR);
    Some(FrameValue {
        origin: FinitePoint3::new(Point3::new(px, py, pz))?,
        x_axis: axis(x)?,
        y_axis: axis(y)?,
        z_axis: axis(z)?,
    })
}
