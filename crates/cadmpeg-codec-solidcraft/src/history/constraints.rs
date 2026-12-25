// SPDX-License-Identifier: Apache-2.0
//! Sketch constraints and dimensions.
//!
//! A sketch curve indexes its points, so two curves that index one point
//! share it: the point is one entity that holds a role on each curve. A
//! constraint refers to points and curves by index, and to the sketch origin
//! by point 0. A dimension binds the design parameter that its `param`
//! names, or a parameter of its own that the sketch feature owns; a driven
//! dimension of its own has a driven parameter. A constraint without a
//! neutral family is a native relation that keeps its scalar fields and its
//! operands.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ParameterId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, Planar, RadialMeasure, SketchConstraint, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::scalar::{Angle, Length};
use serde_json::Value;

use super::expr::{Kind, Scope};
use super::make;

/// The entities of a sketch's points and curves, by index.
#[derive(Debug, Default)]
pub(super) struct Loci {
    /// The point entity of each point.
    pub(super) points: BTreeMap<u64, SketchEntityId>,
    /// The entity of each curve.
    pub(super) curves: BTreeMap<u64, SketchEntityId>,
    /// The curves that are infinite lines.
    pub(super) endless: BTreeSet<u64>,
}

/// The fields of a constraint that index a point.
const POINT_FIELDS: [&str; 3] = ["p", "q", "center"];

/// The points that the constraints of the sketch record `body` refer to.
pub(super) fn point_operands(body: &Value) -> BTreeSet<u64> {
    body.get("constraints")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|constraint| POINT_FIELDS.map(|field| constraint.get(field)?.as_u64()))
        .flatten()
        .collect()
}

/// The points that a constraint of the sketch record `body` puts on one of `curves`.
pub(super) fn points_on(body: &Value, curves: &BTreeSet<u64>) -> BTreeSet<u64> {
    body.get("constraints")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|constraint| {
            constraint.get("type").and_then(Value::as_str) == Some("point_on_curve")
                && constraint
                    .get("c")
                    .and_then(Value::as_u64)
                    .is_some_and(|curve| curves.contains(&curve))
        })
        .filter_map(|constraint| constraint.get("p")?.as_u64())
        .collect()
}

/// A parameter that a dimension of the sketch states for itself.
#[derive(Debug)]
pub(super) struct DimensionParameter {
    pub(super) id: ParameterId,
    pub(super) name: String,
    pub(super) value: f64,
    pub(super) angular: bool,
    pub(super) driven: bool,
}

/// The relations of one sketch.
#[derive(Debug, Default)]
pub(super) struct Relations {
    /// The neutral and native constraints.
    pub(super) constraints: Vec<SketchConstraint<Planar>>,
    /// The parameters of dimensions without a design parameter.
    pub(super) parameters: Vec<DimensionParameter>,
    /// The design parameters that a dimension binds.
    pub(super) driven: Vec<String>,
    /// The count of native relations.
    pub(super) native: usize,
    /// The count of relations that neither a neutral nor a native record
    /// admits.
    pub(super) dropped: usize,
    /// The native relations with fields that no option states, by name.
    pub(super) omitted: Vec<(String, Vec<String>)>,
}

/// The sketch whose relations are decoded.
pub(super) struct SketchScope<'s> {
    /// The key of the sketch feature.
    pub(super) key: &'s str,
    /// The neutral sketch id.
    pub(super) sketch: &'s SketchId,
    /// The entities of the sketch.
    pub(super) loci: &'s Loci,
    /// The parameter scope.
    pub(super) scope: &'s Scope,
}

/// Dimensions whose value is an angle.
const ANGULAR: &[&str] = &["angle", "line_angle", "arc_sweep"];

/// A dimension's bound value.
#[derive(Clone)]
enum Bound {
    Length(Dimension<Length>),
    Angle(Dimension<Angle>),
}

impl Bound {
    fn length(&self) -> Option<Dimension<Length>> {
        match self {
            Self::Length(value) => Some(value.clone()),
            Self::Angle(_) => None,
        }
    }

    fn angle(&self) -> Option<Dimension<Angle>> {
        match self {
            Self::Angle(value) => Some(value.clone()),
            Self::Length(_) => None,
        }
    }

    fn scalar(self) -> ScalarDimension {
        match self {
            Self::Length(value) => ScalarDimension::Length(value),
            Self::Angle(value) => ScalarDimension::Angle(value),
        }
    }
}

impl SketchScope<'_> {
    /// The operand of the point at `index`: its entity, or the sketch origin.
    fn point(&self, index: u64) -> Option<Operand<Planar>> {
        match self.loci.points.get(&index) {
            Some(entity) => Some(Operand::Entity(entity.clone())),
            None => (index == 0).then_some(Operand::Frame(PrincipalEntity::Origin)),
        }
    }

    fn curve(&self, record: &Value, field: &str) -> Option<SketchEntityId> {
        self.loci.curves.get(&record.get(field)?.as_u64()?).cloned()
    }

    /// The relations of the sketch record `body`. `origin` is the entity of
    /// the origin point, where the sketch holds one. `placing` pairs each
    /// infinite line with a point that it passes through.
    pub(super) fn relations(
        &self,
        body: &Value,
        origin: Option<&SketchEntityId>,
        placing: &[(u64, u64)],
    ) -> Relations {
        let known_curves: BTreeSet<_> = self.loci.curves.values().cloned().collect();
        let mut relations = Relations::default();
        for curve in body
            .get("curves")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
        {
            if curve.get("fixed").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(name) = curve.get("id").and_then(Value::as_str) else {
                continue;
            };
            let entity = make::entity_id(&format!("{}:{name}", self.key));
            if known_curves.contains(&entity) {
                self.push(
                    &mut relations,
                    &format!("fixed:{name}"),
                    SketchRelation::Fixed {
                        of: Operand::Entity(entity),
                    },
                    NativeOptions::new(),
                );
            }
        }
        for record in body
            .get("constraints")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
        {
            self.constraint(record, &mut relations);
        }
        for (curve, index) in placing {
            let line = self.loci.curves.get(curve).cloned();
            if let Some((point, line)) = self.point(*index).zip(line) {
                self.push(
                    &mut relations,
                    &format!("through:{curve}:{index}"),
                    SketchRelation::Coincident {
                        a: point,
                        b: Operand::Entity(line),
                    },
                    NativeOptions::new(),
                );
            }
        }
        if let Some(origin) = origin {
            self.push(
                &mut relations,
                "origin",
                SketchRelation::Coincident {
                    a: Operand::Entity(origin.clone()),
                    b: Operand::Frame(PrincipalEntity::Origin),
                },
                NativeOptions::new(),
            );
        }
        relations
    }

    fn constraint(&self, record: &Value, relations: &mut Relations) {
        let (Some(kind), Some(name)) = (
            record.get("type").and_then(Value::as_str),
            record.get("id").and_then(Value::as_str),
        ) else {
            relations.dropped += 1;
            return;
        };
        let bound = record
            .get("value")
            .and_then(Value::as_f64)
            .map(|value| self.bind(record, name, kind, value, relations));
        if let Some(relation) = self.definition(kind, record, bound.as_ref()) {
            self.push(relations, name, relation, NativeOptions::new());
            return;
        }
        match make::text(&format!("solidcraft:{kind}")) {
            Some(native_kind) => {
                let (relation, make::Stated { options, omitted }) =
                    self.native(native_kind, record, bound);
                if !omitted.is_empty() {
                    relations.omitted.push((name.to_owned(), omitted));
                }
                self.push(relations, name, relation, options);
                relations.native += 1;
            }
            None => relations.dropped += 1,
        }
    }

    /// The parameter a dimension binds: the design parameter its `param`
    /// names, where that is of the dimension's quantity, or one of its own.
    fn bind(
        &self,
        record: &Value,
        name: &str,
        kind: &str,
        value: f64,
        relations: &mut Relations,
    ) -> Bound {
        let angular = ANGULAR.contains(&kind);
        let wanted = if angular { Kind::Angle } else { Kind::Length };
        let parameter = match record.get("param").and_then(Value::as_str) {
            Some(param)
                if self
                    .scope
                    .parameter_value(param)
                    .is_some_and(|(_, found)| found == wanted) =>
            {
                relations.driven.push(param.to_owned());
                make::parameter_id(param)
            }
            _ => {
                let id = make::parameter_id(&format!("{}:{name}", self.key));
                relations.parameters.push(DimensionParameter {
                    id: id.clone(),
                    name: name.to_owned(),
                    value,
                    angular,
                    driven: record.get("driven").and_then(Value::as_bool) == Some(true),
                });
                id
            }
        };
        if angular {
            Bound::Angle(Dimension::Parameter(parameter))
        } else {
            Bound::Length(Dimension::Parameter(parameter))
        }
    }

    fn definition(
        &self,
        kind: &str,
        record: &Value,
        bound: Option<&Bound>,
    ) -> Option<SketchRelation<Planar>> {
        let point = |field: &str| self.point(record.get(field)?.as_u64()?);
        let curve = |field: &str| self.curve(record, field);
        let operand = |field: &str| curve(field).map(Operand::Entity);
        let length = || bound.and_then(Bound::length);
        // An infinite line has no length and no middle.
        if matches!(kind, "equal" | "length" | "midpoint")
            && ["l", "a", "b"].iter().any(|field| {
                record
                    .get(field)
                    .and_then(Value::as_u64)
                    .is_some_and(|index| self.loci.endless.contains(&index))
            })
        {
            return None;
        }
        Some(match kind {
            "coincident" => SketchRelation::Coincident {
                a: point("p")?,
                b: point("q")?,
            },
            "point_on_curve" => SketchRelation::Coincident {
                a: point("p")?,
                b: operand("c")?,
            },
            "horizontal" => SketchRelation::Horizontal {
                a: operand("l")?,
                b: None,
            },
            "vertical" => SketchRelation::Vertical {
                a: operand("l")?,
                b: None,
            },
            "horizontal_points" => SketchRelation::Horizontal {
                a: point("p")?,
                b: Some(point("q")?),
            },
            "vertical_points" => SketchRelation::Vertical {
                a: point("p")?,
                b: Some(point("q")?),
            },
            "parallel" => SketchRelation::Parallel {
                a: operand("a")?,
                b: operand("b")?,
            },
            "perpendicular" => SketchRelation::Perpendicular {
                a: operand("a")?,
                b: operand("b")?,
            },
            "collinear" => SketchRelation::Collinear {
                a: operand("a")?,
                b: operand("b")?,
            },
            "tangent" => SketchRelation::Tangent {
                a: operand("a")?,
                b: operand("b")?,
                contact: None,
            },
            "equal" => SketchRelation::Equal {
                members: vec![operand("a")?, operand("b")?],
            },
            "concentric" => SketchRelation::Concentric {
                a: operand("a")?,
                b: operand("b")?,
            },
            "smooth" => SketchRelation::Curvature {
                a: operand("a")?,
                b: operand("b")?,
                contact: None,
            },
            "midpoint" => {
                let Operand::Entity(entity) = point("p")? else {
                    return None;
                };
                SketchRelation::Midpoint {
                    point: entity,
                    of: operand("l")?,
                }
            }
            "symmetric" => SketchRelation::Symmetric {
                a: point("p")?,
                b: point("q")?,
                about: operand("l")?,
            },
            "fix" => SketchRelation::Fixed { of: point("p")? },
            "distance" => SketchRelation::Distance {
                a: point("p")?,
                b: point("q")?,
                along: None,
                doubled: None,
                value: length()?,
            },
            "distance_x" | "distance_y" => SketchRelation::Distance {
                a: point("p")?,
                b: point("q")?,
                along: Some(if kind == "distance_x" {
                    DistanceAxis::Horizontal
                } else {
                    DistanceAxis::Vertical
                }),
                doubled: None,
                value: length()?,
            },
            "point_line_distance" => SketchRelation::Distance {
                a: point("p")?,
                b: operand("l")?,
                along: None,
                doubled: None,
                value: length()?,
            },
            "linear_diameter" => SketchRelation::Distance {
                a: point("p")?,
                b: operand("l")?,
                along: None,
                doubled: Some(true),
                value: length()?,
            },
            "length" => SketchRelation::Length {
                of: vec![curve("l")?],
                value: length()?,
            },
            "line_angle" => SketchRelation::Angle {
                between: AngleOperands::Between([
                    Operand::Frame(PrincipalEntity::XAxis),
                    operand("l")?,
                ]),
                sector: None,
                value: bound.and_then(Bound::angle)?,
            },
            "angle" if record.get("flip").and_then(Value::as_bool) != Some(true) => {
                SketchRelation::Angle {
                    between: AngleOperands::Between([operand("a")?, operand("b")?]),
                    sector: None,
                    value: bound.and_then(Bound::angle)?,
                }
            }
            "radius" | "diameter" => SketchRelation::Radial {
                of: curve("c")?,
                measure: if kind == "radius" {
                    RadialMeasure::Radius
                } else {
                    RadialMeasure::Diameter
                },
                value: length()?,
            },
            _ => return None,
        })
    }

    /// A native relation of `kind`: the operands its fields index, its bound
    /// value, and its other scalar fields.
    fn native(
        &self,
        kind: cadmpeg_core::text::NonBlankString,
        record: &Value,
        bound: Option<Bound>,
    ) -> (SketchRelation<Planar>, make::Stated) {
        let mut operands = Vec::new();
        let mut skip = vec!["id", "type", "param", "driven", "text", "value"];
        for field in ["l", "c", "a", "b", "p", "q", "center"] {
            let Some(index) = record.get(field).and_then(Value::as_u64) else {
                continue;
            };
            let operand = if POINT_FIELDS.contains(&field) {
                self.point(index)
            } else {
                self.loci.curves.get(&index).cloned().map(Operand::Entity)
            };
            // An index that names no entity stays a scalar field.
            if let Some(operand) = operand {
                operands.push(operand);
                skip.push(field);
            }
        }
        (
            SketchRelation::Native {
                kind,
                operands,
                values: bound.map(Bound::scalar).into_iter().collect(),
            },
            make::options(record, &skip),
        )
    }

    fn push(
        &self,
        relations: &mut Relations,
        name: &str,
        relation: SketchRelation<Planar>,
        native_options: NativeOptions,
    ) {
        relations.constraints.push(SketchConstraint {
            id: make::constraint_id(&format!("{}:{name}", self.key)),
            sketch: self.sketch.clone(),
            relation,
            name: None,
            active: None,
            native_options,
            source_settings: NativeOptions::new(),
            native_ref: None,
        });
    }
}
