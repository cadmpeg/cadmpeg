// SPDX-License-Identifier: Apache-2.0
//! The equations of `Sketcher` constraints over the written geometry.
//!
//! The writer admits a constraint only when the stored geometry satisfies it
//! and its equations are independent of the equations already admitted.
//! `FreeCAD` refuses to solve a sketch with a redundant constraint, and the
//! rank test here is the same test its solver applies: the rank of the
//! constraint Jacobian at the solved geometry.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_ir::numeric::planar::ellipse;

/// The relative finite-difference step used to probe a constraint Jacobian.
const JACOBIAN_STEP: f64 = 1e-6;

/// The carriers of the written geometry, with their parameters in the order
/// the residuals read them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Carrier {
    /// `x y`.
    Point,
    /// `x0 y0 x1 y1`.
    Line,
    /// `cx cy r`.
    Circle,
    /// `cx cy r a0 a1`.
    Arc,
    /// `cx cy angle major minor`, with `a0 a1` for an arc of ellipse.
    Ellipse { bounded: bool },
    /// A carrier that no admitted equation reads, such as a parabola.
    Other,
}

impl Carrier {
    const fn size(self) -> usize {
        match self {
            Self::Point => 2,
            Self::Line => 4,
            Self::Circle => 3,
            Self::Arc | Self::Ellipse { bounded: false } => 5,
            Self::Ellipse { bounded: true } => 7,
            Self::Other => 0,
        }
    }
}

/// A point of the sketch: a vertex of a written geometry or the sketch origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Locus {
    /// Geometry index and `FreeCAD` position: 1 start, 2 end, 3 center.
    At(usize, u8),
    Root,
}

/// A line of the sketch: a written line or a sketch axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Straight {
    Line(usize),
    Horizontal,
    Vertical,
}

/// One constraint's equations.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Equation {
    Coincident(Locus, Locus),
    OnLine(Locus, Straight),
    OnCircle(Locus, usize),
    Horizontal(usize),
    Vertical(usize),
    HorizontalPoints(Locus, Locus),
    VerticalPoints(Locus, Locus),
    Parallel(Straight, Straight),
    Perpendicular(Straight, Straight),
    Collinear(usize, usize),
    TangentLine(usize, usize),
    TangentCircles { a: usize, b: usize, internal: bool },
    DistanceX(Locus, Locus, f64),
    DistanceY(Locus, Locus, f64),
    Distance(Locus, Locus, f64),
    DistanceToLine(Locus, Straight, f64),
    Length(usize, f64),
    Angle(usize, usize, f64),
    Radius(usize, f64),
    EqualLength(usize, usize),
    EqualRadius(usize, usize),
    Midpoint(Locus, Locus, Locus),
    SymmetricAbout(Locus, Locus, Straight),
}

/// The written geometry's parameters and the admitted equations' rows.
#[derive(Debug, Default)]
pub(super) struct System {
    parameters: Vec<f64>,
    carriers: Vec<(Carrier, usize)>,
    basis: Vec<Vec<f64>>,
}

/// Why the writer does not admit a constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    /// The stored geometry does not satisfy the constraint.
    Unsatisfied,
    /// The admitted constraints already imply the constraint.
    Redundant,
    /// The constraint reads a carrier that has no parameters here.
    Unread,
}

const SATISFIED: f64 = 1e-6;
const INDEPENDENT: f64 = 1e-7;

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn norm(a: [f64; 2]) -> f64 {
    a[0].hypot(a[1])
}

fn wrap(angle: f64) -> f64 {
    let turn = std::f64::consts::TAU;
    let wrapped = angle.rem_euclid(turn);
    if wrapped > std::f64::consts::PI {
        wrapped - turn
    } else {
        wrapped
    }
}

impl System {
    /// Add a carrier with its parameters; returns its geometry index.
    pub(super) fn add(&mut self, carrier: Carrier, values: &[f64]) -> usize {
        let offset = self.parameters.len();
        let size = carrier.size();
        self.parameters.extend(
            values
                .iter()
                .copied()
                .take(size)
                .chain(std::iter::repeat(0.0))
                .take(size),
        );
        self.carriers.push((carrier, offset));
        self.carriers.len() - 1
    }

    fn values<'a>(&self, p: &'a [f64], geometry: usize) -> Option<(Carrier, &'a [f64])> {
        let (carrier, offset) = *self.carriers.get(geometry)?;
        Some((carrier, p.get(offset..offset + carrier.size())?))
    }

    fn point(&self, p: &[f64], locus: Locus) -> Option<[f64; 2]> {
        let Locus::At(geometry, position) = locus else {
            return Some([0.0, 0.0]);
        };
        let (carrier, v) = self.values(p, geometry)?;
        let on_ellipse = |t: f64| {
            let (cos, sin) = (v[2].cos(), v[2].sin());
            let [[major, minor], _] = ellipse::offsets([v[3], v[4]], t);
            [
                v[0] + major * cos - minor * sin,
                v[1] + major * sin + minor * cos,
            ]
        };
        match (carrier, position) {
            (Carrier::Point, _) => Some([v[0], v[1]]),
            (Carrier::Line, 1) => Some([v[0], v[1]]),
            (Carrier::Line, 2) => Some([v[2], v[3]]),
            (Carrier::Circle | Carrier::Arc | Carrier::Ellipse { .. }, 3) => Some([v[0], v[1]]),
            (Carrier::Arc, 1 | 2) => {
                let angle = if position == 1 { v[3] } else { v[4] };
                Some([v[0] + v[2] * angle.cos(), v[1] + v[2] * angle.sin()])
            }
            (Carrier::Ellipse { bounded: true }, 1) => Some(on_ellipse(v[5])),
            (Carrier::Ellipse { bounded: true }, 2) => Some(on_ellipse(v[6])),
            _ => None,
        }
    }

    fn straight(&self, p: &[f64], line: Straight) -> Option<([f64; 2], [f64; 2])> {
        match line {
            Straight::Horizontal => Some(([0.0, 0.0], [1.0, 0.0])),
            Straight::Vertical => Some(([0.0, 0.0], [0.0, 1.0])),
            Straight::Line(geometry) => match self.values(p, geometry)? {
                (Carrier::Line, v) => Some(([v[0], v[1]], [v[2] - v[0], v[3] - v[1]])),
                _ => None,
            },
        }
    }

    fn radius(&self, p: &[f64], geometry: usize) -> Option<f64> {
        match self.values(p, geometry)? {
            (Carrier::Circle | Carrier::Arc, v) => Some(v[2]),
            _ => None,
        }
    }

    fn residual(&self, p: &[f64], equation: &Equation) -> Option<Vec<f64>> {
        let distance_to = |point: [f64; 2], line: Straight| {
            let (origin, direction) = self.straight(p, line)?;
            Some(cross(direction, sub(point, origin)) / norm(direction))
        };
        Some(match *equation {
            Equation::Coincident(a, b) => {
                let d = sub(self.point(p, a)?, self.point(p, b)?);
                vec![d[0], d[1]]
            }
            Equation::OnLine(a, line) => vec![distance_to(self.point(p, a)?, line)?],
            Equation::OnCircle(a, circle) => {
                let center = self.point(p, Locus::At(circle, 3))?;
                vec![norm(sub(self.point(p, a)?, center)) - self.radius(p, circle)?]
            }
            Equation::Horizontal(line) => {
                vec![self.straight(p, Straight::Line(line))?.1[1]]
            }
            Equation::Vertical(line) => {
                vec![self.straight(p, Straight::Line(line))?.1[0]]
            }
            Equation::HorizontalPoints(a, b) => vec![self.point(p, b)?[1] - self.point(p, a)?[1]],
            Equation::VerticalPoints(a, b) => vec![self.point(p, b)?[0] - self.point(p, a)?[0]],
            Equation::Parallel(a, b) | Equation::Perpendicular(a, b) => {
                let (_, da) = self.straight(p, a)?;
                let (_, db) = self.straight(p, b)?;
                let scale = norm(da) * norm(db);
                if matches!(equation, Equation::Parallel(..)) {
                    vec![cross(da, db) / scale]
                } else {
                    vec![dot(da, db) / scale]
                }
            }
            Equation::Collinear(a, b) => {
                let (origin, direction) = self.straight(p, Straight::Line(b))?;
                let end = [origin[0] + direction[0], origin[1] + direction[1]];
                vec![
                    distance_to(origin, Straight::Line(a))?,
                    distance_to(end, Straight::Line(a))?,
                ]
            }
            Equation::TangentLine(line, circle) => {
                let center = self.point(p, Locus::At(circle, 3))?;
                vec![distance_to(center, Straight::Line(line))?.abs() - self.radius(p, circle)?]
            }
            Equation::TangentCircles { a, b, internal } => {
                let gap = norm(sub(
                    self.point(p, Locus::At(a, 3))?,
                    self.point(p, Locus::At(b, 3))?,
                ));
                let (ra, rb) = (self.radius(p, a)?, self.radius(p, b)?);
                vec![if internal {
                    gap - (ra - rb).abs()
                } else {
                    gap - ra - rb
                }]
            }
            Equation::DistanceX(a, b, value) => {
                vec![self.point(p, b)?[0] - self.point(p, a)?[0] - value]
            }
            Equation::DistanceY(a, b, value) => {
                vec![self.point(p, b)?[1] - self.point(p, a)?[1] - value]
            }
            Equation::Distance(a, b, value) => {
                vec![norm(sub(self.point(p, a)?, self.point(p, b)?)) - value]
            }
            Equation::DistanceToLine(a, line, value) => {
                vec![distance_to(self.point(p, a)?, line)?.abs() - value]
            }
            Equation::Length(line, value) => {
                vec![norm(self.straight(p, Straight::Line(line))?.1) - value]
            }
            Equation::Angle(a, b, value) => {
                let (_, da) = self.straight(p, Straight::Line(a))?;
                let (_, db) = self.straight(p, Straight::Line(b))?;
                vec![wrap(cross(da, db).atan2(dot(da, db)) - value)]
            }
            Equation::Radius(circle, value) => vec![self.radius(p, circle)? - value],
            Equation::EqualLength(a, b) => vec![
                norm(self.straight(p, Straight::Line(a))?.1)
                    - norm(self.straight(p, Straight::Line(b))?.1),
            ],
            Equation::EqualRadius(a, b) => vec![self.radius(p, a)? - self.radius(p, b)?],
            Equation::Midpoint(a, b, middle) => {
                let (a, b, m) = (self.point(p, a)?, self.point(p, b)?, self.point(p, middle)?);
                vec![m[0] - 0.5 * (a[0] + b[0]), m[1] - 0.5 * (a[1] + b[1])]
            }
            Equation::SymmetricAbout(a, b, line) => {
                let (a, b) = (self.point(p, a)?, self.point(p, b)?);
                let (_, direction) = self.straight(p, line)?;
                let middle = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
                vec![
                    distance_to(middle, line)?,
                    dot(sub(b, a), direction) / norm(direction),
                ]
            }
        })
    }

    /// The stored position of `locus`.
    pub(super) fn at(&self, locus: Locus) -> Option<[f64; 2]> {
        self.point(&self.parameters, locus)
    }

    /// The stored offset from `a` to `b` along the sketch x or y axis.
    pub(super) fn offset(&self, a: Locus, b: Locus, horizontal: bool) -> Option<f64> {
        let (a, b) = (self.at(a)?, self.at(b)?);
        Some(if horizontal { b[0] - a[0] } else { b[1] - a[1] })
    }

    /// The stored signed angle from line `a` to line `b`.
    pub(super) fn angle(&self, a: usize, b: usize) -> Option<f64> {
        let (_, da) = self.straight(&self.parameters, Straight::Line(a))?;
        let (_, db) = self.straight(&self.parameters, Straight::Line(b))?;
        Some(cross(da, db).atan2(dot(da, db)))
    }

    /// Whether two stored circular curves touch from inside.
    pub(super) fn internal_tangency(&self, a: usize, b: usize) -> bool {
        let p = &self.parameters;
        let (Some(ca), Some(cb), Some(ra), Some(rb)) = (
            self.point(p, Locus::At(a, 3)),
            self.point(p, Locus::At(b, 3)),
            self.radius(p, a),
            self.radius(p, b),
        ) else {
            return false;
        };
        let gap = norm(sub(ca, cb));
        (gap - (ra - rb).abs()).abs() < (gap - ra - rb).abs()
    }

    /// Admit the equations of one relation, or none of them. Returns for each
    /// equation whether it was admitted; `false` marks one that the admitted
    /// constraints already imply. A relation holds a measured distance only
    /// where the equation of that distance is admitted.
    pub(super) fn admit_all(&mut self, equations: &[&Equation]) -> Result<Vec<bool>, Refusal> {
        let held = self.basis.len();
        let mut admitted = Vec::new();
        for equation in equations {
            match self.admit(equation) {
                Ok(()) => admitted.push(true),
                Err(Refusal::Redundant) if !matches!(equation, Equation::DistanceToLine(..)) => {
                    admitted.push(false);
                }
                Err(refusal) => {
                    self.basis.truncate(held);
                    return Err(refusal);
                }
            }
        }
        if admitted.contains(&true) {
            Ok(admitted)
        } else {
            Err(Refusal::Redundant)
        }
    }

    /// Admit `equation` when the stored geometry satisfies it and its rows
    /// are independent of the admitted rows.
    pub(super) fn admit(&mut self, equation: &Equation) -> Result<(), Refusal> {
        let residual = self
            .residual(&self.parameters, equation)
            .ok_or(Refusal::Unread)?;
        let scale = self.parameters.iter().fold(1.0_f64, |m, v| m.max(v.abs()));
        if residual
            .iter()
            .any(|value| !value.is_finite() || value.abs() > SATISFIED * scale)
        {
            return Err(Refusal::Unsatisfied);
        }
        let mut rows: Vec<Vec<f64>> = residual
            .iter()
            .map(|_| self.parameters.iter().map(|_| 0.0).collect())
            .collect();
        let mut probe = self.parameters.clone();
        for index in 0..probe.len() {
            let step = JACOBIAN_STEP * (1.0 + probe[index].abs());
            let stored = probe[index];
            probe[index] = stored + step;
            let ahead = self.residual(&probe, equation).ok_or(Refusal::Unread)?;
            probe[index] = stored - step;
            let behind = self.residual(&probe, equation).ok_or(Refusal::Unread)?;
            probe[index] = stored;
            for (row, (a, b)) in rows.iter_mut().zip(ahead.iter().zip(&behind)) {
                row[index] = (a - b) / (2.0 * step);
            }
        }
        let mut added = Vec::new();
        for mut row in rows {
            let length = row.iter().map(|v| v * v).sum::<f64>().sqrt();
            if length == 0.0 {
                return Err(Refusal::Redundant);
            }
            for _ in 0..2 {
                for base in self.basis.iter().chain(&added) {
                    let projection: f64 = row.iter().zip(base).map(|(a, b)| a * b).sum();
                    for (value, b) in row.iter_mut().zip(base) {
                        *value -= projection * b;
                    }
                }
            }
            let remainder = row.iter().map(|v| v * v).sum::<f64>().sqrt();
            if remainder <= INDEPENDENT * length {
                return Err(Refusal::Redundant);
            }
            added.push(row.into_iter().map(|v| v / remainder).collect::<Vec<_>>());
        }
        self.basis.extend(added);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle() -> (System, [usize; 4]) {
        let mut system = System::default();
        let corners = [[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]];
        let lines = [0, 1, 2, 3].map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            system.add(Carrier::Line, &[a[0], a[1], b[0], b[1]])
        });
        (system, lines)
    }

    #[test]
    fn a_closed_rectangle_admits_its_coincidences_and_axis_constraints() {
        let (mut system, lines) = rectangle();
        for i in 0..4 {
            let next = lines[(i + 1) % 4];
            assert_eq!(
                system.admit(&Equation::Coincident(
                    Locus::At(lines[i], 2),
                    Locus::At(next, 1)
                )),
                Ok(())
            );
        }
        for equation in [
            Equation::Horizontal(lines[0]),
            Equation::Vertical(lines[1]),
            Equation::Horizontal(lines[2]),
            Equation::Vertical(lines[3]),
            Equation::Length(lines[0], 20.0),
            Equation::Coincident(Locus::At(lines[0], 1), Locus::Root),
        ] {
            assert_eq!(system.admit(&equation), Ok(()), "{equation:?}");
        }
        assert_eq!(
            system.admit(&Equation::Length(lines[2], 20.0)),
            Err(Refusal::Redundant)
        );
        assert_eq!(
            system.admit(&Equation::Length(lines[1], 12.0)),
            Err(Refusal::Unsatisfied)
        );
        assert_eq!(system.admit(&Equation::Length(lines[1], 10.0)), Ok(()));
    }

    #[test]
    fn a_repeated_constraint_is_redundant() {
        let (mut system, lines) = rectangle();
        assert_eq!(system.admit(&Equation::Horizontal(lines[0])), Ok(()));
        assert_eq!(
            system.admit(&Equation::Horizontal(lines[0])),
            Err(Refusal::Redundant)
        );
    }

    #[test]
    fn arc_end_points_follow_their_angles() {
        let mut system = System::default();
        let arc = system.add(
            Carrier::Arc,
            &[0.0, 0.0, 2.0, 0.0, std::f64::consts::FRAC_PI_2],
        );
        let point = system.add(Carrier::Point, &[0.0, 2.0]);
        assert_eq!(
            system.admit(&Equation::Coincident(
                Locus::At(arc, 2),
                Locus::At(point, 1)
            )),
            Ok(())
        );
        assert_eq!(
            system.admit(&Equation::Coincident(
                Locus::At(arc, 1),
                Locus::At(point, 1)
            )),
            Err(Refusal::Unsatisfied)
        );
    }
}
