// SPDX-License-Identifier: Apache-2.0
//! The planar sketches of a part as its records state them.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, UnitVector2};

/// A planar sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sketch {
    pub(crate) id: SketchId,
    pub(crate) name: Option<String>,
    /// The configuration whose lane states the sketch.
    pub(crate) configuration: Option<String>,
    pub(crate) placement: SketchPlacement,
    /// The chains of curves, open or closed, in stored order.
    pub(crate) profiles: SketchProfiles,
    /// The id of the lane that states the sketch.
    pub(crate) native_ref: Option<String>,
}

impl Sketch {
    /// The frame of the sketch in model space, where it is read.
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
    /// Its character format's font and size. `None` for a text with no
    /// format of its own, which takes the document's.
    pub(crate) format: Option<(String, SketchTextSize)>,
    /// Its position in the sketch's coordinates. `None` for a text on a
    /// path, whose path curve the decoder does not resolve, and for a
    /// position that does not project.
    pub(crate) anchor: Option<Point2>,
    /// The curves of each closed loop of its stored glyph outline, in the
    /// sketch's coordinates. `None` for a text that is not on a path and where
    /// the record leaves them open.
    pub(crate) outline: Option<Vec<Vec<PlanarCurve>>>,
}

/// The size a sketch text's character format states.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SketchTextSize {
    /// The cap height.
    CapHeight(PositiveLength),
    /// The font size in points.
    Points(std::num::NonZeroU32),
    /// A cap height slot that is neither positive nor `-1`, or a point
    /// size of `0`.
    Unread,
}

/// Where the coordinates of a sketch lie in model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SketchPlacement {
    Unresolved {},
    Resolved { frame: SketchPlaneFrame },
}

/// Largest cosine between the axes of a sketch frame.
const EPS_SKETCH_FRAME_ORTHOGONALITY: f64 = 1.0e-9;

/// A finite origin with nonzero perpendicular axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SketchPlaneFrame {
    origin: FinitePoint3,
    normal: FiniteVector3,
    u_axis: FiniteVector3,
    /// Whether the record of the frame marks a normal that points into the
    /// face the sketch lies on (`sldprt.md` §2).
    inward: bool,
}

impl SketchPlacement {
    /// The frame of a finite origin and nonzero perpendicular axes.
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

    /// The same frame, whose record marks a normal that points into the face
    /// the sketch lies on where `inward` holds.
    #[must_use]
    pub(crate) fn with_inward_normal(self, inward: bool) -> Self {
        match self {
            Self::Unresolved {} => self,
            Self::Resolved { frame } => Self::Resolved {
                frame: SketchPlaneFrame { inward, ..frame },
            },
        }
    }

    /// Whether the record of the frame marks a normal that points into the
    /// face the sketch lies on.
    pub(crate) fn inward_normal(self) -> bool {
        matches!(self, Self::Resolved { frame } if frame.inward)
    }

    /// The same axes at `origin`.
    #[must_use]
    pub(crate) fn with_origin(self, origin: FinitePoint3) -> Self {
        match self {
            Self::Unresolved {} => self,
            Self::Resolved { frame } => Self::Resolved {
                frame: SketchPlaneFrame { origin, ..frame },
            },
        }
    }

    /// The origin, normal and first axis, where the frame is read.
    pub(crate) fn resolved(self) -> Option<(FinitePoint3, FiniteVector3, FiniteVector3)> {
        match self {
            Self::Unresolved {} => None,
            Self::Resolved { frame } => Some((frame.origin, frame.normal, frame.u_axis)),
        }
    }
}

/// The chains of a sketch, none of them empty.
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

    /// Appends a chain of one entity.
    pub(crate) fn push_single(&mut self, entity: SketchEntityUse) {
        self.0.push(vec![entity]);
    }

    /// Keeps the uses that `keep` holds for, and each chain that keeps one.
    pub(crate) fn retain_uses(&mut self, mut keep: impl FnMut(&SketchEntityUse) -> bool) {
        for profile in &mut self.0 {
            profile.retain(&mut keep);
        }
        self.0.retain(|profile| !profile.is_empty());
    }
}

/// An entity in a chain.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchEntityUse {
    pub(crate) entity: SketchEntityId,
    /// Whether the chain runs against the entity's stored direction.
    pub(crate) reversed: bool,
}

/// Why a record of a sketch is no entity of the sketch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Helper {
    /// A text's record; a point record whose selector has bit 0 set; a line,
    /// arc or circle record of selector 1, 5 or 13, or of selector 8; or a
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
    /// A curve handle whose slot holds no curve record. The handle states no
    /// curve of the sketch: no layout of the sketch gives it curve geometry,
    /// and the entity list of the application holds no curve for it. A
    /// relation, a profile loop, a feature or a name keeps it.
    Unlisted,
}

impl Helper {
    /// Whether the record is no position of a hole: a stated helper, or a
    /// point record of type 8 under the assumption of open item EV-253.
    /// A point record of selector 0 and point type 0 is a position while
    /// it stays.
    pub(crate) fn no_position(self) -> bool {
        matches!(self, Self::Stated | Self::PointType(8))
    }
}

/// A point or a curve of a planar sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchEntity {
    id: SketchEntityId,
    pub(crate) sketch: SketchId,
    pub(crate) construction: bool,
    construction_read: bool,
    projection_instance: Option<String>,
    /// The entity of the block definition that the entity is a copy of.
    projection_source: Option<SketchEntityId>,
    /// The id of the record that states the entity.
    pub(crate) native_ref: Option<String>,
    /// The id of the curve carrier the entity lies on.
    pub(crate) geometry_ref: Option<String>,
    /// The ids of the records of its ends, in its stored direction.
    pub(crate) endpoint_refs: Vec<String>,
    /// The id of the center record of an arc or a circle.
    pub(crate) center_ref: Option<String>,
    /// Whether the record states a helper that is no sketch entity of its
    /// own (`docs/formats/sldprt.md` §2.3), and on what evidence.
    pub(crate) helper: Option<Helper>,
    pub(crate) geometry: SketchGeometry,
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

    /// Sets the construction flag that a record states.
    #[must_use]
    pub(crate) fn with_read_construction(mut self, construction: bool) -> Self {
        self.read_construction(construction);
        self
    }

    /// Sets the construction flag that a record states.
    pub(crate) fn read_construction(&mut self, construction: bool) {
        self.construction = construction;
        self.construction_read = true;
    }

    /// Whether a record states the construction flag.
    pub(crate) fn construction_read(&self) -> bool {
        self.construction_read
    }

    /// Sets the block instance the entity is a copy for. The references of
    /// an entity name records of its own instance.
    #[must_use]
    pub(crate) fn with_projection_instance(mut self, instance: Option<String>) -> Self {
        self.projection_instance = instance;
        self
    }

    pub(crate) fn projection_instance(&self) -> Option<&str> {
        self.projection_instance.as_deref()
    }

    /// Sets the entity of the block definition that the entity is a copy of.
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

/// The radii of an ellipse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EllipseRadii<L> {
    pub(crate) major_radius: L,
    pub(crate) minor_radius: L,
}

/// The positive radii of an ellipse, the major one no smaller.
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

/// The solved geometry of an entity, or the native kind of a record whose
/// geometry is not read.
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
        /// The range of the parameter, of an elliptical arc.
        bounds: Option<[Angle; 2]>,
    },
    Nurbs {
        curve: PcurveNurbs,
    },
    Native {
        native_kind: NonBlankString,
    },
}

/// A geometry definition whose numbers are in range.
pub(crate) type SketchGeometryKind =
    SketchGeometryDefinition<FinitePoint2, PositiveLength, OrderedMajorRadius>;

/// The geometry of a sketch entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchGeometry(SketchGeometryKind);

impl SketchGeometry {
    pub(crate) fn native(native_kind: NonBlankString) -> Self {
        Self(SketchGeometryDefinition::Native { native_kind })
    }

    pub(crate) fn nurbs(curve: PcurveNurbs) -> Self {
        Self(SketchGeometryDefinition::Nurbs { curve })
    }

    /// The geometry of checked numbers. The major radius of an ellipse is at
    /// least its minor radius.
    pub(crate) fn from_parts(
        definition: SketchGeometryDefinition<FinitePoint2, PositiveLength>,
    ) -> Result<Self, &'static str> {
        use SketchGeometryDefinition as Definition;
        Ok(Self(match definition {
            Definition::Point { position } => Definition::Point { position },
            Definition::Line { start, end } => Definition::Line { start, end },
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
            Definition::Nurbs { curve } => Definition::Nurbs { curve },
            Definition::Native { native_kind } => Definition::Native { native_kind },
        }))
    }

    pub(crate) fn definition(&self) -> &SketchGeometryKind {
        &self.0
    }

    /// The curve that the entity states, where its record is read.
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
            Definition::Nurbs { curve } => PlanarCurve::Nurbs(curve.clone()),
            Definition::Native { .. } => return None,
        })
    }

    /// The start and the end of the curve, where it has two.
    pub(crate) fn ends(&self) -> Option<[Point2; 2]> {
        let ends = match self.definition() {
            SketchGeometryDefinition::Nurbs { curve } => curve.end_poles()?,
            _ => self.planar_curve()?.ends()?,
        };
        Some(ends.map(FinitePoint2::get))
    }

    /// The ends of an edge on the curve. The edge of a circle and of a full
    /// ellipse starts and ends at the parameter 0.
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
            Definition::Nurbs { curve } => Definition::Nurbs { curve },
            Definition::Native { native_kind } => Definition::Native { native_kind },
        })
    }
}
