// SPDX-License-Identifier: Apache-2.0
//! Sketches (§6.1): each section the decoder reads, with its entities and
//! its constraints.
//!
//! A curve's stored end is the point entity of its endpoint record, with a
//! `Start` or `End` role; a centre a constraint names is a point entity
//! with a `Center` role. The decoder reads no section's support references,
//! so a sketch's plane states the stored frame where the decoder reads one,
//! and otherwise one input with no role and an `Unread` selection of the
//! support (§5.9). A relation row that states no relation of the vocabulary
//! keeps its operands and values as a `Native` relation.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, FrameValue, InputReference, ScalarDimension,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, Contact, DefiningRole, DistanceAxis, EntityDefinition, EntityForm, EntityRole,
    Operand, Planar, PlanarCurve, RadialMeasure, Sketch, SketchConstraint, SketchEntity,
    SketchPlane, SketchRelation, SketchSolve,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::IdentityNamespace;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2, UnitVector3};

use super::names::Names;
use super::options;
use crate::container::ContainerScan;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{Extrude, FillBoundary, Operation, Profile, Revolve};
use crate::decode::section::relation::{SectionLocus, SectionRelationKind};
use crate::decode::section::{Section, SectionCurve, SectionGeometry};
use crate::decode::sketch::axis::SectionAxis;
use crate::decode::sketch_ids::{
    feature_definition_has_sketch_design, model_sketch_id, section_owner_feature_id,
    sketch_feature_id,
};
use crate::decode::uniqueness::exactly_one;

const SKETCH_POINT: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "sketch_point");
const SKETCH_CENTER: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "sketch_center");

/// A point entity agrees with a curve end it is joined to within this
/// distance, in millimetres.
const END_AGREEMENT: f64 = 1e-6;

/// Which feature owns each section the decoder reads (§6.1): the sketch
/// feature whose row holds it, else the feature whose operation names it as
/// its profile, else the feature its definition record names. A section no
/// feature of the timeline holds is outside the timeline, in a sketch feature
/// of its own (§5.2).
pub(super) struct Owners<'a> {
    sketches: BTreeMap<&'a SketchId, FeatureId>,
    /// The section each feature's operation names.
    profiles: BTreeMap<&'a FeatureId, &'a SketchId>,
    /// The sketch of each listed sketch feature.
    listed: BTreeMap<FeatureId, &'a SketchId>,
    /// The section each feature owns whose role in its operation is not read.
    held: BTreeMap<FeatureId, &'a SketchId>,
    outside: Vec<&'a Section>,
    /// The owner of each section that no row holds, by the sketch feature
    /// identity its parameters state.
    unlisted: BTreeMap<FeatureId, FeatureId>,
}

impl<'a> Owners<'a> {
    pub(super) fn new(
        scan: &ContainerScan,
        timeline: &[&'a FeatureRecord],
        sections: &'a [Section],
    ) -> Result<Self, CodecError> {
        let mut owners = Self {
            sketches: BTreeMap::new(),
            profiles: BTreeMap::new(),
            listed: BTreeMap::new(),
            held: BTreeMap::new(),
            outside: Vec::new(),
            unlisted: BTreeMap::new(),
        };
        for record in timeline {
            if let Some(section) = profile(&record.operation, sections) {
                owners.profiles.insert(&record.id, &section.id);
            }
        }
        let joins = joins(scan)?;
        for section in sections {
            let join = joins.get(&section.id);
            let holder = timeline
                .iter()
                .find(|record| {
                    join.is_some_and(|join| join.row == record.id)
                        && match &record.operation {
                            Operation::Sketch(Some(sketch)) => *sketch == section.id,
                            Operation::Sketch(None) => {
                                joins.values().filter(|join| join.row == record.id).count() == 1
                            }
                            _ => false,
                        }
                })
                .map(|record| &record.id);
            if let Some(holder) = holder {
                owners.listed.insert(holder.clone(), &section.id);
                owners.sketches.insert(&section.id, holder.clone());
                continue;
            }
            let unlisted = sketch_feature_id(&section.id)
                .ok_or_else(|| CodecError::malformed("Creo section identity is malformed"))?;
            let consumers = owners
                .profiles
                .iter()
                .filter(|(_, sketch)| **sketch == &section.id);
            let consumer = exactly_one(consumers).map(|(consumer, _)| (*consumer).clone());
            let holder = join
                .and_then(|join| join.definition.as_ref())
                .filter(|holder| {
                    !owners.profiles.contains_key(holder)
                        && joins
                            .values()
                            .filter(|join| join.definition.as_ref() == Some(*holder))
                            .count()
                            == 1
                        && timeline.iter().any(|record| {
                            record.id == **holder
                                && !matches!(record.operation, Operation::Sketch(_))
                        })
                });
            let owner = match (consumer, holder) {
                (Some(consumer), _) => consumer,
                (None, Some(holder)) => {
                    owners.held.insert(holder.clone(), &section.id);
                    holder.clone()
                }
                (None, None) => {
                    owners.outside.push(section);
                    unlisted.clone()
                }
            };
            owners.unlisted.insert(unlisted, owner.clone());
            owners.sketches.insert(&section.id, owner);
        }
        Ok(owners)
    }

    /// The feature that owns `sketch`.
    pub(super) fn owner(&self, sketch: &SketchId) -> Option<&FeatureId> {
        self.sketches.get(sketch)
    }

    /// The section the operation of `feature` names.
    pub(super) fn profile(&self, feature: &FeatureId) -> Option<&'a SketchId> {
        self.profiles.get(feature).copied()
    }

    /// The sketch of the sketch feature `feature` of the timeline.
    pub(super) fn listed_sketch(&self, feature: &FeatureId) -> Option<&'a SketchId> {
        self.listed.get(feature).copied()
    }

    /// The section `feature` owns whose role in its operation is not read.
    pub(super) fn held(&self, feature: &FeatureId) -> Option<&'a SketchId> {
        self.held.get(feature).copied()
    }

    /// The feature of the design that owns the parameters of `feature`.
    pub(super) fn stated<'b>(&'b self, feature: &'b FeatureId) -> &'b FeatureId {
        self.unlisted.get(feature).unwrap_or(feature)
    }

    /// The sections no feature of the timeline owns, each with its sketch
    /// feature.
    pub(super) fn outside(&self) -> impl Iterator<Item = (&'a Section, &FeatureId)> {
        self.outside
            .iter()
            .filter_map(|section| Some((*section, self.owner(&section.id)?)))
    }
}

/// The section an operation names as its profile.
fn profile<'a>(operation: &Operation, sections: &'a [Section]) -> Option<&'a Section> {
    let (sketch, native) = match operation {
        Operation::Extrude(Extrude { profile, .. })
        | Operation::Revolve(Revolve { profile, .. })
        | Operation::Wall { profile, .. } => match profile {
            Profile::Sketch(sketch) => (Some(sketch), None),
            Profile::Native(native) => (None, Some(native)),
            Profile::Unread => return None,
        },
        Operation::Fill(FillBoundary::Sketch(sketch)) => (Some(sketch), None),
        _ => return None,
    };
    exactly_one(sections.iter().filter(|section| match (sketch, native) {
        (Some(sketch), _) => section.id == *sketch,
        (None, native) => native.is_some() && section.native_ref.as_ref() == native,
    }))
}

/// The features a section's definition record joins it to.
struct Join {
    /// The feature whose row holds the definition, or the sketch feature of a
    /// section no row holds.
    row: FeatureId,
    /// The feature the definition names.
    definition: Option<FeatureId>,
}

fn joins(scan: &ContainerScan) -> Result<BTreeMap<SketchId, Join>, CodecError> {
    let mut joins = BTreeMap::new();
    for definition in &scan.features.definitions {
        if !feature_definition_has_sketch_design(definition) {
            continue;
        }
        let Some(sketch) = model_sketch_id(scan, definition) else {
            continue;
        };
        let Some(row) = section_owner_feature_id(scan, definition.identity.id(), &sketch) else {
            continue;
        };
        let definition = definition
            .identity
            .owner_feature_id()
            .map(|id| crate::identity::compose_checked(&crate::identity::MODEL_FEATURE, id))
            .transpose()?;
        joins.entry(sketch).or_insert(Join { row, definition });
    }
    Ok(joins)
}

/// States every section.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    sections: &[Section],
    timeline: &[&FeatureRecord],
    owners: &Owners<'_>,
    names: &Names,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let kinds = ir
        .design
        .parameters
        .iter()
        .filter_map(|parameter| Some((parameter.id.clone(), parameter.kind.clone()?)))
        .collect::<BTreeMap<_, _>>();
    for section in sections {
        let Some(owner) = owners.owner(&section.id) else {
            continue;
        };
        let listed = owners
            .listed_sketch(owner)
            .and_then(|_| timeline.iter().find(|record| record.id == *owner));
        let options = match listed {
            Some(record) => options::options(record, names, owners)?,
            None => NativeOptions::new(),
        };
        let at = if names.lists(owner) {
            Anchor::Input
        } else {
            Anchor::Current
        };
        ctx.charge_entities(1, "project Creo v11 sketch")?;
        let mut sketch = project_sketch(section, owner, at, options);
        if let Some(record) = listed {
            sketch.source_settings = options::source_settings(record)?;
        }
        ir.design.sketches.push(sketch);
        let mut points = Points::new(section)?;
        let first = ir.design.sketch_entities.len();
        for curve in &section.curves {
            ctx.charge_entities(1, "project Creo v11 sketch entity")?;
            ir.design
                .sketch_entities
                .push(project_entity(section, curve)?);
        }
        for stated in &section.relations {
            ctx.charge_entities(1, "project Creo v11 sketch constraint")?;
            ir.design.sketch_constraints.push(SketchConstraint {
                id: stated.id.clone(),
                sketch: section.id.clone(),
                relation: relation(&stated.kind, &mut points, &kinds)?,
                name: None,
                active: stated.active.map(Dimension::Literal),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
                native_ref: section.native_ref.clone().and_then(native_record_id),
            });
        }
        ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(points.minted.len()),
            "project Creo v11 sketch point",
        )?;
        ir.design
            .sketch_entities
            .extend(points.minted.into_values());
        for entity in &mut ir.design.sketch_entities[first..] {
            if let Some(roles) = points.roles.remove(&entity.id) {
                entity.roles = roles;
            }
        }
    }
    Ok(())
}

/// The native record an entity names: a saved entity is a part of its
/// section's record, which is the record the document holds.
fn record(section: &Section, native_ref: Option<&String>) -> Option<String> {
    let native_ref = native_ref?;
    match &section.native_ref {
        Some(parent)
            if native_ref
                .strip_prefix(parent.as_str())
                .is_some_and(|rest| rest.starts_with(':')) =>
        {
            Some(parent.clone())
        }
        _ => Some(native_ref.clone()),
    }
}

fn project_sketch(
    section: &Section,
    owner: &FeatureId,
    at: Anchor,
    native_options: NativeOptions,
) -> Sketch {
    let resolved = section.frame.as_ref().and_then(|frame| {
        let z_axis = UnitVector3::normalized(frame.normal.get())?;
        let x_axis = UnitVector3::normalized(frame.u_axis.get())?;
        let y_axis = UnitVector3::normalized(Vector3::from(z_axis).cross(Vector3::from(x_axis)))?;
        Some(FrameValue {
            origin: frame.origin,
            x_axis,
            y_axis,
            z_axis,
        })
    });
    let inputs = if resolved.is_some() {
        Vec::new()
    } else {
        vec![ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(Selection {
                at,
                picks: Picks::Unread,
                native: None,
            })),
            value: None,
            reversed: None,
        }]
    };
    Sketch {
        loops: Vec::new(),
        id: section.id.clone(),
        owner: owner.clone(),
        name: None,
        plane: SketchPlane::Placed(Box::new(Construction::<kinds::Frame> {
            inputs,
            resolved,
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved_in: BTreeMap::new(),
        })),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options,
        source_settings: BTreeMap::new(),
        native_ref: section.native_ref.clone().and_then(native_record_id),
    }
}

/// A native kind in the Creo namespace; a kind the decoder already names
/// there keeps its name.
fn creo_kind(kind: &str) -> String {
    if kind.starts_with("creo:") {
        kind.to_owned()
    } else {
        format!("creo:{kind}")
    }
}

fn native_form(kind: &str) -> Result<EntityDefinition<Planar>, CodecError> {
    Ok(EntityDefinition::Defined {
        form: Box::new(EntityForm::Native(
            NonBlankString::new(creo_kind(kind))
                .ok_or_else(|| CodecError::malformed("Creo v11 sketch entity kind is blank"))?,
        )),
        solved: None,
    })
}

/// The curve a section entity states, `None` for a curve the decoder does not
/// solve.
fn planar_curve(geometry: &SectionGeometry) -> Option<PlanarCurve> {
    Some(match geometry {
        SectionGeometry::Point { position } => PlanarCurve::Point(*position),
        SectionGeometry::Line { start, end } => PlanarCurve::Line {
            start: *start,
            end: *end,
        },
        SectionGeometry::ReferenceLine { origin, direction } => {
            let length = direction.u.portable_hypot(direction.v);
            PlanarCurve::InfiniteLine {
                through: *origin,
                direction: UnitVector2::new([direction.u / length, direction.v / length])?,
            }
        }
        SectionGeometry::Circle { center, radius } => PlanarCurve::Circle {
            center: *center,
            radius: *radius,
        },
        SectionGeometry::Arc {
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
        SectionGeometry::Ellipse {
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
        SectionGeometry::Nurbs { curve } => PlanarCurve::Nurbs(curve.clone()),
        SectionGeometry::Native { .. } => return None,
    })
}

fn project_entity(
    section: &Section,
    curve: &SectionCurve,
) -> Result<SketchEntity<Planar>, CodecError> {
    let definition = match (planar_curve(&curve.millimetres), &curve.millimetres) {
        (Some(curve), _) => EntityDefinition::Free(curve),
        (None, SectionGeometry::Native { native_kind }) => native_form(native_kind.as_str())?,
        (None, _) => native_form("curve")?,
    };
    Ok(SketchEntity {
        id: curve.stored.id.clone(),
        sketch: section.id.clone(),
        definition,
        roles: Vec::new(),
        construction: Some(curve.stored.construction),
        centerline: None,
        native: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: record(section, curve.stored.native_ref.as_ref()).and_then(native_record_id),
    })
}

/// The stored ends of a line or an arc, in the order of its endpoint
/// records.
fn ends(geometry: &PlanarCurve) -> Option<[FinitePoint2; 2]> {
    match geometry {
        PlanarCurve::Line { start, end } => Some([*start, *end]),
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let at = |angle: Angle| {
                FinitePoint2::new(Point2 {
                    u: center.get().u + radius.get() * angle.get().portable_cos(),
                    v: center.get().v + radius.get() * angle.get().portable_sin(),
                })
            };
            Some([at(*start)?, at(*end)?])
        }
        _ => None,
    }
}

fn agree(a: FinitePoint2, b: FinitePoint2) -> bool {
    (a.get().u - b.get().u).portable_hypot(a.get().v - b.get().v) <= END_AGREEMENT
}

/// The point entities of one sketch: its point records, the curve ends
/// joined to them, and the centres its constraints name. A point of a curve
/// whose geometry the decoder does not read has no position.
struct Points {
    sketch: SketchId,
    native_ref: Option<String>,
    unread_point: NonBlankString,
    curves: BTreeMap<SketchEntityId, Option<PlanarCurve>>,
    unread: BTreeMap<SketchEntityId, String>,
    point_entities: BTreeSet<SketchEntityId>,
    ends: BTreeMap<(SketchEntityId, usize), SketchEntityId>,
    centers: BTreeMap<SketchEntityId, SketchEntityId>,
    minted: BTreeMap<SketchEntityId, SketchEntity<Planar>>,
    roles: BTreeMap<SketchEntityId, Vec<EntityRole<Planar>>>,
}

impl Points {
    fn new(section: &Section) -> Result<Self, CodecError> {
        let mut points = Self {
            sketch: section.id.clone(),
            native_ref: section.native_ref.clone(),
            unread_point: NonBlankString::new("creo:point")
                .ok_or_else(|| CodecError::malformed("Creo v11 point kind is blank"))?,
            curves: BTreeMap::new(),
            unread: BTreeMap::new(),
            point_entities: BTreeSet::new(),
            ends: BTreeMap::new(),
            centers: BTreeMap::new(),
            minted: BTreeMap::new(),
            roles: BTreeMap::new(),
        };
        let mut records = BTreeMap::new();
        for curve in &section.curves {
            let entity = &curve.stored;
            let geometry = planar_curve(&curve.millimetres);
            if let (Some(PlanarCurve::Point(position)), [record]) =
                (&geometry, entity.endpoint_refs.as_slice())
            {
                records.insert(record.clone(), (entity.id.clone(), Some(*position)));
                points.point_entities.insert(entity.id.clone());
            }
            if let SectionGeometry::Native { native_kind } = &curve.millimetres {
                points
                    .unread
                    .insert(entity.id.clone(), native_kind.as_str().to_owned());
            }
            points.curves.insert(entity.id.clone(), geometry);
        }
        for curve in &section.curves {
            let entity = &curve.stored;
            let Some(geometry) = points.curves.get(&entity.id).cloned() else {
                continue;
            };
            let [first, second] = entity.endpoint_refs.as_slice() else {
                continue;
            };
            let positions = match &geometry {
                Some(geometry) => match ends(geometry) {
                    Some(positions) => Some(positions),
                    None => continue,
                },
                None if points.unread.contains_key(&entity.id) => None,
                None => continue,
            };
            for (index, record) in [first, second].into_iter().enumerate() {
                let position = positions.map(|positions| positions[index]);
                let point = match records.get(record) {
                    Some((point, stored)) => {
                        if let (Some(stored), Some(position)) = (stored, position) {
                            if !agree(*stored, position) {
                                continue;
                            }
                        }
                        point.clone()
                    }
                    None => {
                        let Some(point) = minted_point(record) else {
                            continue;
                        };
                        records.insert(record.clone(), (point.clone(), position));
                        points.mint(point.clone(), position);
                        point
                    }
                };
                points.role(
                    &point,
                    &entity.id,
                    if index == 0 {
                        DefiningRole::Start
                    } else {
                        DefiningRole::End
                    },
                );
                points.ends.insert((entity.id.clone(), index), point);
            }
        }
        Ok(points)
    }

    fn mint(&mut self, id: SketchEntityId, position: Option<FinitePoint2>) {
        let definition = match position {
            Some(position) => EntityDefinition::Free(PlanarCurve::Point(position)),
            None => EntityDefinition::Defined {
                form: Box::new(EntityForm::Native(self.unread_point.clone())),
                solved: None,
            },
        };
        self.point_entities.insert(id.clone());
        self.minted.insert(
            id.clone(),
            SketchEntity {
                id,
                sketch: self.sketch.clone(),
                definition,
                roles: Vec::new(),
                construction: None,
                centerline: None,
                native: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
                native_ref: self.native_ref.clone().and_then(native_record_id),
            },
        );
    }

    fn role(&mut self, point: &SketchEntityId, of: &SketchEntityId, role: DefiningRole) {
        self.roles
            .entry(point.clone())
            .or_default()
            .push(EntityRole {
                of: of.clone(),
                role,
            });
    }

    fn center(&mut self, of: &SketchEntityId) -> Option<SketchEntityId> {
        if let Some(center) = self.centers.get(of) {
            return Some(center.clone());
        }
        let position = match self.curves.get(of)? {
            Some(
                PlanarCurve::Circle { center, .. }
                | PlanarCurve::Arc { center, .. }
                | PlanarCurve::Ellipse { center, .. },
            ) => Some(*center),
            None if matches!(
                self.unread.get(of).map(String::as_str),
                Some("circle" | "arc")
            ) =>
            {
                None
            }
            _ => return None,
        };
        let key = of.as_str().split_once('#')?.1;
        let id = crate::identity::compose_checked::<SketchEntityId>(&SKETCH_CENTER, key).ok()?;
        self.mint(id.clone(), position);
        self.role(&id, of, DefiningRole::Center);
        self.centers.insert(of.clone(), id.clone());
        Some(id)
    }

    /// The point entity a locus names.
    fn point(&mut self, locus: &SectionLocus) -> Option<SketchEntityId> {
        match locus {
            SectionLocus::Entity(entity) => {
                self.point_entities.contains(entity).then(|| entity.clone())
            }
            SectionLocus::Start(entity) => self.ends.get(&(entity.clone(), 0)).cloned(),
            SectionLocus::End(entity) => self.ends.get(&(entity.clone(), 1)).cloned(),
            SectionLocus::Center(entity) => self.center(entity),
        }
    }

    /// The operand a locus names: an entity, or the point entity of a curve's
    /// end or centre.
    fn operand(&mut self, locus: &SectionLocus) -> Option<Operand<Planar>> {
        match locus {
            SectionLocus::Entity(entity) => self.entity(entity),
            _ => self.point(locus).map(Operand::Entity),
        }
    }

    fn entity(&self, entity: &SketchEntityId) -> Option<Operand<Planar>> {
        self.curves
            .contains_key(entity)
            .then(|| Operand::Entity(entity.clone()))
    }

    /// The entity where it states a line, or where its curve is not read.
    fn line(&self, entity: &SketchEntityId) -> Option<Operand<Planar>> {
        match self.curves.get(entity)? {
            None | Some(PlanarCurve::Line { .. } | PlanarCurve::InfiniteLine { .. }) => {
                Some(Operand::Entity(entity.clone()))
            }
            Some(_) => None,
        }
    }

    fn position(&self, point: &SketchEntityId) -> Option<FinitePoint2> {
        match self.curves.get(point) {
            Some(Some(PlanarCurve::Point(position))) => Some(*position),
            _ => match &self.minted.get(point)?.definition {
                EntityDefinition::Free(PlanarCurve::Point(position)) => Some(*position),
                _ => None,
            },
        }
    }
}

/// The point entity id of an endpoint record the sketch stores no point
/// entity for.
fn minted_point(record: &str) -> Option<SketchEntityId> {
    let key = record
        .strip_prefix("creo:featdefs:sketch#")?
        .replacen(":point#", "/", 1);
    crate::identity::compose_checked::<SketchEntityId>(&SKETCH_POINT, key).ok()
}

fn length(kinds: &BTreeMap<ParameterId, ValueKind>, parameter: &ParameterId) -> bool {
    kinds.get(parameter) == Some(&ValueKind::Quantity(Quantity::LENGTH))
}

fn angle(kinds: &BTreeMap<ParameterId, ValueKind>, parameter: &ParameterId) -> bool {
    kinds.get(parameter) == Some(&ValueKind::Quantity(Quantity::ANGLE))
}

fn value(kinds: &BTreeMap<ParameterId, ValueKind>, parameter: &ParameterId) -> ScalarDimension {
    match kinds.get(parameter) {
        Some(ValueKind::Quantity(quantity)) if *quantity == Quantity::LENGTH => {
            ScalarDimension::Length(Dimension::Parameter(parameter.clone()))
        }
        Some(ValueKind::Quantity(quantity)) if *quantity == Quantity::ANGLE => {
            ScalarDimension::Angle(Dimension::Parameter(parameter.clone()))
        }
        _ => ScalarDimension::Ratio(Dimension::Parameter(parameter.clone())),
    }
}

fn pair(
    points: &mut Points,
    first: &SectionLocus,
    second: &SectionLocus,
) -> Option<(Operand<Planar>, Operand<Planar>)> {
    Some((points.operand(first)?, points.operand(second)?))
}

/// Orders two points so that `b - a` along `axis` is not negative, as a
/// stored magnitude requires.
fn ordered_along(
    points: &mut Points,
    first: &SectionLocus,
    second: &SectionLocus,
    axis: SectionAxis,
) -> Option<(Operand<Planar>, Operand<Planar>)> {
    let a = points.point(first)?;
    let b = points.point(second)?;
    let (pa, pb) = (points.position(&a)?, points.position(&b)?);
    let coordinate = |point: FinitePoint2| match axis {
        SectionAxis::U => point.get().u,
        SectionAxis::V => point.get().v,
    };
    Some(if coordinate(pb) >= coordinate(pa) {
        (Operand::Entity(a), Operand::Entity(b))
    } else {
        (Operand::Entity(b), Operand::Entity(a))
    })
}

/// What a relation row states.
fn relation(
    kind: &SectionRelationKind,
    points: &mut Points,
    kinds: &BTreeMap<ParameterId, ValueKind>,
) -> Result<SketchRelation<Planar>, CodecError> {
    if let Some(relation) =
        geometric_relation(kind, points).or_else(|| dimensional_relation(kind, points, kinds))
    {
        return Ok(relation);
    }
    native_relation(kind, points, kinds)
}

/// The relation of a row that holds no value, where its operands
/// resolve.
fn geometric_relation(
    kind: &SectionRelationKind,
    points: &mut Points,
) -> Option<SketchRelation<Planar>> {
    let entity = |points: &Points, entity: &SketchEntityId| points.entity(entity);
    match kind {
        SectionRelationKind::CoincidentLoci { loci: [a, b] } => {
            pair(points, a, b).map(|(a, b)| SketchRelation::Coincident { a, b })
        }
        SectionRelationKind::SameCoordinate { relation } => {
            let (a, b) = (relation.first().clone(), relation.second().clone());
            points
                .point(&a)
                .zip(points.point(&b))
                .map(|(a, b)| match relation.axis() {
                    SectionAxis::U => SketchRelation::Vertical {
                        a: Operand::Entity(a),
                        b: Some(Operand::Entity(b)),
                    },
                    SectionAxis::V => SketchRelation::Horizontal {
                        a: Operand::Entity(a),
                        b: Some(Operand::Entity(b)),
                    },
                })
        }
        SectionRelationKind::PointOnObject { point, entity: of } => points
            .point(point)
            .zip(entity(points, of))
            .map(|(point, b)| SketchRelation::Coincident {
                a: Operand::Entity(point),
                b,
            }),
        SectionRelationKind::Midpoint { point, entity: of } => points
            .point(point)
            .zip(entity(points, of))
            .map(|(point, of)| SketchRelation::Midpoint { point, of }),
        SectionRelationKind::Concentric { first, second } => entity(points, first)
            .zip(entity(points, second))
            .map(|(a, b)| SketchRelation::Concentric { a, b }),
        SectionRelationKind::Collinear { first, second } => entity(points, first)
            .zip(entity(points, second))
            .map(|(a, b)| SketchRelation::Collinear { a, b }),
        SectionRelationKind::Symmetric {
            first,
            second,
            axis,
        } => pair(points, first, second)
            .zip(entity(points, axis))
            .map(|((a, b), about)| SketchRelation::Symmetric { a, b, about }),
        SectionRelationKind::PointSymmetric {
            first,
            second,
            center,
        } => {
            let about = points.point(center).map(Operand::Entity);
            pair(points, first, second)
                .zip(about)
                .map(|((a, b), about)| SketchRelation::Symmetric { a, b, about })
        }
        SectionRelationKind::Horizontal { entity: of } => points
            .line(of)
            .map(|a| SketchRelation::Horizontal { a, b: None }),
        SectionRelationKind::Vertical { entity: of } => points
            .line(of)
            .map(|a| SketchRelation::Vertical { a, b: None }),
        SectionRelationKind::Parallel { first, second } => entity(points, first)
            .zip(entity(points, second))
            .map(|(a, b)| SketchRelation::Parallel { a, b }),
        SectionRelationKind::Perpendicular { first, second } => entity(points, first)
            .zip(entity(points, second))
            .map(|(a, b)| SketchRelation::Perpendicular { a, b }),
        SectionRelationKind::Tangent { first, second } => entity(points, first)
            .zip(entity(points, second))
            .map(|(a, b)| SketchRelation::Tangent {
                a,
                b,
                contact: None,
            }),
        SectionRelationKind::TangentLoci { first, second } => match (first, second) {
            (
                SectionLocus::Start(a) | SectionLocus::End(a),
                SectionLocus::Start(b) | SectionLocus::End(b),
            ) => {
                let ends = points.point(first).zip(points.point(second));
                entity(points, a)
                    .zip(entity(points, b))
                    .zip(ends)
                    .map(|((a, b), (p, q))| SketchRelation::Tangent {
                        a,
                        b,
                        contact: Some(Contact::Ends([p, q])),
                    })
            }
            _ => None,
        },
        SectionRelationKind::Equal { first, second } => entity(points, first)
            .zip(entity(points, second))
            .map(|(a, b)| SketchRelation::Equal {
                members: vec![a, b],
            }),
        SectionRelationKind::Fixed { entity: of } => {
            entity(points, of).map(|of| SketchRelation::Fixed { of })
        }
        _ => None,
    }
}

/// The relation of a row that holds a value of the quantity the
/// relation measures, where its operands resolve.
fn dimensional_relation(
    kind: &SectionRelationKind,
    points: &mut Points,
    kinds: &BTreeMap<ParameterId, ValueKind>,
) -> Option<SketchRelation<Planar>> {
    let entity = |points: &Points, entity: &SketchEntityId| points.entity(entity);
    match kind {
        SectionRelationKind::ArcAngle { entity: of, angle } => entity(points, of).and_then(|_| {
            Some(SketchRelation::Angle {
                between: AngleOperands::Sweep(of.clone()),
                sector: None,
                value: Dimension::Literal(Angle::new(angle.get())?),
            })
        }),
        SectionRelationKind::DistanceLoci {
            first,
            second,
            parameter,
        } if length(kinds, parameter) => {
            pair(points, first, second).map(|(a, b)| SketchRelation::Distance {
                a,
                b,
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value: Dimension::Parameter(parameter.clone()),
            })
        }
        SectionRelationKind::DistanceLociValue {
            first,
            second,
            distance,
            parameter,
        } if parameter
            .as_ref()
            .is_none_or(|parameter| length(kinds, parameter)) =>
        {
            pair(points, first, second).map(|(a, b)| SketchRelation::Distance {
                a,
                b,
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value: parameter
                    .clone()
                    .map_or(Dimension::Literal(*distance), Dimension::Parameter),
            })
        }
        SectionRelationKind::HorizontalDistance {
            first,
            second,
            parameter,
        } if length(kinds, parameter) => {
            ordered_along(points, first, second, SectionAxis::U).map(|(a, b)| {
                SketchRelation::Distance {
                    a,
                    b,
                    along: Some(DistanceAxis::Horizontal),
                    doubled: None,
                    value: Dimension::Parameter(parameter.clone()),
                }
            })
        }
        SectionRelationKind::VerticalDistance {
            first,
            second,
            parameter,
        } if length(kinds, parameter) => {
            ordered_along(points, first, second, SectionAxis::V).map(|(a, b)| {
                SketchRelation::Distance {
                    a,
                    b,
                    along: Some(DistanceAxis::Vertical),
                    doubled: None,
                    value: Dimension::Parameter(parameter.clone()),
                }
            })
        }
        SectionRelationKind::EqualDistance { first, second } => {
            let first = pair(points, &first.first, &first.second);
            let second = pair(points, &second.first, &second.second);
            first
                .zip(second)
                .map(|((a, b), (c, d))| SketchRelation::EqualDistance {
                    first: [a, b],
                    second: [c, d],
                })
        }
        SectionRelationKind::Angle {
            first,
            second,
            parameter,
        } if angle(kinds, parameter) => {
            entity(points, first)
                .zip(entity(points, second))
                .map(|(a, b)| SketchRelation::Angle {
                    between: AngleOperands::Between([a, b]),
                    sector: None,
                    value: Dimension::Parameter(parameter.clone()),
                })
        }
        SectionRelationKind::Radius {
            entity: of,
            parameter,
        } if length(kinds, parameter) && circular(points, of) => Some(SketchRelation::Radial {
            of: of.clone(),
            measure: RadialMeasure::Radius,
            value: Dimension::Parameter(parameter.clone()),
        }),
        SectionRelationKind::Diameter {
            entity: of,
            parameter,
        } if length(kinds, parameter) && circular(points, of) => Some(SketchRelation::Radial {
            of: of.clone(),
            measure: RadialMeasure::Diameter,
            value: Dimension::Parameter(parameter.clone()),
        }),
        _ => None,
    }
}

fn circular(points: &Points, entity: &SketchEntityId) -> bool {
    matches!(
        points.curves.get(entity),
        Some(Some(PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. }))
    )
}

/// A row that states no relation of the vocabulary, or whose operands do not
/// all resolve, as a native relation of its own kind.
fn native_relation(
    kind: &SectionRelationKind,
    points: &mut Points,
    kinds: &BTreeMap<ParameterId, ValueKind>,
) -> Result<SketchRelation<Planar>, CodecError> {
    let values = match kind {
        SectionRelationKind::DistanceLociValue {
            distance,
            parameter,
            ..
        } => vec![length_value(kinds, *distance, parameter.as_ref())],
        SectionRelationKind::PolarDistance {
            distance,
            angle,
            distance_parameter,
            ..
        } => std::iter::once(length_value(kinds, *distance, distance_parameter.as_ref()))
            .chain(angle.map(|angle| ScalarDimension::Angle(Dimension::Literal(angle))))
            .collect(),
        SectionRelationKind::PointCoordinateValues { values, .. } => values
            .iter()
            .map(|value| ScalarDimension::Length(Dimension::Literal(*value)))
            .collect(),
        SectionRelationKind::MidpointCoordinate { value, .. } => {
            vec![ScalarDimension::Length(Dimension::Literal(*value))]
        }
        SectionRelationKind::ArcAngle { angle, .. } => Angle::new(angle.get())
            .map(|angle| ScalarDimension::Angle(Dimension::Literal(angle)))
            .into_iter()
            .collect(),
        SectionRelationKind::AngleDifference { value, .. } => {
            vec![ScalarDimension::Angle(Dimension::Literal(*value))]
        }
        SectionRelationKind::Native { parameter, .. } => parameter
            .iter()
            .map(|parameter| value(kinds, parameter))
            .collect(),
        _ => kind
            .required_parameter()
            .map(|parameter| value(kinds, parameter))
            .into_iter()
            .collect(),
    };
    let operands = kind
        .loci()
        .into_iter()
        .map(|locus| points.operand(locus))
        .collect::<Vec<_>>()
        .into_iter()
        .chain(kind.entities().into_iter().map(|of| points.entity(of)))
        .flatten()
        .collect();
    Ok(SketchRelation::Native {
        kind: NonBlankString::new(creo_kind(kind_name(kind)))
            .ok_or_else(|| CodecError::malformed("Creo v11 sketch relation kind is blank"))?,
        operands,
        values,
    })
}

/// The parameter of a length, or the length where it has none.
fn length_value(
    kinds: &BTreeMap<ParameterId, ValueKind>,
    stored: Length,
    parameter: Option<&ParameterId>,
) -> ScalarDimension {
    parameter.map_or(
        ScalarDimension::Length(Dimension::Literal(stored)),
        |parameter| value(kinds, parameter),
    )
}

fn kind_name(kind: &SectionRelationKind) -> &str {
    match kind {
        SectionRelationKind::CoincidentLoci { .. } => "coincident_loci",
        SectionRelationKind::SameCoordinate { .. } => "same_coordinate",
        SectionRelationKind::PointOnObject { .. } => "point_on_object",
        SectionRelationKind::Midpoint { .. } => "midpoint",
        SectionRelationKind::PointCoordinateValues { .. } => "point_coordinate_values",
        SectionRelationKind::MidpointCoordinate { .. } => "midpoint_coordinate",
        SectionRelationKind::ProjectedCopy { .. } => "projected_copy",
        SectionRelationKind::Concentric { .. } => "concentric",
        SectionRelationKind::Collinear { .. } => "collinear",
        SectionRelationKind::Symmetric { .. } => "symmetric",
        SectionRelationKind::PointSymmetric { .. } => "point_symmetric",
        SectionRelationKind::Horizontal { .. } => "horizontal",
        SectionRelationKind::Vertical { .. } => "vertical",
        SectionRelationKind::Parallel { .. } => "parallel",
        SectionRelationKind::Perpendicular { .. } => "perpendicular",
        SectionRelationKind::Tangent { .. } => "tangent",
        SectionRelationKind::TangentLoci { .. } => "tangent_loci",
        SectionRelationKind::Equal { .. } => "equal",
        SectionRelationKind::Fixed { .. } => "fixed",
        SectionRelationKind::ArcAngle { .. } => "arc_angle",
        SectionRelationKind::Distance { .. } => "distance",
        SectionRelationKind::DistanceLoci { .. } => "distance_loci",
        SectionRelationKind::DistanceLociValue { .. } => "distance_loci_value",
        SectionRelationKind::PolarDistance { .. } => "polar_distance",
        SectionRelationKind::AngleDifference { .. } => "angle_difference",
        SectionRelationKind::ScalarEquality { .. } => "scalar_equality",
        SectionRelationKind::EqualDistance { .. } => "equal_distance",
        SectionRelationKind::HorizontalDistance { .. } => "horizontal_distance",
        SectionRelationKind::VerticalDistance { .. } => "vertical_distance",
        SectionRelationKind::Angle { .. } => "angle",
        SectionRelationKind::Radius { .. } => "radius",
        SectionRelationKind::Diameter { .. } => "diameter",
        SectionRelationKind::Native { native_kind, .. } => native_kind.as_str(),
    }
}

#[cfg(test)]
mod tests;
