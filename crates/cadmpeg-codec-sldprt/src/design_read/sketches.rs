// SPDX-License-Identifier: Apache-2.0
//! The planar sketches of a part as its records state them.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector2};

use super::relations::ArrayKind;
use super::spatial_sketches::EPS_SPATIAL_LINE_LENGTH;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sketch {
    pub(crate) id: SketchId,
    pub(crate) name: Option<String>,
    pub(crate) configuration: Option<String>,
    pub(crate) placement: SketchPlacement,
    pub(crate) profiles: SketchProfiles,
    pub(crate) native_ref: Option<String>,
}

impl Sketch {
    pub(crate) fn resolved_placement(
        &self,
    ) -> Option<(FinitePoint3, FiniteVector3, FiniteVector3)> {
        self.placement.resolved()
    }
}

/// A text of a planar sketch (§2.3).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchText {
    pub(crate) id: SketchEntityId,
    pub(crate) sketch: SketchId,
    pub(crate) content: String,
    pub(crate) format: Option<(String, SketchTextSize)>,
    pub(crate) anchor: Option<Point2>,
    pub(crate) path: Option<SketchTextPath>,
    pub(crate) outline: Option<Vec<Vec<PlanarCurve>>>,
}

/// The curve that a text runs along, by its record in the sketch of the text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchTextPath {
    pub(crate) kind: ArrayKind,
    pub(crate) slot: u16,
    /// The position of each character, in the order of the text.
    pub(crate) characters: Vec<Point2>,
    /// The unit vector at right angles to the baseline of each character, in the same order.
    pub(crate) normals: Vec<FiniteVector3>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SketchTextSize {
    CapHeight(PositiveLength),
    Points(std::num::NonZeroU32),
    Unread,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SketchPlacement {
    Unresolved {},
    Resolved { frame: SketchPlaneFrame },
}

const EPS_SKETCH_FRAME_ORTHOGONALITY: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SketchPlaneFrame {
    origin: FinitePoint3,
    normal: FiniteVector3,
    u_axis: FiniteVector3,
    inward: bool,
}

impl SketchPlacement {
    pub(crate) fn try_resolved(
        origin: Point3,
        normal: Vector3,
        u_axis: Vector3,
    ) -> Result<Self, &'static str> {
        let axis = |vector: Vector3| {
            let vector = FiniteVector3::new(vector)?;
            Some((vector, vector.unit_nonzero()?))
        };
        let (normal, unit_normal) =
            axis(normal).ok_or("sketch normal must be finite and nonzero")?;
        let (u_axis, unit_u_axis) =
            axis(u_axis).ok_or("sketch u_axis must be finite and nonzero")?;
        if unit_normal.dot(unit_u_axis).abs() > EPS_SKETCH_FRAME_ORTHOGONALITY {
            return Err("sketch normal and u_axis must be perpendicular");
        }
        let origin = FinitePoint3::new(origin).ok_or("sketch origin must be finite")?;
        Ok(Self::Resolved {
            frame: SketchPlaneFrame {
                origin,
                normal,
                u_axis,
                inward: false,
            },
        })
    }

    #[must_use]
    pub(crate) fn with_inward_normal(self, inward: bool) -> Self {
        match self {
            Self::Unresolved {} => self,
            Self::Resolved { frame } => Self::Resolved {
                frame: SketchPlaneFrame { inward, ..frame },
            },
        }
    }

    pub(crate) fn inward_normal(self) -> bool {
        matches!(self, Self::Resolved { frame } if frame.inward)
    }

    #[must_use]
    pub(crate) fn with_origin(self, origin: FinitePoint3) -> Self {
        match self {
            Self::Unresolved {} => self,
            Self::Resolved { frame } => Self::Resolved {
                frame: SketchPlaneFrame { origin, ..frame },
            },
        }
    }

    pub(crate) fn resolved(self) -> Option<(FinitePoint3, FiniteVector3, FiniteVector3)> {
        match self {
            Self::Unresolved {} => None,
            Self::Resolved { frame } => Some((frame.origin, frame.normal, frame.u_axis)),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SketchProfiles(Vec<Vec<SketchEntityUse>>);

impl TryFrom<Vec<Vec<SketchEntityUse>>> for SketchProfiles {
    type Error = &'static str;

    fn try_from(profiles: Vec<Vec<SketchEntityUse>>) -> Result<Self, Self::Error> {
        if profiles.iter().any(Vec::is_empty) {
            return Err("sketch profiles must contain no empty chain");
        }
        Ok(Self(profiles))
    }
}

impl std::ops::Deref for SketchProfiles {
    type Target = [Vec<SketchEntityUse>];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'a> IntoIterator for &'a SketchProfiles {
    type Item = &'a Vec<SketchEntityUse>;
    type IntoIter = std::slice::Iter<'a, Vec<SketchEntityUse>>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl IntoIterator for SketchProfiles {
    type Item = Vec<SketchEntityUse>;
    type IntoIter = std::vec::IntoIter<Vec<SketchEntityUse>>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl SketchProfiles {
    pub(crate) fn as_slice(&self) -> &[Vec<SketchEntityUse>] {
        &self.0
    }

    pub(crate) fn push_single(&mut self, entity: SketchEntityUse) {
        self.0.push(vec![entity]);
    }

    pub(crate) fn retain_uses(&mut self, mut keep: impl FnMut(&SketchEntityUse) -> bool) {
        for profile in &mut self.0 {
            profile.retain(&mut keep);
        }
        self.0.retain(|profile| !profile.is_empty());
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchEntityUse {
    pub(crate) entity: SketchEntityId,
    pub(crate) reversed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Helper {
    /// A point, a line, an arc or a circle that the sketch deleted: its
    /// selector has bits 0 and 2 set. Or a line, an arc or a circle of selector
    /// `0`, a copy that a pattern leaves out. It stays in the sketch only where a
    /// profile loop, a relation or a feature names it.
    Deleted,
    /// A text's record; a point record whose selector has bit 0 set; a line,
    /// arc or circle record of a deleted entity, or of selector 1, 8 or 9; or a
    /// point record of type 2 or 19. Such a point stays a point of the sketch
    /// where a curve that stays ends or centres on it, and is no position of
    /// a hole.
    Stated,
    /// A point record of type 6 or 8, the point type (open item EV-253): no
    /// point of the sketch where no curve that stays ends or centres on it,
    /// nothing names it, and no feature that keeps the type picks the whole
    /// sketch. A hole keeps type 6 and takes no type 8 point as a position.
    PointType(u16),
    /// A point record of selector 0 and point type 0. No point of the
    /// sketch, including where a curve that stays ends or centres on it.
    /// A relation or the rest of the design that names it keeps it. It is
    /// a position of a hole while it stays in the position sketch. Where
    /// the design leaves it out, the positions are unread when no position
    /// point remains, and the decoder charges `design.hole-point-type-assumed`
    /// (open item EV-253).
    SelectorZero,
    Unlisted,
}

impl Helper {
    /// Whether the record is no position of a hole: a stated helper, or a
    /// point record of type 8 under the assumption of open item EV-253.
    /// A point record of selector 0 and point type 0 is a position while
    /// it stays.
    pub(crate) fn no_position(self) -> bool {
        matches!(self, Self::Deleted | Self::Stated | Self::PointType(8))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchEntity {
    id: SketchEntityId,
    pub(crate) sketch: SketchId,
    pub(crate) construction: bool,
    construction_read: bool,
    projection_instance: Option<String>,
    projection_source: Option<SketchEntityId>,
    pub(crate) native_ref: Option<String>,
    pub(crate) geometry_ref: Option<String>,
    pub(crate) endpoint_refs: Vec<String>,
    pub(crate) center_ref: Option<String>,
    /// Whether the record states a helper that is no sketch entity of its
    /// own (`docs/formats/sldprt.md` §2.3), and on what evidence.
    pub(crate) helper: Option<Helper>,
    /// The record of a curve list that the entity is read from, where no
    /// marker stands on it.
    pub(crate) list_record: Option<ListRecord>,
    pub(crate) geometry: SketchGeometry,
}

/// A curve record of a sketch's record lists, by the key of its lane and its
/// offset.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ListRecord {
    pub(crate) lane: String,
    pub(crate) offset: usize,
}

impl SketchEntity {
    pub(crate) fn new(id: SketchEntityId, sketch: SketchId, geometry: SketchGeometry) -> Self {
        Self {
            id,
            sketch,
            construction: false,
            construction_read: false,
            projection_instance: None,
            projection_source: None,
            native_ref: None,
            geometry_ref: None,
            endpoint_refs: Vec::new(),
            center_ref: None,
            helper: None,
            list_record: None,
            geometry,
        }
    }

    pub(crate) fn id(&self) -> &SketchEntityId {
        &self.id
    }

    #[must_use]
    pub(crate) fn with_construction(mut self, construction: bool) -> Self {
        self.construction = construction;
        self
    }

    #[must_use]
    pub(crate) fn with_read_construction(mut self, construction: bool) -> Self {
        self.read_construction(construction);
        self
    }

    pub(crate) fn read_construction(&mut self, construction: bool) {
        self.construction = construction;
        self.construction_read = true;
    }

    pub(crate) fn construction_read(&self) -> bool {
        self.construction_read
    }

    #[must_use]
    pub(crate) fn with_projection_instance(mut self, instance: Option<String>) -> Self {
        self.projection_instance = instance;
        self
    }

    pub(crate) fn projection_instance(&self) -> Option<&str> {
        self.projection_instance.as_deref()
    }

    #[must_use]
    pub(crate) fn with_projection_source(mut self, source: SketchEntityId) -> Self {
        self.projection_source = Some(source);
        self
    }

    pub(crate) fn projection_source(&self) -> Option<&SketchEntityId> {
        self.projection_source.as_ref()
    }

    #[must_use]
    pub(crate) fn with_native_ref(mut self, native_ref: Option<String>) -> Self {
        self.native_ref = native_ref;
        self
    }

    #[must_use]
    pub(crate) fn with_geometry_ref(mut self, geometry_ref: Option<String>) -> Self {
        self.geometry_ref = geometry_ref;
        self
    }

    #[must_use]
    pub(crate) fn with_endpoint_refs(mut self, endpoint_refs: Vec<String>) -> Self {
        self.endpoint_refs = endpoint_refs;
        self
    }

    #[must_use]
    pub(crate) fn with_center_ref(mut self, center_ref: Option<String>) -> Self {
        self.center_ref = center_ref;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EllipseRadii<L> {
    pub(crate) major_radius: L,
    pub(crate) minor_radius: L,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OrderedMajorRadius {
    major: PositiveLength,
    minor: PositiveLength,
}

impl OrderedMajorRadius {
    pub(crate) fn new(major: PositiveLength, minor: PositiveLength) -> Option<Self> {
        (major.get() >= minor.get()).then_some(Self { major, minor })
    }

    pub(crate) const fn major(self) -> PositiveLength {
        self.major
    }

    pub(crate) const fn minor(self) -> PositiveLength {
        self.minor
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SketchGeometryDefinition<P = Point2, L = Length, M = EllipseRadii<L>> {
    Point {
        position: P,
    },
    Line {
        start: P,
        end: P,
    },
    Circle {
        center: P,
        radius: L,
    },
    /// An arc that runs counterclockwise from its start angle.
    Arc {
        center: P,
        radius: L,
        start_angle: Angle,
        end_angle: Angle,
    },
    Ellipse {
        center: P,
        major_angle: Angle,
        radii: M,
        bounds: Option<[Angle; 2]>,
    },
    /// The part of a parabola between two distances from its axis, which count from the vertex,
    /// positive on the left of the direction to the focus.
    Parabola {
        vertex: P,
        focus: P,
        bounds: [FiniteReal; 2],
    },
    Nurbs {
        curve: PcurveNurbs,
    },
    Native {
        native_kind: NonBlankString,
    },
}

pub(crate) type SketchGeometryKind =
    SketchGeometryDefinition<FinitePoint2, PositiveLength, OrderedMajorRadius>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchGeometry(SketchGeometryKind);

impl SketchGeometry {
    pub(crate) fn native(native_kind: NonBlankString) -> Self {
        Self(SketchGeometryDefinition::Native { native_kind })
    }

    pub(crate) fn nurbs(curve: PcurveNurbs) -> Self {
        Self(SketchGeometryDefinition::Nurbs { curve })
    }

    /// The center and the radius of a circle or an arc.
    pub(crate) fn circular(&self) -> Option<(Point2, f64)> {
        match &self.0 {
            SketchGeometryDefinition::Circle { center, radius }
            | SketchGeometryDefinition::Arc { center, radius, .. } => {
                Some((center.get(), radius.get()))
            }
            _ => None,
        }
    }

    pub(crate) fn from_parts(
        definition: SketchGeometryDefinition<FinitePoint2, PositiveLength>,
    ) -> Result<Self, &'static str> {
        use SketchGeometryDefinition as Definition;
        Ok(Self(match definition {
            Definition::Point { position } => Definition::Point { position },
            Definition::Line { start, end } => {
                if (end.u - start.u).portable_hypot(end.v - start.v) <= EPS_SPATIAL_LINE_LENGTH {
                    return Err("sketch line endpoints must be distinct");
                }
                Definition::Line { start, end }
            }
            Definition::Circle { center, radius } => Definition::Circle { center, radius },
            Definition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Definition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            },
            Definition::Ellipse {
                center,
                major_angle,
                radii,
                bounds,
            } => Definition::Ellipse {
                center,
                major_angle,
                radii: OrderedMajorRadius::new(radii.major_radius, radii.minor_radius)
                    .ok_or("sketch ellipse major_radius must be at least minor_radius")?,
                bounds,
            },
            Definition::Parabola {
                vertex,
                focus,
                bounds,
            } => {
                if bounds[0].get() >= bounds[1].get() {
                    return Err("the bounds of a sketch parabola must ascend");
                }
                let parabola = Self(Definition::Parabola {
                    vertex,
                    focus,
                    bounds,
                });
                if parabola.planar_curve().is_none() {
                    return Err("the focus of a sketch parabola must lie off its vertex");
                }
                return Ok(parabola);
            }
            Definition::Nurbs { curve } => Definition::Nurbs { curve },
            Definition::Native { native_kind } => Definition::Native { native_kind },
        }))
    }

    pub(crate) fn definition(&self) -> &SketchGeometryKind {
        &self.0
    }

    pub(crate) fn planar_curve(&self) -> Option<PlanarCurve> {
        use SketchGeometryDefinition as Definition;
        Some(match self.definition() {
            Definition::Point { position } => PlanarCurve::Point(*position),
            Definition::Line { start, end } => PlanarCurve::Line {
                start: *start,
                end: *end,
            },
            Definition::Circle { center, radius } => PlanarCurve::Circle {
                center: *center,
                radius: *radius,
            },
            Definition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => PlanarCurve::Arc {
                center: *center,
                radius: *radius,
                start: *start_angle,
                end: *end_angle,
            },
            Definition::Ellipse {
                center,
                major_angle,
                radii,
                bounds,
            } => {
                let (sin, cos) = major_angle.get().portable_sin_cos();
                PlanarCurve::Ellipse {
                    center: *center,
                    major: UnitVector2::new([cos, sin])?,
                    radii: [radii.major(), radii.minor()],
                    range: *bounds,
                }
            }
            Definition::Parabola {
                vertex,
                focus,
                bounds,
            } => {
                let along = [focus.u - vertex.u, focus.v - vertex.v];
                let focal = along[0].portable_hypot(along[1]);
                PlanarCurve::Parabola {
                    vertex: *vertex,
                    axis: UnitVector2::new(along.map(|part| part / focal))?,
                    focal: PositiveLength::new(focal)?,
                    range: Some(*bounds),
                }
            }
            Definition::Nurbs { curve } => PlanarCurve::Nurbs(curve.clone()),
            Definition::Native { .. } => return None,
        })
    }

    pub(crate) fn ends(&self) -> Option<[Point2; 2]> {
        let ends = match self.definition() {
            SketchGeometryDefinition::Nurbs { curve } => curve.end_poles()?,
            _ => self.planar_curve()?.ends()?,
        };
        Some(ends.map(FinitePoint2::get))
    }

    pub(crate) fn edge_ends(&self) -> Option<[Point2; 2]> {
        self.ends().or_else(|| {
            let curve = self.planar_curve().filter(PlanarCurve::closes)?;
            Some([curve.conic_point(0.0)?.get(); 2])
        })
    }

    /// Whether `point` lies within `tolerance` of the curve and of its bounds.
    pub(crate) fn passes_through(&self, point: Point2, tolerance: f64) -> bool {
        match self.definition() {
            SketchGeometryDefinition::Nurbs { curve } => curve.passes_through(point, tolerance),
            _ => self
                .planar_curve()
                .is_some_and(|curve| curve.passes_through(point, tolerance)),
        }
    }
}

impl TryFrom<SketchGeometryDefinition> for SketchGeometry {
    type Error = &'static str;

    fn try_from(definition: SketchGeometryDefinition) -> Result<Self, Self::Error> {
        use SketchGeometryDefinition as Definition;
        let point =
            |point| FinitePoint2::new(point).ok_or("sketch geometry requires finite points");
        let length = |length| {
            PositiveLength::try_from(length)
                .map_err(|_| "sketch geometry requires positive finite radii")
        };
        Self::from_parts(match definition {
            Definition::Point { position } => Definition::Point {
                position: point(position)?,
            },
            Definition::Line { start, end } => Definition::Line {
                start: point(start)?,
                end: point(end)?,
            },
            Definition::Circle { center, radius } => Definition::Circle {
                center: point(center)?,
                radius: length(radius)?,
            },
            Definition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Definition::Arc {
                center: point(center)?,
                radius: length(radius)?,
                start_angle,
                end_angle,
            },
            Definition::Ellipse {
                center,
                major_angle,
                radii,
                bounds,
            } => Definition::Ellipse {
                center: point(center)?,
                major_angle,
                radii: EllipseRadii {
                    major_radius: length(radii.major_radius)?,
                    minor_radius: length(radii.minor_radius)?,
                },
                bounds,
            },
            Definition::Parabola {
                vertex,
                focus,
                bounds,
            } => Definition::Parabola {
                vertex: point(vertex)?,
                focus: point(focus)?,
                bounds,
            },
            Definition::Nurbs { curve } => Definition::Nurbs { curve },
            Definition::Native { native_kind } => Definition::Native { native_kind },
        })
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::Point2;

    use super::{SketchGeometry, SketchGeometryDefinition};

    #[test]
    fn a_line_between_equal_points_is_no_line() {
        let line = |end| {
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(1.0, 2.0),
                end,
            })
        };
        assert!(line(Point2::new(1.0, 3.0)).is_ok());
        assert_eq!(
            line(Point2::new(1.0, 2.0)),
            Err("sketch line endpoints must be distinct")
        );
    }
}
