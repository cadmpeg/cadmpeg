// SPDX-License-Identifier: Apache-2.0
//! What a stored sheet shows: where its wall lies about the profile, and how
//! it is folded along a line.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::ops::sheet_metal::{BendLineFace, BendZone, LineSide, RadiusSide};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{parallel, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, VertexId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

/// The distance in millimetres below which two stored positions agree.
const POSITION_TOLERANCE: f64 = 1.0e-5;
/// The sine of the angle below which two stored directions agree.
const DIRECTION_TOLERANCE: f64 = 1.0e-6;

/// The flat faces, the cylinders, and the vertices of one stored body.
#[derive(Debug, Default)]
pub(super) struct Sheet {
    pub(super) flats: Vec<Flat>,
    pub(super) cylinders: Vec<Cylinder>,
    pub(super) vertices: Vec<Point3>,
}

/// A flat face.
#[derive(Debug)]
pub(super) struct Flat {
    pub(super) origin: Point3,
    /// The normal away from the material.
    pub(super) normal: UnitVector3,
    pub(super) vertices: Vec<Point3>,
}

/// The surface of a cylindrical face.
#[derive(Debug)]
pub(super) struct Cylinder {
    pub(super) origin: Point3,
    pub(super) axis: UnitVector3,
    pub(super) radius: f64,
}

/// The first line of a base wall profile and the sizes of the wall.
#[derive(Debug, Clone, Copy)]
pub(super) struct Wall {
    pub(super) start: Point3,
    pub(super) end: Point3,
    /// The profile normal.
    pub(super) normal: UnitVector3,
    pub(super) thickness: f64,
    pub(super) radius: f64,
    /// Where the wall starts and ends along the profile normal.
    pub(super) extent: [f64; 2],
    /// The profile has a corner.
    pub(super) bent: bool,
}

/// Where a wall lies about its profile, seen against the profile normal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WallPlace {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ShownWall {
    pub(super) place: WallPlace,
    /// `None` where the profile has no corner.
    pub(super) radius_side: Option<RadiusSide>,
}

/// A fold line and the sizes of the fold.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fold {
    pub(super) start: Point3,
    pub(super) end: Point3,
    /// The normal of the plane of the line's sketch.
    pub(super) normal: UnitVector3,
    pub(super) angle: f64,
    /// The inner radius.
    pub(super) radius: f64,
    pub(super) neutral_factor: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ShownFold {
    pub(super) zone: BendZone,
    pub(super) line_face: BendLineFace,
    pub(super) fixed_side: LineSide,
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= POSITION_TOLERANCE
}

/// The one value of `values`, where all of them agree.
fn only<T: PartialEq>(values: impl IntoIterator<Item = T>) -> Option<T> {
    let mut values = values.into_iter();
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

impl Sheet {
    /// The faces of `body`. `None` where the model does not hold the body, or
    /// where its placement is not rigid.
    pub(super) fn of(geometry: &Topology, body: &BodyId) -> Option<Self> {
        let placement = geometry
            .bodies
            .iter()
            .find(|candidate| candidate.id == *body)?
            .transform
            .unwrap_or_else(Transform::identity);
        let point = |point: Point3| placement.apply_point(point).map(FinitePoint3::get);
        let direction = |vector: UnitVector3| {
            let moved = *placement.apply_vector(Vector3::from(vector))?.as_raw();
            ((moved.norm() - 1.0).abs() <= DIRECTION_TOLERANCE)
                .then(|| UnitVector3::normalized(moved))
                .flatten()
        };
        let regions = geometry
            .regions
            .iter()
            .filter(|region| region.body == *body)
            .map(|region| region.id.as_str())
            .collect::<HashSet<_>>();
        let shells = geometry
            .shells
            .iter()
            .filter(|shell| regions.contains(shell.region.as_str()))
            .map(|shell| shell.id.as_str())
            .collect::<HashSet<_>>();
        let faces = geometry
            .faces
            .iter()
            .filter(|face| shells.contains(face.shell.as_str()))
            .map(|face| (face.id.as_str(), face))
            .collect::<HashMap<_, _>>();
        let loops = geometry
            .loops
            .iter()
            .filter(|ring| faces.contains_key(ring.face.as_str()))
            .map(|ring| (ring.id.as_str(), ring.face.as_str()))
            .collect::<HashMap<_, _>>();
        let mut face_edges = HashMap::<&str, Vec<&str>>::new();
        for coedge in &geometry.coedges {
            if let Some(&face) = loops.get(coedge.owner_loop.as_str()) {
                face_edges
                    .entry(face)
                    .or_default()
                    .push(coedge.edge.as_str());
            }
        }
        let used = face_edges
            .values()
            .flatten()
            .copied()
            .collect::<HashSet<_>>();
        let edges = geometry
            .edges
            .iter()
            .filter(|edge| used.contains(edge.id.as_str()))
            .map(|edge| (edge.id.as_str(), edge))
            .collect::<HashMap<_, _>>();
        let used = edges
            .values()
            .flat_map(|edge| edge.vertices())
            .map(VertexId::as_str)
            .collect::<HashSet<_>>();
        let vertices = geometry
            .vertices
            .iter()
            .filter(|vertex| used.contains(vertex.id.as_str()))
            .map(|vertex| (vertex.id.as_str(), vertex.point.as_str()))
            .collect::<HashMap<_, _>>();
        let used = vertices.values().copied().collect::<HashSet<_>>();
        let points = geometry
            .points
            .iter()
            .filter(|point| used.contains(point.id.as_str()))
            .map(|held| Some((held.id.as_str(), point(held.position().get())?)))
            .collect::<Option<HashMap<_, _>>>()?;
        let used = faces
            .values()
            .map(|face| face.surface.as_str())
            .collect::<HashSet<_>>();
        let surfaces = geometry
            .surfaces
            .iter()
            .filter(|surface| used.contains(surface.id.as_str()))
            .map(|surface| (surface.id.as_str(), surface))
            .collect::<HashMap<_, _>>();
        let mut sheet = Self {
            vertices: points.values().copied().collect(),
            ..Self::default()
        };
        for (id, face) in &faces {
            let surface = surfaces.get(face.surface.as_str())?;
            match surface
                .geometry
                .solved()
                .and_then(SolvedSurfaceGeometry::flattened)
                .as_deref()
            {
                Some(SolvedSurfaceGeometry::Plane(plane)) => {
                    let normal = direction(*plane.frame().axis())?;
                    sheet.flats.push(Flat {
                        origin: point(plane.origin().get())?,
                        normal: match face.sense {
                            Sense::Forward => normal,
                            Sense::Reversed => normal.negated(),
                        },
                        vertices: face_edges
                            .get(id)
                            .into_iter()
                            .flatten()
                            .filter_map(|edge| edges.get(edge))
                            .flat_map(|edge| edge.vertices())
                            .filter_map(|vertex| points.get(vertices.get(vertex.as_str())?))
                            .copied()
                            .collect(),
                    });
                }
                Some(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                    sheet.cylinders.push(Cylinder {
                        origin: point(cylinder.origin().get())?,
                        axis: direction(*cylinder.frame().axis())?,
                        radius: cylinder.radius().get(),
                    });
                }
                _ => {}
            }
        }
        Some(sheet)
    }

    /// Where `wall` lies, or what the sheet does not show of it.
    pub(super) fn wall(&self, wall: &Wall) -> Result<ShownWall, &'static str> {
        let left = UnitVector3::normalized(wall.end.vector_from(wall.start))
            .and_then(|along| UnitVector3::normalized(wall.normal.as_raw().cross(*along.as_raw())))
            .ok_or("the first line of its profile has no length")?;
        let [from, to] = self
            .vertices
            .iter()
            .map(|vertex| vertex.vector_from(wall.start).dot(*wall.normal.as_raw()))
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[from, to], at| {
                [from.min(at), to.max(at)]
            });
        if !near(from, wall.extent[0]) || !near(to, wall.extent[1]) {
            return Err("its stored body does not have its length and direction");
        }
        let offsets = self
            .flats
            .iter()
            .filter_map(|flat| {
                parallel::planes(
                    (wall.start, left),
                    (flat.origin, flat.normal),
                    DIRECTION_TOLERANCE,
                )
            })
            .map(|(_, offset)| offset)
            .collect::<Vec<_>>();
        let holds = |at: f64| offsets.iter().any(|offset| near(*offset, at));
        let half = wall.thickness / 2.0;
        let (place, sides) = only(
            [
                (WallPlace::Left, [0.0, wall.thickness]),
                (WallPlace::Right, [0.0, -wall.thickness]),
                (WallPlace::Middle, [half, -half]),
            ]
            .into_iter()
            .filter(|(_, sides)| sides.iter().all(|side| holds(*side))),
        )
        .ok_or("its stored body does not show the side of its thickness")?;
        if !wall.bent {
            return Ok(ShownWall {
                place,
                radius_side: None,
            });
        }
        let radius_side = only(
            self.cylinders
                .iter()
                .filter(|cylinder| {
                    parallel::directions(cylinder.axis, wall.normal, DIRECTION_TOLERANCE).is_some()
                        && near(cylinder.radius, wall.radius)
                })
                .filter_map(|cylinder| {
                    let axis = cylinder.origin.vector_from(wall.start).dot(*left.as_raw());
                    let [first, second] = sides.map(|side| axis - side);
                    let (first, second) = if first > 0.0 && second > 0.0 {
                        (first, second)
                    } else if first < 0.0 && second < 0.0 {
                        (-first, -second)
                    } else {
                        return None;
                    };
                    if near(first.min(second), wall.radius) {
                        Some(RadiusSide::Inside)
                    } else if near(first.max(second), wall.radius) {
                        Some(RadiusSide::Outside)
                    } else {
                        None
                    }
                }),
        )
        .ok_or("its stored body does not show its bend radius")?;
        Ok(ShownWall {
            place,
            radius_side: Some(radius_side),
        })
    }

    /// How the sheet is folded, or what it does not show of `fold`.
    pub(super) fn fold(&self, fold: &Fold) -> Result<ShownFold, &'static str> {
        let along = UnitVector3::normalized(fold.end.vector_from(fold.start))
            .ok_or("its bend line has no length")?;
        let carriers = self
            .flats
            .iter()
            .filter_map(|flat| {
                let (sense, height) = parallel::planes(
                    (flat.origin, flat.normal),
                    (fold.start, fold.normal),
                    DIRECTION_TOLERANCE,
                )?;
                near(height, 0.0).then_some((flat, sense))
            })
            .collect::<Vec<_>>();
        let outward = only(carriers.iter().map(|(_, sense)| *sense))
            .map(|sense| match sense {
                Sense::Forward => fold.normal,
                Sense::Reversed => fold.normal.negated(),
            })
            .ok_or("its stored body has no face in the plane of its bend line")?;
        let left = along.as_raw().cross(*outward.as_raw());
        let [low, high] = carriers
            .iter()
            .flat_map(|(flat, _)| &flat.vertices)
            .map(|vertex| vertex.vector_from(fold.start).dot(left))
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], at| {
                [low.min(at), high.max(at)]
            });
        let (fixed_side, moving) = if low >= -POSITION_TOLERANCE && high > POSITION_TOLERANCE {
            (LineSide::Left, left.scale(-1.0))
        } else if high <= POSITION_TOLERANCE && low < -POSITION_TOLERANCE {
            (LineSide::Right, left)
        } else {
            return Err("its stored body does not show which side of its bend line stays put");
        };
        // The thicknesses the flat side of the sheet can have.
        let depths = self
            .flats
            .iter()
            .filter_map(|flat| {
                parallel::planes(
                    (fold.start, outward),
                    (flat.origin, flat.normal),
                    DIRECTION_TOLERANCE,
                )
            })
            .filter(|(sense, height)| *sense == Sense::Reversed && *height < -POSITION_TOLERANCE)
            .map(|(_, height)| -height)
            .collect::<Vec<_>>();
        let shown = only(
            self.cylinders
                .iter()
                .filter(|cylinder| {
                    parallel::directions(cylinder.axis, along, DIRECTION_TOLERANCE).is_some()
                        && near(cylinder.radius, fold.radius)
                })
                .flat_map(|cylinder| depths.iter().map(move |depth| (cylinder, *depth)))
                .flat_map(|(cylinder, depth)| {
                    let axis = cylinder.origin.vector_from(fold.start);
                    let rise = axis.dot(*outward.as_raw());
                    let line_face = if near(rise, fold.radius) {
                        Some(BendLineFace::Inner)
                    } else if near(rise, -(fold.radius + depth)) {
                        Some(BendLineFace::Outer)
                    } else {
                        None
                    };
                    let line_face = line_face.filter(|face| {
                        self.is_turned(fold, *face, cylinder, outward, moving, rise)
                    });
                    let developed = fold.angle * fold.neutral_factor.mul_add(depth, fold.radius);
                    let reach = axis.dot(moving);
                    [
                        (BendZone::MovingSide, 0.0),
                        (BendZone::Centered, -developed / 2.0),
                        (BendZone::FixedSide, -developed),
                    ]
                    .into_iter()
                    .filter(move |(_, at)| near(reach, *at))
                    .filter_map(move |(zone, _)| Some((zone, line_face?)))
                }),
        );
        let (zone, line_face) =
            shown.ok_or("its stored body does not show its bend at its position and angle")?;
        Ok(ShownFold {
            zone,
            line_face,
            fixed_side,
        })
    }

    /// Whether the sheet has the face that the line's face continues in beyond
    /// the bend: turned by the angle about the bend axis, at the same distance
    /// from it.
    fn is_turned(
        &self,
        fold: &Fold,
        line_face: BendLineFace,
        cylinder: &Cylinder,
        outward: UnitVector3,
        moving: Vector3,
        rise: f64,
    ) -> bool {
        let (sin, cos) = fold.angle.portable_sin_cos();
        let toward = match line_face {
            BendLineFace::Inner => -sin,
            BendLineFace::Outer => sin,
        };
        let turned = outward.as_raw().scale(cos) + moving.scale(toward);
        UnitVector3::normalized(turned).is_some_and(|turned| {
            self.flats.iter().any(|flat| {
                parallel::planes(
                    (cylinder.origin, turned),
                    (flat.origin, flat.normal),
                    DIRECTION_TOLERANCE,
                )
                .is_some_and(|(sense, height)| sense == Sense::Forward && near(-height, rise))
            })
        })
    }
}
