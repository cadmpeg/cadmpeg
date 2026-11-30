// SPDX-License-Identifier: Apache-2.0
//! The sections a file states, as the decoder reads them.
//!
//! A section's solve runs in the file's own length unit, and so do the sweeps
//! that bind it to surface and feature records. A curve therefore keeps the
//! stored numbers beside the millimetre reading the document states.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::geometry::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength, PositiveReal};
use cadmpeg_ir::sketches::{
    EllipseRadii, Sketch, SketchEntity, SketchEntityId, SketchEntityUse, SketchGeometry,
    SketchGeometryDefinition, SketchId, SketchPlacement, SketchProfiles,
};
use cadmpeg_ir::units::FinitePoint2;

use super::uniqueness::exactly_one;

pub(super) mod relation;

use relation::SectionRelation;

/// The geometry of one section entity.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum SectionGeometry {
    Point {
        position: FinitePoint2,
    },
    Line {
        start: FinitePoint2,
        end: FinitePoint2,
    },
    ReferenceLine {
        origin: FinitePoint2,
        direction: LineDirection,
    },
    Circle {
        center: FinitePoint2,
        radius: PositiveLength,
    },
    Arc {
        center: FinitePoint2,
        radius: PositiveLength,
        start_angle: Angle,
        end_angle: Angle,
    },
    Ellipse {
        center: FinitePoint2,
        major_angle: Angle,
        radii: SemiAxes,
        bounds: Option<[Angle; 2]>,
    },
    Nurbs {
        curve: PcurveNurbs,
    },
    /// A curve whose record the decoder frames and does not solve.
    Native {
        native_kind: NonBlankString,
    },
}

/// A line direction longer than machine epsilon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct LineDirection(FinitePoint2);

impl std::ops::Deref for LineDirection {
    type Target = Point2;

    fn deref(&self) -> &Point2 {
        self.0.as_raw()
    }
}

/// An ellipse's semi-axes, with the major at least the minor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SemiAxes {
    major: PositiveLength,
    minor: PositiveLength,
}

impl SemiAxes {
    pub(super) const fn major(self) -> PositiveLength {
        self.major
    }

    pub(super) const fn minor(self) -> PositiveLength {
        self.minor
    }
}

fn finite(point: Point2, message: &'static str) -> Result<FinitePoint2, &'static str> {
    FinitePoint2::new(point).ok_or(message)
}

fn positive(length: Length, message: &'static str) -> Result<PositiveLength, &'static str> {
    PositiveLength::try_from(length).map_err(|_| message)
}

const CIRCULAR: &str = "section circular geometry requires a finite center and a positive radius";

impl SectionGeometry {
    pub(super) fn point(position: Point2) -> Result<Self, &'static str> {
        Ok(Self::Point {
            position: finite(position, "section point position must be finite")?,
        })
    }

    pub(super) fn line(start: Point2, end: Point2) -> Result<Self, &'static str> {
        const LINE: &str = "section line endpoints must be finite";
        Ok(Self::Line {
            start: finite(start, LINE)?,
            end: finite(end, LINE)?,
        })
    }

    pub(super) fn reference_line(origin: Point2, direction: Point2) -> Result<Self, &'static str> {
        const LINE: &str =
            "section reference line requires a finite origin and a nonzero finite direction";
        let origin = finite(origin, LINE)?;
        let direction = finite(direction, LINE)?;
        if direction.u.portable_hypot(direction.v) <= f64::EPSILON {
            return Err(LINE);
        }
        Ok(Self::ReferenceLine {
            origin,
            direction: LineDirection(direction),
        })
    }

    pub(super) fn circle(center: Point2, radius: Length) -> Result<Self, &'static str> {
        Ok(Self::Circle {
            center: finite(center, CIRCULAR)?,
            radius: positive(radius, CIRCULAR)?,
        })
    }

    pub(super) fn arc(
        center: Point2,
        radius: Length,
        start_angle: Angle,
        end_angle: Angle,
    ) -> Result<Self, &'static str> {
        Ok(Self::Arc {
            center: finite(center, CIRCULAR)?,
            radius: positive(radius, CIRCULAR)?,
            start_angle,
            end_angle,
        })
    }

    pub(super) fn ellipse(
        center: Point2,
        major_angle: Angle,
        [major, minor]: [Length; 2],
        bounds: Option<[Angle; 2]>,
    ) -> Result<Self, &'static str> {
        const ELLIPSE: &str = "section ellipse requires a finite center and positive ordered radii";
        let center = finite(center, ELLIPSE)?;
        let major = positive(major, ELLIPSE)?;
        let minor = positive(minor, ELLIPSE)?;
        if major.get() < minor.get() {
            return Err(ELLIPSE);
        }
        Ok(Self::Ellipse {
            center,
            major_angle,
            radii: SemiAxes { major, minor },
            bounds,
        })
    }

    /// The geometry in millimetres, `None` when a length is not finite there.
    fn scaled(&self, scale: PositiveReal) -> Option<Self> {
        let point = |point: FinitePoint2| {
            FinitePoint2::new(Point2::new(point.u * scale.get(), point.v * scale.get()))
        };
        let length = |length: PositiveLength| PositiveLength::new(length.get() * scale.get());
        Some(match self {
            Self::Point { position } => Self::Point {
                position: point(*position)?,
            },
            Self::Line { start, end } => Self::Line {
                start: point(*start)?,
                end: point(*end)?,
            },
            Self::ReferenceLine { origin, direction } => Self::ReferenceLine {
                origin: point(*origin)?,
                direction: *direction,
            },
            Self::Circle { center, radius } => Self::Circle {
                center: point(*center)?,
                radius: length(*radius)?,
            },
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Self::Arc {
                center: point(*center)?,
                radius: length(*radius)?,
                start_angle: *start_angle,
                end_angle: *end_angle,
            },
            Self::Ellipse {
                center,
                major_angle,
                radii,
                bounds,
            } => Self::Ellipse {
                center: point(*center)?,
                major_angle: *major_angle,
                radii: SemiAxes {
                    major: length(radii.major)?,
                    minor: length(radii.minor)?,
                },
                bounds: *bounds,
            },
            Self::Nurbs { curve } => {
                let mut curve = curve.clone();
                curve
                    .try_map_control_points_in_place(|pole| point(pole).ok_or(()))
                    .ok()?;
                Self::Nurbs { curve }
            }
            Self::Native { native_kind } => Self::Native {
                native_kind: native_kind.clone(),
            },
        })
    }
}

/// One use of a section entity in a profile chain.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SectionUse {
    pub(super) entity: SketchEntityId,
    pub(super) reversed: bool,
}

/// One entity of a section, in the file's length unit.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SectionEntity {
    pub(super) id: SketchEntityId,
    pub(super) geometry: SectionGeometry,
    pub(super) construction: bool,
    /// The point records of the curve's start and end, or of a point itself.
    pub(super) endpoint_refs: Vec<String>,
    /// The solved curve record of a saved curve.
    pub(super) geometry_ref: Option<String>,
    pub(super) native_ref: Option<String>,
}

/// One entity of a section beside its millimetre reading.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SectionCurve {
    /// The entity in the file's length unit.
    pub(super) stored: SectionEntity,
    /// The entity's geometry in millimetres.
    pub(super) millimetres: SectionGeometry,
}

impl SectionCurve {
    pub(super) fn read(
        stored: SectionEntity,
        length_scale_mm: Option<PositiveReal>,
    ) -> Result<Self, CodecError> {
        let millimetres = match length_scale_mm {
            Some(scale) => stored.geometry.scaled(scale).ok_or_else(|| {
                CodecError::NotImplemented(
                    "section geometry cannot be represented in millimeters".into(),
                )
            })?,
            None => stored.geometry.clone(),
        };
        Ok(Self {
            stored,
            millimetres,
        })
    }
}

/// The model-space frame of a placed section, in millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SectionFrame {
    pub(super) origin: FinitePoint3,
    pub(super) normal: FiniteVector3,
    pub(super) u_axis: FiniteVector3,
}

impl SectionFrame {
    pub(super) fn read(
        origin: Point3,
        normal: Vector3,
        u_axis: Vector3,
        length_scale_mm: Option<PositiveReal>,
    ) -> Result<Self, CodecError> {
        let origin = FinitePoint3::new(origin)
            .ok_or_else(|| CodecError::malformed("section origin must be finite"))?;
        let axis = |axis| {
            FiniteVector3::new(axis)
                .ok_or_else(|| CodecError::malformed("section axes must be finite"))
        };
        Ok(Self {
            origin: match length_scale_mm {
                Some(scale) => origin.scaled(scale).ok_or_else(|| {
                    CodecError::NotImplemented(
                        "section origin cannot be represented in millimeters".into(),
                    )
                })?,
                None => origin,
            },
            normal: axis(normal)?,
            u_axis: axis(u_axis)?,
        })
    }
}

/// One section of the file.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Section {
    pub(super) id: SketchId,
    /// Absent when the decoder does not resolve the section's placement.
    pub(super) frame: Option<SectionFrame>,
    pub(super) curves: Vec<SectionCurve>,
    /// The chains that bound the section's profiles.
    pub(super) profiles: Vec<Vec<SectionUse>>,
    /// The relations the section's solver rows state, in the order of their
    /// tables.
    pub(super) relations: Vec<SectionRelation>,
    pub(super) native_ref: Option<String>,
}

impl Section {
    /// The curve a profile use names, when one curve of the section has its id.
    pub(super) fn curve(&self, id: &SketchEntityId) -> Option<&SectionCurve> {
        exactly_one(self.curves.iter().filter(|curve| curve.stored.id == *id))
    }

    /// The sketch arena's copy of the section.
    pub(super) fn arena_sketch(&self) -> Result<Sketch, CodecError> {
        let placement = match self.frame {
            Some(frame) => SketchPlacement::try_resolved(
                frame.origin.get(),
                frame.normal.get(),
                frame.u_axis.get(),
            )
            .map_err(CodecError::malformed)?,
            None => SketchPlacement::Unresolved {},
        };
        let mut profiles = Vec::new();
        for profile in &self.profiles {
            profiles.push(
                profile
                    .iter()
                    .map(|usage| SketchEntityUse {
                        entity: usage.entity.clone(),
                        reversed: usage.reversed,
                    })
                    .collect(),
            );
        }
        Ok(Sketch {
            id: self.id.clone(),
            name: None,
            configuration: None,
            visible: None,
            placement,
            profiles: SketchProfiles::try_from(profiles).map_err(CodecError::malformed)?,
            native_ref: self.native_ref.clone(),
        })
    }

    /// The sketch entity arena's copies of the section's curves.
    pub(super) fn arena_entities(&self) -> Result<Vec<SketchEntity>, CodecError> {
        let mut entities = Vec::new();
        for curve in &self.curves {
            entities.push(
                SketchEntity::new(
                    curve.stored.id.clone(),
                    self.id.clone(),
                    arena_geometry(&curve.millimetres).map_err(CodecError::malformed)?,
                )
                .with_construction(curve.stored.construction)
                .with_native_ref(curve.stored.native_ref.clone())
                .with_geometry_ref(curve.stored.geometry_ref.clone())
                .with_endpoint_refs(curve.stored.endpoint_refs.clone()),
            );
        }
        Ok(entities)
    }
}

pub(super) fn arena_geometry(geometry: &SectionGeometry) -> Result<SketchGeometry, &'static str> {
    use SketchGeometryDefinition as Definition;
    SketchGeometry::try_from(match geometry {
        SectionGeometry::Point { position } => Definition::Point {
            position: position.get(),
        },
        SectionGeometry::Line { start, end } => Definition::Line {
            start: start.get(),
            end: end.get(),
        },
        SectionGeometry::ReferenceLine { origin, direction } => Definition::ReferenceLine {
            origin: origin.get(),
            direction: **direction,
        },
        SectionGeometry::Circle { center, radius } => Definition::Circle {
            center: center.get(),
            radius: Length::from(*radius),
        },
        SectionGeometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => Definition::Arc {
            center: center.get(),
            radius: Length::from(*radius),
            start_angle: *start_angle,
            end_angle: *end_angle,
        },
        SectionGeometry::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => Definition::Ellipse {
            center: center.get(),
            major_angle: *major_angle,
            radii: EllipseRadii {
                major_radius: Length::from(radii.major()),
                minor_radius: Length::from(radii.minor()),
            },
            bounds: *bounds,
        },
        SectionGeometry::Nurbs { curve } => Definition::Nurbs {
            curve: curve.clone(),
        },
        SectionGeometry::Native { native_kind } => Definition::Native {
            native_kind: native_kind.clone(),
        },
    })
}

#[cfg(test)]
pub(super) mod test_support {
    use super::{Section, SectionCurve, SectionEntity, SectionGeometry, SectionUse};
    use crate::decode::source_carriers::SourceUnitCarriers;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::sketches::{SketchEntityId, SketchId};

    pub(in crate::decode) fn entity(
        id: &SketchEntityId,
        geometry: SectionGeometry,
    ) -> SectionEntity {
        SectionEntity {
            id: id.clone(),
            geometry,
            construction: false,
            endpoint_refs: Vec::new(),
            geometry_ref: None,
            native_ref: None,
        }
    }

    pub(in crate::decode) fn forward(entity: &SketchEntityId) -> SectionUse {
        SectionUse {
            entity: entity.clone(),
            reversed: false,
        }
    }

    /// An unplaced section of a file in millimetres.
    pub(in crate::decode) fn section(
        id: &SketchId,
        entities: Vec<SectionEntity>,
        profiles: Vec<Vec<SectionUse>>,
    ) -> Section {
        Section {
            id: id.clone(),
            frame: None,
            curves: entities
                .into_iter()
                .map(|stored| SectionCurve::read(stored, None).expect("unscaled curve"))
                .collect(),
            profiles,
            relations: Vec::new(),
            native_ref: None,
        }
    }

    /// The carriers of a file that states one section.
    pub(in crate::decode) fn carriers(section: Section) -> SourceUnitCarriers {
        let mut carriers = SourceUnitCarriers::default();
        carriers
            .admit_section(&mut CadIr::empty(), section)
            .expect("section admission");
        carriers
    }
}

#[cfg(test)]
mod tests {
    use super::{SectionCurve, SectionEntity, SectionFrame, SectionGeometry};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::{Angle, Length, PositiveReal};
    use cadmpeg_ir::sketches::SketchEntityId;

    const INCH: f64 = 25.4;
    const EPS: f64 = 1.0e-12;

    fn length(value: f64) -> Length {
        Length::new(value).expect("finite length")
    }

    fn angle(value: f64) -> Angle {
        Angle::new(value).expect("finite angle")
    }

    fn read(geometry: SectionGeometry) -> Result<SectionCurve, CodecError> {
        SectionCurve::read(
            SectionEntity {
                id: SketchEntityId::mint("creo:test:sketch_entity#1").expect("identity grammar"),
                geometry,
                construction: false,
                endpoint_refs: Vec::new(),
                geometry_ref: None,
                native_ref: None,
            },
            PositiveReal::new(INCH),
        )
    }

    fn close(left: f64, right: f64) {
        assert!((left - right).abs() <= EPS, "{left} is not {right}");
    }

    #[test]
    fn a_line_keeps_its_stored_numbers_beside_millimetres() {
        let line = SectionGeometry::line(Point2::new(1.0, -2.0), Point2::new(3.0, 0.5))
            .expect("finite line");
        let curve = read(line.clone()).expect("representable line");
        assert_eq!(curve.stored.geometry, line);
        let SectionGeometry::Line { start, end } = curve.millimetres else {
            panic!("line changed family");
        };
        close(start.u, 25.4);
        close(start.v, -50.8);
        close(end.u, 76.2);
        close(end.v, 12.7);
    }

    #[test]
    fn a_reference_line_scales_its_origin_and_keeps_its_direction() {
        let line = SectionGeometry::reference_line(Point2::new(2.0, 0.0), Point2::new(0.0, 1.0))
            .expect("finite reference line");
        let SectionGeometry::ReferenceLine { origin, direction } =
            read(line).expect("representable line").millimetres
        else {
            panic!("reference line changed family");
        };
        close(origin.u, 50.8);
        assert_eq!([direction.u, direction.v], [0.0, 1.0]);
    }

    #[test]
    fn an_ellipse_scales_its_radii_and_keeps_its_angles() {
        let ellipse = SectionGeometry::ellipse(
            Point2::new(1.0, 1.0),
            angle(0.25),
            [length(2.0), length(1.0)],
            Some([angle(0.5), angle(1.5)]),
        )
        .expect("ordered ellipse");
        let SectionGeometry::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } = read(ellipse).expect("representable ellipse").millimetres
        else {
            panic!("ellipse changed family");
        };
        close(center.u, 25.4);
        close(radii.major().get(), 50.8);
        close(radii.minor().get(), 25.4);
        assert_eq!(major_angle.get(), 0.25);
        assert_eq!(
            bounds.map(|bounds| bounds.map(Angle::get)),
            Some([0.5, 1.5])
        );
    }

    #[test]
    fn a_spline_scales_its_poles_and_keeps_its_weights() {
        let curve = PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(1.0, 0.0), Point2::new(0.0, 2.0)],
            Some(vec![1.0, 0.5]),
            false,
        )
        .expect("rational curve");
        let SectionGeometry::Nurbs { curve } = read(SectionGeometry::Nurbs { curve })
            .expect("representable curve")
            .millimetres
        else {
            panic!("spline changed family");
        };
        let expected = PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(25.4, 0.0), Point2::new(0.0, 50.8)],
            Some(vec![1.0, 0.5]),
            false,
        )
        .expect("rational curve");
        assert_eq!(curve, expected);
    }

    #[test]
    fn a_length_outside_the_millimetre_range_refuses_the_curve() {
        let line = SectionGeometry::line(Point2::new(f64::MAX, 0.0), Point2::new(2.0, 0.0))
            .expect("finite line");
        assert!(matches!(read(line), Err(CodecError::NotImplemented(_))));
    }

    #[test]
    fn an_ellipse_refuses_a_minor_axis_above_its_major_axis() {
        assert!(SectionGeometry::ellipse(
            Point2::new(0.0, 0.0),
            angle(0.0),
            [length(1.0), length(2.0)],
            None,
        )
        .is_err());
    }

    #[test]
    fn a_frame_scales_its_origin_and_keeps_its_axes() {
        let read = |origin| {
            SectionFrame::read(
                origin,
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                PositiveReal::new(INCH),
            )
        };
        let frame = read(Point3::new(1.0, 0.0, 0.0)).expect("representable frame");
        close(frame.origin.get().x, 25.4);
        assert_eq!(frame.normal.get(), Vector3::new(0.0, 0.0, 1.0));
        assert_eq!(frame.u_axis.get(), Vector3::new(1.0, 0.0, 0.0));
        assert!(matches!(
            read(Point3::new(f64::MAX, 0.0, 0.0)),
            Err(CodecError::NotImplemented(_))
        ));
    }
}
