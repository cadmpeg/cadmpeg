// SPDX-License-Identifier: Apache-2.0

use std::cmp::Ordering;
use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    DistanceAxis, Operand, Planar, RadialMeasure, SketchConstraint, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::numeric::planar::orientation;

use super::super::local_settings;
use super::super::parameters::{LengthValue, Parameters};
use super::{refuse, Curve};
use crate::builder::FcstdPropertyValue;
use crate::writer::synthesis::value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Selector {
    pub(super) geometry: i32,
    pub(super) position: i32,
}

const UNUSED: Selector = Selector {
    geometry: -2000,
    position: 0,
};

impl Selector {
    pub(super) fn new(index: usize, position: i32) -> Result<Self, CodecError> {
        Ok(Self {
            geometry: i32::try_from(index).map_err(|_| refuse("too many sketch entities"))?,
            position,
        })
    }
    pub(super) fn curve(self, geometry: &[Curve]) -> Option<&Curve> {
        if self.position != 0 {
            return None;
        }
        geometry.get(usize::try_from(self.geometry).ok()?)
    }
    fn point(self) -> Result<Self, CodecError> {
        if self.position == 0 {
            return Err(refuse("expected a point operand"));
        }
        Ok(self)
    }
    fn line(self, geometry: &[Curve]) -> Result<Self, CodecError> {
        if matches!(self.curve(geometry), Some(Curve::Line { .. }))
            || (self.position == 0 && matches!(self.geometry, -1 | -2))
        {
            Ok(self)
        } else {
            Err(refuse("expected a line operand"))
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Coincident,
    Horizontal,
    Vertical,
    Parallel,
    Tangent,
    Distance,
    DistanceX,
    DistanceY,
    Perpendicular,
    Radius,
    Equal,
    PointOnObject,
    Symmetric,
    Block,
    Diameter,
}

impl Kind {
    const fn code(self) -> u8 {
        match self {
            Self::Coincident => 1,
            Self::Horizontal => 2,
            Self::Vertical => 3,
            Self::Parallel => 4,
            Self::Tangent => 5,
            Self::Distance => 6,
            Self::DistanceX => 7,
            Self::DistanceY => 8,
            Self::Perpendicular => 10,
            Self::Radius => 11,
            Self::Equal => 12,
            Self::PointOnObject => 13,
            Self::Symmetric => 14,
            Self::Block => 17,
            Self::Diameter => 18,
        }
    }
}

#[derive(Debug)]
pub(super) struct Constraint {
    kind: Kind,
    first: Selector,
    second: Selector,
    third: Selector,
    value: Option<LengthValue>,
    name: String,
    orientation: i32,
    active: bool,
    label_distance: f64,
    label_position: f64,
    virtual_space: bool,
    visible: bool,
}

impl Constraint {
    pub(super) fn coincident(first: Selector, second: Selector) -> Self {
        Self {
            kind: Kind::Coincident,
            first,
            second,
            third: UNUSED,
            value: None,
            name: String::new(),
            orientation: 0,
            active: true,
            label_distance: 10.0,
            label_position: 0.0,
            virtual_space: false,
            visible: true,
        }
    }

    pub(super) fn expression(&self) -> Option<&String> {
        let value = self.value.as_ref()?;
        value.expression.as_ref().filter(|_| !value.driven)
    }
    pub(super) fn xml(&self) -> FcstdPropertyValue {
        let driven = self.value.as_ref().is_some_and(|value| value.driven);
        let values = vec![
            ("Name", self.name.clone()),
            ("MetaData", String::new()),
            ("Type", self.kind.code().to_string()),
            ("Orientation", self.orientation.to_string()),
            (
                "Value",
                self.value
                    .as_ref()
                    .map_or_else(|| "0".into(), |value| value.mm.to_string()),
            ),
            ("LabelDistance", self.label_distance.to_string()),
            ("LabelPosition", self.label_position.to_string()),
            ("IsDriving", u8::from(!driven).to_string()),
            ("IsInVirtualSpace", u8::from(self.virtual_space).to_string()),
            ("IsVisible", u8::from(self.visible).to_string()),
            ("IsActive", u8::from(self.active).to_string()),
            ("First", self.first.geometry.to_string()),
            ("FirstPos", self.first.position.to_string()),
            ("Second", self.second.geometry.to_string()),
            ("SecondPos", self.second.position.to_string()),
            ("Third", self.third.geometry.to_string()),
            ("ThirdPos", self.third.position.to_string()),
            (
                "ElementIds",
                format!(
                    "{} {} {}",
                    self.first.geometry, self.second.geometry, self.third.geometry
                ),
            ),
            (
                "ElementPositions",
                format!(
                    "{} {} {}",
                    self.first.position, self.second.position, self.third.position
                ),
            ),
        ];
        value("Constrain", &values, vec![])
    }
}

fn tangent(a: Option<&Curve>, b: Option<&Curve>) -> Result<i32, CodecError> {
    match (a, b) {
        (Some(Curve::Line { start, end, .. }), Some(Curve::Circle { center, .. }))
        | (Some(Curve::Circle { center, .. }), Some(Curve::Line { start, end, .. })) => {
            match orientation(start.get(), end.get(), center.get()) {
                Some(Ordering::Greater) => Ok(1),
                Some(Ordering::Less) => Ok(2),
                _ => Err(refuse("ambiguous tangent side")),
            }
        }
        (Some(Curve::Circle { .. }), Some(Curve::Circle { .. })) => Ok(0),
        _ => Err(refuse("tangent needs a circle and another curve")),
    }
}

pub(super) fn lower(
    record: &SketchConstraint<Planar>,
    parameters: &Parameters,
    selectors: &BTreeMap<&SketchEntityId, Selector>,
    geometry: &[Curve],
) -> Result<Constraint, CodecError> {
    let entity = |id: &SketchEntityId| {
        selectors
            .get(id)
            .copied()
            .ok_or_else(|| refuse(format!("unresolved sketch entity {id}")))
    };
    let operand = |op: &Operand<Planar>| match op {
        Operand::Entity(id) => entity(id),
        Operand::Frame(PrincipalEntity::XAxis) => Ok(Selector {
            geometry: -1,
            position: 0,
        }),
        Operand::Frame(PrincipalEntity::YAxis) => Ok(Selector {
            geometry: -2,
            position: 0,
        }),
        Operand::Frame(PrincipalEntity::Origin) => Ok(Selector {
            geometry: -1,
            position: 1,
        }),
        _ => Err(refuse("constraint requires external geometry")),
    };
    let mut out = Constraint::coincident(UNUSED, UNUSED);
    out.name = record.name.clone().unwrap_or_default();
    out.active = match record.active {
        None => true,
        Some(Dimension::Literal(value)) => value,
        _ => return Err(refuse("parameterized constraint activity")),
    };
    for (key, option) in local_settings(&record.source_settings) {
        match (key.as_str(), option) {
            ("fcstd:label_distance", NativeOption::Real(Dimension::Literal(v))) => {
                out.label_distance = v.get();
            }
            ("fcstd:label_position", NativeOption::Real(Dimension::Literal(v))) => {
                out.label_position = v.get();
            }
            ("fcstd:virtual_space", NativeOption::Bool(Dimension::Literal(v))) => {
                out.virtual_space = *v;
            }
            ("fcstd:visible", NativeOption::Bool(Dimension::Literal(v))) => out.visible = *v,
            _ => return Err(refuse(format!("unsupported constraint setting {key}"))),
        }
    }
    out.kind = match &record.relation {
        SketchRelation::Coincident { a, b } => {
            out.first = operand(a)?;
            out.second = operand(b)?;
            if out.first.position == 0 {
                std::mem::swap(&mut out.first, &mut out.second);
            }
            out.first.point()?;
            if out.second.position == 0 {
                Kind::PointOnObject
            } else {
                Kind::Coincident
            }
        }
        SketchRelation::Horizontal { a, b } | SketchRelation::Vertical { a, b } => {
            out.first = operand(a)?;
            if let Some(b) = b {
                out.first.point()?;
                out.second = operand(b)?.point()?;
            } else if !matches!(out.first.curve(geometry), Some(Curve::Line { .. })) {
                return Err(refuse("unary orientation needs a sketch line"));
            }
            if matches!(record.relation, SketchRelation::Horizontal { .. }) {
                Kind::Horizontal
            } else {
                Kind::Vertical
            }
        }
        SketchRelation::Parallel { a, b } | SketchRelation::Perpendicular { a, b } => {
            out.first = operand(a)?.line(geometry)?;
            out.second = operand(b)?.line(geometry)?;
            if out.first.geometry < 0 && out.second.geometry < 0 {
                return Err(refuse("line relation between frame axes"));
            }
            if matches!(record.relation, SketchRelation::Parallel { .. }) {
                Kind::Parallel
            } else {
                Kind::Perpendicular
            }
        }
        SketchRelation::Tangent {
            a,
            b,
            contact: None,
        } => {
            out.first = operand(a)?;
            out.second = operand(b)?;
            out.orientation = tangent(out.first.curve(geometry), out.second.curve(geometry))?;
            Kind::Tangent
        }
        SketchRelation::Equal { members } => {
            let [a, b] = members.as_slice() else {
                return Err(refuse("Equal needs two members"));
            };
            out.first = operand(a)?;
            out.second = operand(b)?;
            if !matches!(
                (out.first.curve(geometry), out.second.curve(geometry)),
                (Some(Curve::Line { .. }), Some(Curve::Line { .. }))
                    | (Some(Curve::Circle { .. }), Some(Curve::Circle { .. }))
            ) {
                return Err(refuse("Equal needs two lines or two circles"));
            }
            Kind::Equal
        }
        SketchRelation::Symmetric { a, b, about } => {
            out.first = operand(a)?.point()?;
            out.second = operand(b)?.point()?;
            out.third = operand(about)?;
            if out.third.position == 0 {
                out.third.line(geometry)?;
            }
            Kind::Symmetric
        }
        SketchRelation::Fixed { of } => {
            out.first = operand(of)?;
            if out.first.curve(geometry).is_none() {
                return Err(refuse("Block needs a whole sketch curve"));
            }
            Kind::Block
        }
        SketchRelation::Distance {
            a,
            b,
            along,
            doubled,
            sides,
            value,
        } => {
            if sides.is_some() {
                return Err(refuse("distance to a stated side of a circle"));
            }
            if doubled == &Some(true) {
                return Err(refuse("doubled sketch distance"));
            }
            out.first = operand(a)?.point()?;
            out.second = operand(b)?;
            let kind = match along {
                Some(DistanceAxis::Horizontal) => Kind::DistanceX,
                Some(DistanceAxis::Vertical) => Kind::DistanceY,
                Some(DistanceAxis::Aligned) | None => Kind::Distance,
                Some(DistanceAxis::Along(_)) => {
                    return Err(refuse("Along distance has no signed FreeCAD axis order"));
                }
            };
            if out.second.position == 0 && matches!(kind, Kind::Distance) {
                out.second.line(geometry)?;
            } else {
                out.second.point()?;
            }
            let distance = parameters.length(value)?;
            if matches!(kind, Kind::Distance) && distance.mm <= 0.0 {
                return Err(refuse("Distance needs a positive value"));
            }
            out.value = Some(distance);
            kind
        }
        SketchRelation::Radial { of, measure, value } => {
            out.first = entity(of)?;
            let radius = parameters.length(value)?;
            if !matches!(out.first.curve(geometry), Some(Curve::Circle { .. })) || radius.mm <= 0.0
            {
                return Err(refuse(
                    "radial dimension needs a circle and a positive value",
                ));
            }
            out.value = Some(radius);
            match measure {
                RadialMeasure::Radius => Kind::Radius,
                RadialMeasure::Diameter => Kind::Diameter,
                _ => return Err(refuse("elliptic radial dimension")),
            }
        }
        _ => {
            return Err(refuse(format!(
                "unsupported relation on constraint {}",
                record.id
            )))
        }
    };
    if out.first == out.second {
        return Err(refuse("constraint needs distinct operands"));
    }
    for (key, option) in &record.native_options {
        if !(key.as_str() == "fcstd:orientation"
            && matches!(out.kind, Kind::Tangent)
            && matches!(option,NativeOption::Integer(Dimension::Literal(v)) if *v==i64::from(out.orientation)))
        {
            return Err(refuse(format!("unsupported constraint option {key}")));
        }
    }
    Ok(out)
}
