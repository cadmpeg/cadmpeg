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
use cadmpeg_ir::design::ids::{ParameterId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DistanceAxis, Operand, Planar, RadialMeasure, SketchConstraint, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::stated_relation::{
    CurvePoint, EntityClass, Place, SketchPlaces, StatedRelation, Statement,
};
use cadmpeg_ir::design::units::Quantity;
use serde_json::Value;

use super::expr::{Kind, Scope};
use super::make;

/// The entities of a sketch's points and curves, by index.
#[derive(Debug)]
pub(super) struct Loci {
    /// The point entity of each point.
    pub(super) points: BTreeMap<u64, SketchEntityId>,
    /// The entity of each curve.
    pub(super) curves: BTreeMap<u64, SketchEntityId>,
    /// The class of each curve.
    pub(super) classes: BTreeMap<SketchEntityId, EntityClass>,
    /// The point entity at each point of a curve.
    pub(super) roles: BTreeMap<(SketchEntityId, CurvePoint), SketchEntityId>,
    /// The curves that are infinite lines.
    pub(super) endless: BTreeSet<u64>,
    /// The name that a relation has for the origin of a sketch without a
    /// point there. No entity has it.
    origin: SketchEntityId,
}

impl Loci {
    /// The loci of the sketch feature `key`, before its points and curves.
    pub(super) fn new(key: &str) -> Self {
        Self {
            points: BTreeMap::new(),
            curves: BTreeMap::new(),
            classes: BTreeMap::new(),
            roles: BTreeMap::new(),
            endless: BTreeSet::new(),
            origin: make::entity_id(&format!("{key}:0:origin")),
        }
    }

    /// The point at `index`: its entity, or the origin of the sketch.
    fn point(&self, index: u64) -> Option<&SketchEntityId> {
        self.points
            .get(&index)
            .or_else(|| (index == 0).then_some(&self.origin))
    }
}

/// Each entity that a relation names is a curve or a point of the sketch.
impl SketchPlaces<Planar> for &Loci {
    fn entity(&self, entity: &SketchEntityId) -> Operand<Planar> {
        if *entity == self.origin {
            Operand::Frame(PrincipalEntity::Origin)
        } else {
            Operand::Entity(entity.clone())
        }
    }

    fn point(&mut self, curve: &SketchEntityId, point: CurvePoint) -> Option<Operand<Planar>> {
        let point = self.roles.get(&(curve.clone(), point))?;
        Some(Operand::Entity(point.clone()))
    }

    fn position(&mut self, _: Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
        None
    }

    fn class(&self, entity: &SketchEntityId) -> Option<EntityClass> {
        Some(
            self.classes
                .get(entity)
                .copied()
                .unwrap_or(EntityClass::Point),
        )
    }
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

impl SketchScope<'_> {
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
            let line = self.loci.curves.get(curve);
            if let Some((point, line)) = self.loci.point(*index).zip(line) {
                self.push(
                    &mut relations,
                    &format!("through:{curve}:{index}"),
                    SketchRelation::Coincident {
                        a: self.loci.entity(point),
                        b: self.loci.entity(line),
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
            .and_then(|value| self.bind(record, name, kind, value, relations));
        let typed = stated(kind, record, self.loci)
            .and_then(|stated| stated.typed(&mut &*self.loci, bound.as_ref(), false));
        if let Some(Statement::Relations(relation, _)) = typed {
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
    ) -> Option<ScalarDimension> {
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
        let quantity = if angular {
            Quantity::ANGLE
        } else {
            Quantity::LENGTH
        };
        ScalarDimension::bound(parameter, quantity)
    }

    /// A native relation of `kind`: the operands its fields index, its bound
    /// value, and its other scalar fields.
    fn native(
        &self,
        kind: cadmpeg_core::text::NonBlankString,
        record: &Value,
        bound: Option<ScalarDimension>,
    ) -> (SketchRelation<Planar>, make::Stated) {
        let mut operands = Vec::new();
        let mut skip = vec!["id", "type", "param", "driven", "text", "value"];
        for field in ["l", "c", "a", "b", "p", "q", "center"] {
            let Some(index) = record.get(field).and_then(Value::as_u64) else {
                continue;
            };
            let operand = if POINT_FIELDS.contains(&field) {
                self.loci.point(index)
            } else {
                self.loci.curves.get(&index)
            };
            // An index that names no entity stays a scalar field.
            if let Some(operand) = operand {
                operands.push(self.loci.entity(operand));
                skip.push(field);
            }
        }
        (
            SketchRelation::Native {
                kind,
                operands,
                values: bound.into_iter().collect(),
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

/// What the constraint `record` of `kind` states on `loci`. A coordinate
/// distance has the sign of the difference from its first point to its second.
fn stated<'l>(kind: &str, record: &Value, loci: &'l Loci) -> Option<StatedRelation<'l, Planar>> {
    use StatedRelation as Stated;
    let index = |field: &str| record.get(field)?.as_u64();
    // An infinite line has no length and no middle.
    if matches!(kind, "equal" | "length" | "midpoint")
        && ["l", "a", "b"]
            .iter()
            .any(|field| index(field).is_some_and(|curve| loci.endless.contains(&curve)))
    {
        return None;
    }
    let point = |field: &str| Some((loci.point(index(field)?)?, None));
    let curve = |field: &str| loci.curves.get(&index(field)?);
    let whole = |field: &str| Some((curve(field)?, None));
    let curves = || Some([whole("a")?, whole("b")?]);
    let distance = |between, along| Stated::Distance {
        between,
        along,
        doubled: kind == "linear_diameter",
        signed: true,
    };
    let radial = |measure| {
        Some(Stated::Radial {
            of: vec![curve("c")?],
            measure,
        })
    };
    Some(match kind {
        "coincident" => Stated::Coincident(vec![point("p")?, point("q")?]),
        "point_on_curve" => Stated::Coincident(vec![point("p")?, whole("c")?]),
        "horizontal" => Stated::Horizontal(whole("l")?, None),
        "vertical" => Stated::Vertical(whole("l")?, None),
        "horizontal_points" => Stated::Horizontal(point("p")?, Some(point("q")?)),
        "vertical_points" => Stated::Vertical(point("p")?, Some(point("q")?)),
        "parallel" => Stated::Parallel(curves()?),
        "perpendicular" => Stated::Perpendicular(curves()?),
        "collinear" => Stated::Collinear(curves()?),
        "tangent" => Stated::Tangent(curves()?),
        "equal" => Stated::Equal(curves()?),
        "concentric" => Stated::Concentric(curves()?),
        "smooth" => Stated::Curvature(curves()?),
        "midpoint" => Stated::Midpoint {
            point: point("p")?,
            of: curve("l")?,
        },
        "symmetric" => Stated::Symmetric {
            members: [point("p")?, point("q")?],
            about: whole("l")?,
        },
        "fix" => Stated::Fixed(point("p")?),
        "distance" => distance([point("p")?, point("q")?], DistanceAxis::Aligned),
        "distance_x" => distance([point("p")?, point("q")?], DistanceAxis::Horizontal),
        "distance_y" => distance([point("p")?, point("q")?], DistanceAxis::Vertical),
        "point_line_distance" | "linear_diameter" => {
            distance([point("p")?, whole("l")?], DistanceAxis::Aligned)
        }
        "length" => Stated::Length(curve("l")?),
        "line_angle" => Stated::AngleToAxis(whole("l")?, PrincipalEntity::XAxis),
        "angle" if record.get("flip").and_then(Value::as_bool) != Some(true) => {
            Stated::Angle(curves()?)
        }
        "radius" => radial(RadialMeasure::Radius)?,
        "diameter" => radial(RadialMeasure::Diameter)?,
        _ => return None,
    })
}
