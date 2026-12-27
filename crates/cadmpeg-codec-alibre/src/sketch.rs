// SPDX-License-Identifier: Apache-2.0
//! The planar sketch of a feature: curves, points, and constraints in the
//! sketch frame (`alibre.md` §4.3).

use std::collections::BTreeMap;

use crate::frame::{Frame, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointRole {
    Start,
    End,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Curve {
    Point(Vec2),
    Line {
        start: Vec2,
        end: Vec2,
    },
    Circle {
        center: Vec2,
        radius: f64,
    },
    /// A circular arc from `start` to `end`, counterclockwise about `center`.
    Arc {
        center: Vec2,
        radius: f64,
        start: Vec2,
        end: Vec2,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Primitive {
    pub(crate) record: u32,
    pub(crate) curve: Curve,
    /// The integer of the `BLOCKPRIMITIVE`, where it is also the position of
    /// the primitive in its block, counted from 1. A lateral face record
    /// names its sketch curve by this number (`alibre.md` §4.7).
    pub(crate) number: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchPoint {
    pub(crate) record: u32,
    pub(crate) position: Vec2,
    pub(crate) owner: Option<(u32, PointRole)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchAxis {
    X,
    Y,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Constraint {
    Distance {
        record: u32,
        a: u32,
        b: u32,
        value: f64,
    },
    Coincident {
        record: u32,
        a: u32,
        b: u32,
    },
    Parallel {
        record: u32,
        line: u32,
        axis: SketchAxis,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Support {
    Plane(usize),
    Face(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sketch {
    pub(crate) record: u32,
    pub(crate) name: String,
    pub(crate) frame: Frame,
    pub(crate) support: Support,
    pub(crate) primitives: Vec<Primitive>,
    pub(crate) points: Vec<SketchPoint>,
    pub(crate) constraints: Vec<Constraint>,
}

impl Sketch {
    pub(crate) fn point_index(source: &[SketchPoint]) -> BTreeMap<u32, &SketchPoint> {
        let mut points = BTreeMap::new();
        for point in source {
            points.entry(point.record).or_insert(point);
        }
        points
    }
}
