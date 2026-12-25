// SPDX-License-Identifier: Apache-2.0
//! The solved sketch a Part Studio feature record states.
//!
//! Regions, the design sketch builder, and sketch-entity selections read this
//! record.

use std::collections::BTreeMap;

use cadmpeg_core::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, SketchEntity,
};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2, UnitVector3};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use serde_json::Value;

use crate::reader::topology::EdgeSample;

use super::super::{id, topology, Mapping};

/// The model-space frame of a placed sketch, in millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::reader) struct SketchFrame {
    pub(in crate::reader) origin: [f64; 3],
    pub(in crate::reader) normal: [f64; 3],
    pub(in crate::reader) u_axis: [f64; 3],
}

impl SketchFrame {
    pub(in crate::reader) fn from_json(plane: &Value) -> Mapping<Self> {
        let axis =
            |key| topology::vector(plane.get(key).ok_or("the sketch frame is missing")?, 1.0);
        Ok(Self {
            origin: axis("origin")?,
            normal: axis("normal")?,
            u_axis: axis("u_axis")?,
        })
    }

    pub(in crate::reader) fn json(self) -> Value {
        json!({
            "origin": topology::point(self.origin),
            "normal": topology::point(self.normal),
            "u_axis": topology::point(self.u_axis),
        })
    }

    /// The frame moved by `distance` along its normal.
    pub(in crate::reader) fn offset(mut self, distance: f64) -> Self {
        for (origin, normal) in self.origin.iter_mut().zip(self.normal) {
            *origin += distance * normal;
        }
        self
    }

    /// The design's form of the frame.
    pub(in crate::reader) fn value(self) -> Mapping<FrameValue> {
        let origin =
            FinitePoint3::new(self.origin.into()).ok_or("the sketch frame is unresolved")?;
        let axis = |value: [f64; 3]| {
            FiniteVector3::new(value.into())
                .and_then(UnitVector3::normalized_nonzero)
                .ok_or("the sketch axis is degenerate")
        };
        FrameValue::from_axes(origin, axis(self.normal)?, axis(self.u_axis)?)
            .ok_or_else(|| "the sketch frame is degenerate".to_owned())
    }
}

fn point_json(point: Point2) -> Value {
    json!({"u": point.u, "v": point.v})
}

/// The geometry of one solved sketch entity.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) enum SolvedGeometry {
    Point {
        position: Point2,
    },
    Line {
        start: Point2,
        end: Point2,
    },
    Circle {
        center: Point2,
        radius: f64,
    },
    Arc {
        center: Point2,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
    },
    Ellipse {
        center: Point2,
        major_angle: f64,
        major_radius: f64,
        minor_radius: f64,
        bounds: Option<[f64; 2]>,
    },
    Nurbs {
        degree: Value,
        knots: Vec<Value>,
        points: Vec<Point2>,
    },
    Text {
        anchor: Point2,
        content: cadmpeg_ir::design::ops::sketch::TextContent,
    },
    Native {
        native_kind: NonBlankString,
    },
}

impl SolvedGeometry {
    pub(in crate::reader) fn kind(&self) -> &'static str {
        match self {
            Self::Point { .. } => "point",
            Self::Line { .. } => "line",
            Self::Circle { .. } => "circle",
            Self::Arc { .. } => "arc",
            Self::Ellipse { .. } => "ellipse",
            Self::Nurbs { .. } => "nurbs",
            Self::Text { .. } => "text",
            Self::Native { .. } => "native",
        }
    }

    pub(in crate::reader) const fn is_native(&self) -> bool {
        matches!(self, Self::Native { .. })
    }

    pub(in crate::reader) fn json(&self) -> Value {
        match self {
            Self::Point { position } => json!({"kind": "point", "position": point_json(*position)}),
            Self::Line { start, end } => {
                json!({"kind": "line", "start": point_json(*start), "end": point_json(*end)})
            }
            Self::Circle { center, radius } => {
                json!({"kind": "circle", "center": point_json(*center), "radius": radius})
            }
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => json!({
                "kind": "arc",
                "center": point_json(*center),
                "radius": radius,
                "start_angle": start_angle,
                "end_angle": end_angle,
            }),
            Self::Ellipse {
                center,
                major_angle,
                major_radius,
                minor_radius,
                bounds,
            } => {
                let mut curve = serde_json::Map::from_iter([
                    ("kind".into(), json!("ellipse")),
                    ("center".into(), point_json(*center)),
                    ("major_angle".into(), json!(major_angle)),
                    ("major_radius".into(), json!(major_radius)),
                    ("minor_radius".into(), json!(minor_radius)),
                ]);
                if let Some(bounds) = bounds {
                    curve.insert("bounds".into(), json!(bounds));
                }
                Value::Object(curve)
            }
            Self::Nurbs {
                degree,
                knots,
                points,
            } => json!({
                "kind": "nurbs",
                "curve": {
                    "degree": degree,
                    "knots": knots,
                    "poles": {
                        "kind": "polynomial",
                        "points": points.iter().copied().map(point_json).collect::<Vec<_>>(),
                    },
                    "periodic": false,
                },
            }),
            Self::Text { anchor, content } => {
                json!({"kind":"text", "anchor":point_json(*anchor), "content":content})
            }
            Self::Native { native_kind } => {
                json!({"kind": "native", "native_kind": native_kind.as_str()})
            }
        }
    }

    /// The design's form of the geometry.
    pub(in crate::reader) fn design(&self) -> Mapping<EntityDefinition<Planar>> {
        let point =
            |point: Point2| FinitePoint2::new(point).ok_or("the sketch point is not finite");
        let length = |value| PositiveLength::new(value).ok_or("the sketch radius is not positive");
        let angle = |value| Angle::new(value).ok_or("the sketch angle is not finite");
        Ok(EntityDefinition::Free(match self {
            Self::Point { position } => PlanarCurve::Point(point(*position)?),
            Self::Line { start, end } => PlanarCurve::Line {
                start: point(*start)?,
                end: point(*end)?,
            },
            Self::Circle { center, radius } => PlanarCurve::Circle {
                center: point(*center)?,
                radius: length(*radius)?,
            },
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => PlanarCurve::Arc {
                center: point(*center)?,
                radius: length(*radius)?,
                start: angle(*start_angle)?,
                end: angle(*end_angle)?,
            },
            Self::Ellipse {
                center,
                major_angle,
                major_radius,
                minor_radius,
                bounds,
            } => {
                let (sin, cos) = major_angle.portable_sin_cos();
                PlanarCurve::Ellipse {
                    center: point(*center)?,
                    major: UnitVector2::new([cos, sin])
                        .ok_or("the sketch ellipse axis is degenerate")?,
                    radii: [length(*major_radius)?, length(*minor_radius)?],
                    range: bounds
                        .map(|[start, end]| Ok::<_, String>([angle(start)?, angle(end)?]))
                        .transpose()?,
                }
            }
            Self::Nurbs {
                degree,
                knots,
                points,
            } => PlanarCurve::Nurbs(spline(degree, knots, points)?),
            Self::Text { content, anchor } => {
                point(*anchor)?;
                return Ok(EntityDefinition::Defined {
                    form: Box::new(EntityForm::Text(Box::new(
                        cadmpeg_ir::design::ops::sketch::SketchText {
                            text: content.clone(),
                            layout: None,
                        },
                    ))),
                    solved: None,
                });
            }
            Self::Native { native_kind } => {
                return Ok(EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(
                        NonBlankString::new(format!("onshape:{}", native_kind.as_str()))
                            .ok_or("the sketch native curve kind is blank")?,
                    )),
                    solved: None,
                });
            }
        }))
    }

    /// Whether the reader states the geometry.
    pub(in crate::reader) fn admit(&self) -> Mapping<()> {
        self.design().map(|_| ())
    }

    pub(in crate::reader) fn at(&self, key: &str) -> Mapping<Point2> {
        match (self, key) {
            (Self::Point { position }, "position") => Ok(*position),
            (Self::Line { start, .. }, "start") => Ok(*start),
            (Self::Line { end, .. }, "end") => Ok(*end),
            (
                Self::Circle { center, .. }
                | Self::Arc { center, .. }
                | Self::Ellipse { center, .. },
                "center",
            ) => Ok(*center),
            _ => Err("the sketch point's position is missing".into()),
        }
    }

    pub(in crate::reader) fn arc_end(&self, start: bool) -> Mapping<Point2> {
        let Self::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } = self
        else {
            return Err("the sketch point's position is missing".into());
        };
        let angle = if start { *start_angle } else { *end_angle };
        Ok(Point2 {
            u: center.u + radius * angle.cos(),
            v: center.v + radius * angle.sin(),
        })
    }
}

/// One entity of a solved sketch.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) struct SolvedEntity {
    pub(in crate::reader) id: SketchEntityId,
    pub(in crate::reader) construction: bool,
    pub(in crate::reader) endpoint_refs: Vec<String>,
    pub(in crate::reader) geometry: SolvedGeometry,
}

impl SolvedEntity {
    pub(in crate::reader) fn wire(&self, sketch: &SketchId) -> Value {
        json!({
            "id": self.id.as_str(),
            "sketch": sketch.as_str(),
            "endpoint_refs": self.endpoint_refs,
            "construction": self.construction,
            "geometry": self.geometry.json(),
        })
    }

    /// The entity as the design states it in `sketch`.
    pub(in crate::reader) fn planar(&self, sketch: &SketchId) -> Mapping<SketchEntity<Planar>> {
        Ok(SketchEntity {
            id: self.id.clone(),
            sketch: sketch.clone(),
            definition: self.geometry.design()?,
            roles: Vec::new(),
            construction: Some(self.construction),
            centerline: None,
            native: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        })
    }
}

/// A point on a solved entity: the entity itself, or an end or centre.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) struct Locus {
    pub(in crate::reader) kind: LocusKind,
    pub(in crate::reader) entity: SketchEntityId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::reader) enum LocusKind {
    Entity,
    Start,
    End,
    Center,
}

/// The second point of a Horizontal or Vertical relation between two points.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) enum Aligned {
    /// A point of the sketch.
    Locus(Locus),
    /// The model origin.
    Origin,
}

/// A vertex of the state before the sketch, in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) struct ModelVertex {
    pub(in crate::reader) id: String,
    pub(in crate::reader) at: [f64; 3],
}

/// What one relation of a solved sketch states.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) enum Relation {
    Fixed {
        of: SketchEntityId,
    },
    /// `of` is a line when `with` is absent; otherwise `of` and `with` are
    /// two points that share the sketch's v coordinate.
    Horizontal {
        of: Locus,
        with: Option<Aligned>,
    },
    /// `of` is a line when `with` is absent; otherwise `of` and `with` are
    /// two points that share the sketch's u coordinate.
    Vertical {
        of: Locus,
        with: Option<Aligned>,
    },
    Parallel {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Perpendicular {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Tangent {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Equal {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Concentric {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Coincident {
        first: Locus,
        second: Locus,
    },
    /// The point lies on the model origin, at `origin` in the sketch.
    OnOrigin {
        point: Locus,
        origin: [f64; 2],
    },
    Midpoint {
        point: Locus,
        carrier: SketchEntityId,
    },
    /// The point lies on a vertex of the model the sketch is drawn on.
    OnModelVertex {
        point: Locus,
        vertex: ModelVertex,
        /// The feature that made the vertex's body.
        maker: Option<FeatureId>,
    },
    /// The point lies on the middle of a straight edge of the model the sketch is drawn on.
    AtModelMidpoint {
        point: Locus,
        edge: EdgeSample,
        /// The feature that made the edge's body.
        maker: Option<FeatureId>,
    },
    /// The middle of the line lies on the model origin, at the sketch origin.
    CenteredOnOrigin {
        line: SketchEntityId,
    },
    /// `first` and `second` mirror each other about the line `axis`.
    Symmetric {
        first: Locus,
        second: Locus,
        axis: SketchEntityId,
    },
    Length {
        of: SketchEntityId,
        value: ParameterId,
    },
    UnsupportedDistance,
    Distance {
        first: Locus,
        axis: Option<bool>,
        second: Locus,
        value: ParameterId,
    },
    Angle {
        first: SketchEntityId,
        second: SketchEntityId,
        value: ParameterId,
    },
    Radius {
        of: SketchEntityId,
        value: ParameterId,
    },
    Diameter {
        of: SketchEntityId,
        value: ParameterId,
    },
    /// A stored constraint the reader does not read.
    Native,
}

/// One stored parameter of a constraint.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) enum Operand {
    /// A place on the sketch, with the row that names it where one does.
    Locus { locus: Locus, row: Option<Value> },
    /// The dimension the parameter is.
    Dimension { value: ParameterId, angular: bool },
    /// A row that states neither.
    Row(Value),
}

/// One relation of a solved sketch.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) struct SolvedRelation {
    pub(in crate::reader) id: SketchConstraintId,
    /// The `constraintType` of the row that states the relation.
    pub(in crate::reader) constraint_type: String,
    pub(in crate::reader) relation: Relation,
    /// The stored parameters, in stored order.
    pub(in crate::reader) operands: Vec<Operand>,
}

/// One solved sketch parsed from a `newSketch` feature record.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) struct SolvedSketch {
    pub(in crate::reader) id: SketchId,
    pub(in crate::reader) owner: String,
    pub(in crate::reader) name: Option<String>,
    pub(in crate::reader) frame: SketchFrame,
    /// The entities the record stores.
    pub(in crate::reader) entities: Vec<SolvedEntity>,
    /// The construction lines that carry its midpoints.
    pub(in crate::reader) carriers: Vec<SolvedEntity>,
    pub(in crate::reader) relations: Vec<SolvedRelation>,
    /// Whether `relations` lacks a stored constraint.
    pub(in crate::reader) unread: bool,
}

impl SolvedSketch {
    pub(in crate::reader) fn entity(&self, id: &str) -> Option<&SolvedEntity> {
        self.all_entities().find(|entity| entity.id.as_str() == id)
    }

    /// The stored entities, then the midpoint carriers.
    pub(in crate::reader) fn all_entities(&self) -> impl Iterator<Item = &SolvedEntity> {
        self.entities.iter().chain(&self.carriers)
    }

    pub(in crate::reader) fn has_native_geometry(&self) -> bool {
        self.entities
            .iter()
            .any(|entity| entity.geometry.is_native())
    }
}

/// The spline of `degree` over `knots` with the poles `points`.
pub(in crate::reader) fn spline(
    degree: &Value,
    knots: &[Value],
    points: &[Point2],
) -> Mapping<PcurveNurbs> {
    let degree = degree
        .as_u64()
        .and_then(|degree| u32::try_from(degree).ok())
        .ok_or("the spline degree is missing")?;
    let knots = knots
        .iter()
        .map(Value::as_f64)
        .collect::<Option<Vec<_>>>()
        .ok_or("a spline knot is not a number")?;
    PcurveNurbs::from_lanes(degree, knots, points.to_vec(), None, false)
        .map_err(|error| error.to_string())
}

pub(in crate::reader) fn mint_sketch(native: &str) -> Mapping<SketchId> {
    SketchId::mint(id("sketch", native)).map_err(|_| "the sketch id is not an id".into())
}

pub(in crate::reader) fn mint_entity(native: &str, entity: &str) -> Mapping<SketchEntityId> {
    SketchEntityId::mint(id("entity", &format!("{native}/{entity}")))
        .map_err(|_| "the sketch entity id is not an id".into())
}

pub(in crate::reader) fn mint_constraint(
    native: &str,
    entity: &str,
) -> Mapping<SketchConstraintId> {
    SketchConstraintId::mint(id("constraint", &format!("{native}/{entity}")))
        .map_err(|_| "the sketch constraint id is not an id".into())
}

pub(in crate::reader) fn find<'a>(
    sketches: &'a [SolvedSketch],
    id: &str,
) -> Option<&'a SolvedSketch> {
    sketches.iter().find(|sketch| sketch.id.as_str() == id)
}

pub(in crate::reader) fn find_entity<'a>(
    sketches: &'a [SolvedSketch],
    id: &str,
) -> Option<&'a SolvedEntity> {
    sketches.iter().find_map(|sketch| sketch.entity(id))
}

pub(in crate::reader) fn native_geometry(reason: &str) -> SolvedGeometry {
    SolvedGeometry::Native {
        native_kind: NonBlankString::new(format!("Onshape {reason}"))
            .unwrap_or_else(|| cadmpeg_core::nonblank_const!("Onshape sketch geometry")),
    }
}
