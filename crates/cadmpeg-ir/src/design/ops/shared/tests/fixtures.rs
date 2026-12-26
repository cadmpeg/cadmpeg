// SPDX-License-Identifier: Apache-2.0
//! Leaf sample values and the strict round trip that the operation tests
//! share.

use std::collections::BTreeMap;
use std::fmt::Debug;

use cadmpeg_core::text::NonBlankString;

use crate::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, ConstructionKind, FrameValue,
    InputReference, InputRole, PlaneValue, PostStep, Relation, Subject,
};
use crate::design::dimension::Dimension;
use crate::design::ids::ParameterId;
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
};
use crate::math::Point3;
use crate::scalar::{
    Angle, FiniteReal, Fraction, Length, NonNegativeLength, NonNegativeReal, PositiveLength,
};
use crate::units::FinitePoint3;
use crate::units::UnitVector3;

pub(in crate::design::ops) fn id<T>(kind: &str, key: u32) -> T
where
    T: TryFrom<String>,
    T::Error: Debug,
{
    T::try_from(format!("test:design:{kind}#{key}")).unwrap()
}

pub(in crate::design::ops) fn text(value: &str) -> NonBlankString {
    NonBlankString::new(value).unwrap()
}

pub(in crate::design::ops) fn lit<T>(value: T) -> Dimension<T> {
    Dimension::Literal(value)
}

pub(in crate::design::ops) fn bound<T>(key: u32) -> Dimension<T> {
    Dimension::Parameter(id::<ParameterId>("parameter", key))
}

pub(in crate::design::ops) fn length(value: f64) -> Length {
    Length::new(value).unwrap()
}

pub(in crate::design::ops) fn angle(value: f64) -> Angle {
    Angle::new(value).unwrap()
}

pub(in crate::design::ops) fn positive(value: f64) -> PositiveLength {
    PositiveLength::new(value).unwrap()
}

pub(in crate::design::ops) fn nonnegative(value: f64) -> NonNegativeLength {
    NonNegativeLength::new(value).unwrap()
}

pub(in crate::design::ops) fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap()
}

pub(in crate::design::ops) fn nonnegative_real(value: f64) -> NonNegativeReal {
    NonNegativeReal::new(value).unwrap()
}

pub(in crate::design::ops) fn fraction(value: f64) -> Fraction {
    Fraction::new(value).unwrap()
}

pub(in crate::design::ops) fn point(x: f64, y: f64, z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3 { x, y, z }).unwrap()
}

pub(in crate::design::ops) fn named<O: MemberOrder>(pick: Picked) -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(vec![pick]).unwrap()),
        native: None,
    }
}

pub(in crate::design::ops) fn selection<O: MemberOrder>(key: u32) -> Selection<O> {
    named(Picked {
        target: PickTarget::SketchEntity(id("sketch-entity", key)),
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    })
}

pub(in crate::design::ops) fn unread<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Current,
        picks: Picks::Unread,
        native: None,
    }
}

pub(in crate::design::ops) fn construction<K: ConstructionKind>(
    resolved: Option<K::Value>,
) -> Construction<K> {
    let inputs = if resolved.is_some() {
        vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(selection(9))),
            value: None,
            reversed: None,
        }]
    } else {
        Vec::new()
    };
    Construction {
        inputs,
        after: vec![PostStep::Flip(lit(true))],
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }
}

pub(in crate::design::ops) fn point_construction() -> Construction<kinds::Point> {
    construction(Some(point(1.0, 2.0, 3.0)))
}

pub(in crate::design::ops) fn direction() -> Construction<kinds::Direction> {
    construction(Some(UnitVector3::X_AXIS))
}

pub(in crate::design::ops) fn axis() -> Construction<kinds::Axis> {
    construction(Some(AxisValue {
        origin: point(0.0, 0.0, 0.0),
        direction: UnitVector3::Z_AXIS,
    }))
}

pub(in crate::design::ops) fn plane() -> Construction<kinds::Plane> {
    construction(Some(PlaneValue {
        origin: point(0.0, 0.0, 5.0),
        normal: UnitVector3::Z_AXIS,
        x_axis: UnitVector3::X_AXIS,
    }))
}

pub(in crate::design::ops) fn frame() -> Construction<kinds::Frame> {
    construction(Some(FrameValue {
        origin: point(1.0, 2.0, 3.0),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    }))
}

pub(in crate::design::ops) fn native_options() -> NativeOptions {
    NativeOptions::from([(
        crate::codec_name!("codec:option"),
        NativeOption::Bool(lit(true)),
    )])
}
