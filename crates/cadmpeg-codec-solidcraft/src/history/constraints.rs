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

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::ids::{ParameterId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleSector, DistanceAxis, Operand, Planar, RadialMeasure, SketchConstraint, SketchRelation,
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

#[derive(Debug)]
pub(super) struct Loci {
    pub(super) points: BTreeMap<u64, SketchEntityId>,
    pub(super) curves: BTreeMap<u64, SketchEntityId>,
    pub(super) positions: BTreeMap<SketchEntityId, [f64; 2]>,
    pub(super) classes: BTreeMap<SketchEntityId, EntityClass>,
    pub(super) bounded: BTreeMap<SketchEntityId, bool>,
    pub(super) roles: BTreeMap<(SketchEntityId, CurvePoint), SketchEntityId>,
    pub(super) endless: BTreeSet<u64>,
    /// The points that are `fixed` in their own record.
    pub(super) fixed: BTreeMap<u64, String>,
    origin: SketchEntityId,
}

impl Loci {
    pub(super) fn new(key: &str) -> Self {
        Self {
            points: BTreeMap::new(),
            curves: BTreeMap::new(),
            positions: BTreeMap::new(),
            classes: BTreeMap::new(),
            bounded: BTreeMap::new(),
            roles: BTreeMap::new(),
            endless: BTreeSet::new(),
            fixed: BTreeMap::new(),
            origin: make::entity_id(&format!("{key}:0:origin")),
        }
    }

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

    fn position(&mut self, (entity, _): Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
        let origin = (*entity == self.origin).then_some([0.0; 2]);
        origin.or_else(|| self.positions.get(entity).copied())
    }

    fn class(&self, entity: &SketchEntityId) -> Option<EntityClass> {
        Some(
            self.classes
                .get(entity)
                .copied()
                .unwrap_or(EntityClass::Point),
        )
    }

    fn bounded(&self, entity: &SketchEntityId) -> Option<bool> {
        self.bounded.get(entity).copied()
    }
}

const POINT_FIELDS: [&str; 3] = ["p", "q", "center"];

pub(super) fn point_operands(body: &Value) -> BTreeSet<u64> {
    body.get("constraints")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|constraint| POINT_FIELDS.map(|field| constraint.get(field)?.as_u64()))
        .flatten()
        .collect()
}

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

#[derive(Debug)]
pub(super) struct DimensionParameter {
    pub(super) id: ParameterId,
    pub(super) name: String,
    pub(super) value: f64,
    pub(super) angular: bool,
    pub(super) driven: bool,
}

#[derive(Debug, Default)]
pub(super) struct Relations {
    pub(super) constraints: Vec<SketchConstraint<Planar>>,
    pub(super) parameters: Vec<DimensionParameter>,
    pub(super) driven: Vec<String>,
    pub(super) native: usize,
    pub(super) dropped: usize,
    pub(super) unlinked_params: usize,
    pub(super) omitted: Vec<(String, Vec<String>)>,
}

pub(super) struct SketchScope<'s> {
    pub(super) key: &'s str,
    pub(super) sketch: &'s SketchId,
    pub(super) loci: &'s Loci,
    pub(super) scope: &'s Scope,
}

const ANGULAR: &[&str] = &["angle", "line_angle", "arc_sweep"];
const LINEAR: &[&str] = &[
    "distance",
    "distance_x",
    "distance_y",
    "point_line_distance",
    "linear_diameter",
    "point_circle_distance",
    "line_circle_distance",
    "circle_circle_distance",
    "length",
    "radius",
    "diameter",
    "arc_length",
    "offset_distance",
];

impl SketchScope<'_> {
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
        let records = body
            .get("constraints")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        for (index, name) in &self.loci.fixed {
            let stated = records.iter().any(|record| {
                record["type"] == "fix"
                    && record["id"].is_string()
                    && record["p"].as_u64() == Some(*index)
            });
            if let (false, Some(point)) = (stated, self.loci.points.get(index)) {
                self.push(
                    &mut relations,
                    &format!("fixed:{name}"),
                    SketchRelation::Fixed {
                        of: Operand::Entity(point.clone()),
                    },
                    NativeOptions::new(),
                );
            }
        }
        for record in records {
            self.constraint(record, &mut relations);
        }
        let mut known_entities: Option<BTreeSet<SketchEntityId>> = None;
        for (section, kind, name_prefix) in [
            ("offsets", "solidcraft:offset", "offset"),
            ("patterns", "solidcraft:pattern", "pattern"),
        ] {
            let Some(value) = body.get(section).filter(|value| !value.is_null()) else {
                continue;
            };
            let Some(items) = value.as_array() else {
                relations.dropped = relations
                    .dropped
                    .checked_add(1)
                    .unwrap_or(relations.dropped);
                continue;
            };
            if items.is_empty() {
                continue;
            }
            let Some(native_kind) = make::text(kind) else {
                relations.dropped = relations
                    .dropped
                    .checked_add(items.len())
                    .unwrap_or(relations.dropped);
                continue;
            };
            let known_entities = known_entities.get_or_insert_with(|| {
                known_curves
                    .iter()
                    .chain(self.loci.points.values())
                    .cloned()
                    .collect()
            });
            for (index, item) in items.iter().enumerate() {
                if !item.is_object() {
                    relations.dropped = relations
                        .dropped
                        .checked_add(1)
                        .unwrap_or(relations.dropped);
                    continue;
                }
                let name = format!("{name_prefix}:{index}");
                let operands = ["sources", "outputs", "entities"]
                    .into_iter()
                    .flat_map(|field| {
                        item.get(field)
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                    })
                    .filter_map(|entry| {
                        entry
                            .as_str()
                            .or_else(|| entry.get(0).and_then(Value::as_str))
                    })
                    .filter_map(|entity_name| {
                        let entity = make::entity_id(&format!("{}:{entity_name}", self.key));
                        known_entities
                            .contains(&entity)
                            .then_some(Operand::Entity(entity))
                    })
                    .collect();
                let make::Stated { options, omitted } = make::options(item, &[]);
                if !omitted.is_empty() {
                    relations.omitted.push((name.clone(), omitted));
                }
                self.push(
                    &mut relations,
                    &name,
                    SketchRelation::Native {
                        kind: native_kind.clone(),
                        operands,
                        values: Vec::new(),
                    },
                    options,
                );
                relations.native = relations.native.checked_add(1).unwrap_or(relations.native);
            }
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
            relations.dropped = relations
                .dropped
                .checked_add(1)
                .unwrap_or(relations.dropped);
            return;
        };
        let bound = match record.get("value").and_then(Value::as_f64) {
            Some(value) => self.bind(record, name, kind, value, relations),
            None => {
                if record
                    .get("param")
                    .and_then(Value::as_str)
                    .is_some_and(|p| !p.is_empty())
                {
                    relations.unlinked_params = relations
                        .unlinked_params
                        .checked_add(1)
                        .unwrap_or(relations.unlinked_params);
                }
                None
            }
        };
        let typed = stated(kind, record, self.loci)
            .and_then(|stated| stated.typed(&mut &*self.loci, bound.as_ref(), false));
        if let Some(Statement::Relations(mut relation, _)) = typed {
            if kind == "angle" {
                if let SketchRelation::Angle { sector, .. } = &mut relation {
                    *sector = Some(AngleSector::Directed {
                        second_reversed: record.get("flip").and_then(Value::as_bool) == Some(true),
                        clockwise: false,
                    });
                }
            }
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
                relations.native = relations.native.checked_add(1).unwrap_or(relations.native);
            }
            None => {
                relations.dropped = relations
                    .dropped
                    .checked_add(1)
                    .unwrap_or(relations.dropped);
            }
        }
    }

    fn bind(
        &self,
        record: &Value,
        name: &str,
        kind: &str,
        value: f64,
        relations: &mut Relations,
    ) -> Option<ScalarDimension> {
        let wanted = if ANGULAR.contains(&kind) {
            Kind::Angle
        } else if LINEAR.contains(&kind) {
            Kind::Length
        } else {
            if record
                .get("param")
                .and_then(Value::as_str)
                .is_some_and(|p| !p.is_empty())
            {
                relations.unlinked_params = relations
                    .unlinked_params
                    .checked_add(1)
                    .unwrap_or(relations.unlinked_params);
            }
            return None;
        };
        let angular = wanted == Kind::Angle;
        let quantity = if angular {
            Quantity::ANGLE
        } else {
            Quantity::LENGTH
        };
        let parameter = match record.get("param").and_then(Value::as_str) {
            Some(param)
                if self.scope.parameter_value(param).is_some_and(|(_, found)| {
                    let held = match found {
                        Kind::Angle => Some(cadmpeg_ir::design::units::ValueKind::Quantity(
                            Quantity::ANGLE,
                        )),
                        Kind::Length => Some(cadmpeg_ir::design::units::ValueKind::Quantity(
                            Quantity::LENGTH,
                        )),
                        Kind::Unitless => None,
                    };
                    cadmpeg_ir::design::parameter::dimension_binding(held.as_ref(), quantity, false)
                        == cadmpeg_ir::design::parameter::DimensionBinding::Parameter
                }) =>
            {
                relations.driven.push(param.to_owned());
                make::parameter_id(param)
            }
            other => {
                if other.is_some_and(|param| !param.is_empty()) {
                    relations.unlinked_params = relations
                        .unlinked_params
                        .checked_add(1)
                        .unwrap_or(relations.unlinked_params);
                }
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
        ScalarDimension::bound(parameter, quantity)
    }

    fn native(
        &self,
        kind: cadmpeg_core::text::NonBlankString,
        record: &Value,
        bound: Option<ScalarDimension>,
    ) -> (SketchRelation<Planar>, make::Stated) {
        let mut operands = Vec::new();
        let mut fields = Vec::new();
        let mut skip = vec!["id", "type"];
        if bound.is_some() {
            skip.extend(["param", "value"]);
        }
        for field in ["l", "c", "a", "b", "p", "q", "center"] {
            let Some(index) = record.get(field).and_then(Value::as_u64) else {
                continue;
            };
            let operand = if POINT_FIELDS.contains(&field) {
                self.loci.point(index)
            } else {
                self.loci.curves.get(&index)
            };
            if let Some(operand) = operand {
                operands.push(self.loci.entity(operand));
                fields.push(field);
                skip.push(field);
            }
        }
        let mut stated = make::options(record, &skip);
        if !fields.is_empty() {
            if let Some(key) = make::codec_name("operand_fields") {
                stated.options.insert(
                    key,
                    cadmpeg_ir::design::options::NativeOption::text(fields.join(",").as_str()),
                );
            }
        }
        (
            SketchRelation::Native {
                kind,
                operands,
                values: bound.into_iter().collect(),
            },
            stated,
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
            native_options,
            ..SketchConstraint::new(
                make::constraint_id(&format!("{}:{name}", self.key)),
                self.sketch.clone(),
                relation,
            )
        });
    }
}

fn stated<'l>(kind: &str, record: &Value, loci: &'l Loci) -> Option<StatedRelation<'l, Planar>> {
    use StatedRelation as Stated;
    let index = |field: &str| record.get(field)?.as_u64();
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
    let number = record.get("value").and_then(Value::as_f64);
    let distance = |between, along| Stated::Distance {
        between,
        along,
        doubled: kind == "linear_diameter",
        signed: number.is_some_and(|value| value < 0.0),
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
        "angle" => Stated::Angle(curves()?),
        "radius" => radial(RadialMeasure::Radius)?,
        "diameter" => radial(RadialMeasure::Diameter)?,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::ops::sketch::{AngleSector, SketchRelation};
    use cadmpeg_ir::design::stated_relation::EntityClass;

    use super::super::expr::Scope;
    use super::super::make;
    use super::{Loci, SketchScope};

    #[test]
    fn a_flipped_angle_states_a_directed_sector() {
        let mut loci = Loci::new("sketch");
        let first = make::entity_id("a");
        let second = make::entity_id("b");
        loci.curves.insert(1, first.clone());
        loci.curves.insert(2, second.clone());
        loci.classes.insert(first, EntityClass::Line);
        loci.classes.insert(second, EntityClass::Line);
        let sketch = make::sketch_id("sketch");
        let scope = Scope::of(&[]);
        let reader = SketchScope {
            key: "sketch",
            sketch: &sketch,
            loci: &loci,
            scope: &scope,
        };
        for (flip, reversed) in [(false, false), (true, true)] {
            let mut record = cadmpeg_core::json!({
                "constraints": [{
                    "type": "angle",
                    "id": "ang",
                    "a": 1,
                    "b": 2,
                    "value": 0.5
                }]
            });
            if flip {
                record["constraints"][0]["flip"] = cadmpeg_core::json!(true);
            }
            let relations = reader.relations(&record, None, &[]);
            let sector =
                relations
                    .constraints
                    .iter()
                    .find_map(|constraint| match &constraint.relation {
                        SketchRelation::Angle { sector, .. } => Some(sector.clone()),
                        _ => None,
                    });
            assert_eq!(
                sector,
                Some(Some(AngleSector::Directed {
                    second_reversed: reversed,
                    clockwise: false,
                })),
                "flip {flip}"
            );
        }
    }
}
