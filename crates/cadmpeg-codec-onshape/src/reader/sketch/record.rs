// SPDX-License-Identifier: Apache-2.0
//! The solved sketch a Part Studio feature record states.
//!
//! Regions, the design sketch builder, and sketch-entity selections read this
//! record. The v10 sketch arenas are a copy for writers.

use std::collections::BTreeSet;

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::sketches::{
    Sketch, SketchConstraintId, SketchEntity, SketchEntityId, SketchGeometry,
    SketchGeometryDefinition, SketchId,
};
use serde_json::Value;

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
    Native {
        native_kind: String,
    },
    /// A stored curve kind the design does not state.
    Uncovered,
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
            Self::Native { .. } => "native",
            Self::Uncovered => "uncovered",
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
            Self::Native { native_kind } => {
                json!({"kind": "native", "native_kind": native_kind})
            }
            Self::Uncovered => json!({"kind": "uncovered"}),
        }
    }

    pub(in crate::reader) fn arena(&self) -> Mapping<SketchGeometry> {
        if matches!(self, Self::Uncovered) {
            return Err("the sketch curve kind has no design form".into());
        }
        json::from_value(self.json())
            .map_err(|error| format!("sketch geometry admission failed ({error})"))
    }

    fn from_model(geometry: &SketchGeometry) -> Self {
        use SketchGeometryDefinition as Kind;
        match geometry.definition().to_raw() {
            Kind::Point { position } => Self::Point { position },
            Kind::Line { start, end } => Self::Line { start, end },
            Kind::Circle { center, radius } => Self::Circle {
                center,
                radius: radius.get(),
            },
            Kind::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Self::Arc {
                center,
                radius: radius.get(),
                start_angle: start_angle.get(),
                end_angle: end_angle.get(),
            },
            Kind::Ellipse {
                center,
                major_angle,
                radii,
                bounds,
            } => Self::Ellipse {
                center,
                major_angle: major_angle.get(),
                major_radius: radii.major_radius.get(),
                minor_radius: radii.minor_radius.get(),
                bounds: bounds.map(|[start, end]| [start.get(), end.get()]),
            },
            Kind::Native { native_kind } => Self::Native {
                native_kind: native_kind.as_str().to_owned(),
            },
            _ => Self::Uncovered,
        }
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

    fn arena(&self, sketch: &SketchId) -> Mapping<SketchEntity> {
        Ok(
            SketchEntity::new(self.id.clone(), sketch.clone(), self.geometry.arena()?)
                .with_construction(self.construction)
                .with_endpoint_refs(self.endpoint_refs.clone()),
        )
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

impl Locus {
    pub(in crate::reader) fn json(&self) -> Value {
        json!({"kind": self.kind.as_str(), "value": self.entity.as_str()})
    }
}

impl LocusKind {
    pub(in crate::reader) const fn as_str(self) -> &'static str {
        match self {
            Self::Entity => "entity",
            Self::Start => "start",
            Self::End => "end",
            Self::Center => "center",
        }
    }
}

/// One relation of a solved sketch, in the form the design builder already reads.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) struct SolvedRelation {
    pub(in crate::reader) id: SketchConstraintId,
    pub(in crate::reader) definition: Value,
    pub(in crate::reader) active: Option<bool>,
    pub(in crate::reader) driving: Option<bool>,
}

impl SolvedRelation {
    fn arena(&self, sketch: &SketchId) -> Mapping<cadmpeg_ir::sketches::SketchConstraint> {
        json::from_value(json!({
            "id": self.id.as_str(),
            "sketch": sketch.as_str(),
            "definition": self.definition,
        }))
        .map_err(|error| format!("the resolved construction is not supported yet ({error})"))
    }
}

/// One solved sketch parsed from a `newSketch` feature record.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::reader) struct SolvedSketch {
    pub(in crate::reader) id: SketchId,
    pub(in crate::reader) owner: String,
    pub(in crate::reader) name: Option<String>,
    pub(in crate::reader) frame: Option<SketchFrame>,
    pub(in crate::reader) entities: Vec<SolvedEntity>,
    /// Source entities occupy `entities[..source_count]`. Midpoint carriers
    /// follow, so the arena copy can push source entities, the sketch, then
    /// the carriers.
    pub(in crate::reader) source_count: usize,
    pub(in crate::reader) relations: Vec<SolvedRelation>,
}

impl SolvedSketch {
    pub(in crate::reader) fn entity(&self, id: &str) -> Option<&SolvedEntity> {
        self.entities.iter().find(|entity| entity.id.as_str() == id)
    }

    pub(in crate::reader) fn has_native_geometry(&self) -> bool {
        self.entities
            .iter()
            .any(|entity| entity.geometry.is_native())
    }

    /// A copy of a v10 sketch already on the IR, for a sketch that did not
    /// come from a Part Studio feature record.
    fn from_model(source: &Sketch, owner: &str, entities: &[SketchEntity]) -> Self {
        let frame = source
            .placement
            .resolved()
            .map(|(origin, normal, u_axis)| SketchFrame {
                origin: (*origin.as_raw()).into(),
                normal: (*normal.as_raw()).into(),
                u_axis: (*u_axis.as_raw()).into(),
            });
        let entities: Vec<_> = entities
            .iter()
            .filter(|entity| entity.sketch == source.id)
            .map(|entity| SolvedEntity {
                id: entity.id().clone(),
                construction: entity.construction,
                endpoint_refs: entity.endpoint_refs.clone(),
                geometry: SolvedGeometry::from_model(&entity.geometry),
            })
            .collect();
        let source_count = entities.len();
        Self {
            id: source.id.clone(),
            owner: owner.to_owned(),
            name: source.name.clone(),
            frame,
            entities,
            source_count,
            relations: Vec::new(),
        }
    }

    /// The sketch arena's copy of this record.
    pub(in crate::reader) fn arena_sketch(&self) -> Mapping<Sketch> {
        let placement = match self.frame {
            Some(frame) => json!({"kind": "resolved", "frame": frame.json()}),
            None => json!({"kind": "unresolved"}),
        };
        let mut sketch = json!({
            "id": self.id.as_str(),
            "placement": placement,
            "profiles": [],
        });
        if let Some(name) = &self.name {
            sketch
                .as_object_mut()
                .ok_or("sketch is missing")?
                .insert("name".into(), json!(name));
        }
        json::from_value(sketch)
            .map_err(|error| format!("the resolved construction is not supported yet ({error})"))
    }

    /// The sketch-entity arena's copies of this record's entities.
    pub(in crate::reader) fn arena_entities(&self) -> Mapping<Vec<SketchEntity>> {
        self.entities
            .iter()
            .map(|entity| entity.arena(&self.id))
            .collect()
    }

    fn arena_constraints(&self) -> Mapping<Vec<cadmpeg_ir::sketches::SketchConstraint>> {
        self.relations
            .iter()
            .map(|relation| relation.arena(&self.id))
            .collect()
    }

    /// Copies this record into the v10 sketch arenas for writers.
    pub(in crate::reader) fn arena(&self, model: &mut Model) -> Mapping<()> {
        let source = self.source_count.min(self.entities.len());
        for entity in &self.entities[..source] {
            model.sketch_entities.push(entity.arena(&self.id)?);
        }
        model.sketches.push(self.arena_sketch()?);
        for entity in &self.entities[source..] {
            model.sketch_entities.push(entity.arena(&self.id)?);
        }
        for constraint in self.arena_constraints()? {
            model.sketch_constraints.push(constraint);
        }
        Ok(())
    }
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

/// Copy each v10 sketch a model feature names that the Part Studio record
/// did not already hold, so design projection still isolates one sketch.
pub(in crate::reader) fn admit_model_sketches(model: &Model, solved: &mut Vec<SolvedSketch>) {
    let mut known: BTreeSet<String> = solved
        .iter()
        .map(|sketch| sketch.id.as_str().to_owned())
        .collect();
    for feature in &model.features {
        let FeatureOperation::Sketch { sketch } = feature.evaluation.definition().operation()
        else {
            continue;
        };
        let Some(id) = sketch.id() else {
            continue;
        };
        if !known.insert(id.as_str().to_owned()) {
            continue;
        }
        let Some(source) = model.sketches.iter().find(|row| &row.id == id) else {
            continue;
        };
        solved.push(SolvedSketch::from_model(
            source,
            feature.id.as_str(),
            &model.sketch_entities,
        ));
    }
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
    let kind = format!("Onshape {reason}");
    let native_kind = NonBlankString::new(kind.clone())
        .map_or_else(|| "Onshape unsupported sketch geometry".into(), |_| kind);
    SolvedGeometry::Native { native_kind }
}
