// SPDX-License-Identifier: Apache-2.0
//! Sketches (§6.1): each section the decoder reads, with its entities and
//! its constraints.
//!
//! A curve's stored end is the point entity of its endpoint record, with a
//! `Start` or `End` role; an end without an endpoint record or a centre that
//! a constraint names is a point entity minted there with its role. The
//! decoder reads no section's support references, so a sketch's plane states
//! the stored frame where the decoder reads one, and otherwise one input with
//! no role and an `Unread` selection of the support (§5.9). A relation row
//! that states no relation of the vocabulary keeps its operands and values as
//! a `Native` relation.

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
    EntityDefinition, EntityForm, EntityRole, Operand, Planar, PlanarCurve, Sketch, SketchEntity,
    SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::design::stated_relation::{
    CurvePoint, EntityClass, Place, SketchPlaces, Statement,
};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::IdentityNamespace;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

use super::names::Names;
use super::options;
use crate::container::ContainerScan;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{Extrude, FillBoundary, Operation, Profile, Revolve};
use crate::decode::section::relation::SectionRelationKind;
use crate::decode::section::{Section, SectionCurve, SectionGeometry};
use crate::decode::sketch_ids::{
    feature_definition_has_sketch_design, model_sketch_id, section_owner_feature_id,
    sketch_feature_id,
};
use crate::decode::uniqueness::exactly_one;
use crate::loss::{CreoLossCode, NAMED_INSTANCES_PER_NOTE};

const SKETCH_POINT: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "sketch_point");
const SKETCH_CENTER: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "sketch_center");
const SKETCH_END: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "sketch_end");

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

/// The relations that the design does not state as their rows do.
#[derive(Default)]
struct Dropped {
    single_point: Vec<String>,
    unplaced: Vec<String>,
    unread: Vec<String>,
}

impl Dropped {
    fn charge(self, losses: &mut Vec<LossNote>) {
        for (code, ids, text) in [
            (
                CreoLossCode::SectionRelationSinglePoint,
                self.single_point,
                "Section relations name one point for all operands; the point states the coincidence, and the design holds no relation record for them",
            ),
            (
                CreoLossCode::SectionRelationLocusUnplaced,
                self.unplaced,
                "Section relations name an end or the centre of a curve that has none; they state the curve",
            ),
            (
                CreoLossCode::SectionRelationValueUnread,
                self.unread,
                "Section relations name a parameter that states no quantity; they state the value that the relation stores, or no value",
            ),
        ] {
            losses.extend(
                ids.chunks(NAMED_INSTANCES_PER_NOTE)
                    .map(|ids| code.note(format!("{text}: {}", ids.join(", ")))),
            );
        }
    }
}

/// States every section, and adds to `losses` what their relations drop.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    sections: &[Section],
    timeline: &[&FeatureRecord],
    owners: &Owners<'_>,
    names: &Names,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut dropped = Dropped::default();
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
            let relation = relation(&stated.kind, &mut points, &kinds)?;
            for (happened, ids) in [
                (
                    relation.statement == Statement::OnePoint,
                    &mut dropped.single_point,
                ),
                (relation.unplaced, &mut dropped.unplaced),
                (relation.unread, &mut dropped.unread),
            ] {
                if happened {
                    ids.push(stated.id.to_string());
                }
            }
            let mut constraints = relation.statement.constraints(
                stated.id.clone(),
                &section.id,
                NativeOptions::new(),
                section
                    .native_ref
                    .clone()
                    .and_then(native_record_id)
                    .as_ref(),
            );
            for constraint in &mut constraints {
                constraint.active = stated.active.map(Dimension::Literal);
            }
            ir.design.sketch_constraints.append(&mut constraints);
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
    dropped.charge(losses);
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
        FrameValue::from_normal_and_u_axis(frame.origin, frame.normal, frame.u_axis)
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

/// A point that a curve has.
enum Standing {
    At(FinitePoint2),
    /// The decoder does not evaluate the curve there.
    Unread,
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
    /// The point entity at each point of a curve.
    standing: BTreeMap<(SketchEntityId, CurvePoint), SketchEntityId>,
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
            standing: BTreeMap::new(),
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
            for (index, end, record) in
                [(0, CurvePoint::Start, first), (1, CurvePoint::End, second)]
            {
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
                points.stand(point, &entity.id, end);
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

    /// Puts `entity` at `point` of `curve`.
    fn stand(&mut self, entity: SketchEntityId, curve: &SketchEntityId, point: CurvePoint) {
        self.roles
            .entry(entity.clone())
            .or_default()
            .push(EntityRole {
                of: curve.clone(),
                role: point.role(),
            });
        self.standing.insert((curve.clone(), point), entity);
    }

    /// The position of `point` of `curve`, `None` where the curve has no such
    /// point.
    fn position_on(&self, curve: &SketchEntityId, point: CurvePoint) -> Option<Standing> {
        let geometry = self.curves.get(curve)?.as_ref();
        let unread = self.unread.get(curve).map(String::as_str);
        let index = match point {
            CurvePoint::Start => 0,
            CurvePoint::End => 1,
            CurvePoint::Center => {
                return match geometry {
                    Some(
                        PlanarCurve::Circle { center, .. }
                        | PlanarCurve::Arc { center, .. }
                        | PlanarCurve::Ellipse { center, .. },
                    ) => Some(Standing::At(*center)),
                    None if matches!(unread, Some("circle" | "arc")) => Some(Standing::Unread),
                    _ => None,
                }
            }
        };
        match geometry {
            Some(PlanarCurve::Nurbs(_) | PlanarCurve::Ellipse { range: Some(_), .. }) => {
                Some(Standing::Unread)
            }
            Some(geometry) => ends(geometry).map(|ends| Standing::At(ends[index])),
            None => {
                (!matches!(unread, None | Some("circle" | "point"))).then_some(Standing::Unread)
            }
        }
    }

    /// The point entity at `point` of `curve`: the one that its endpoint
    /// record names, else one minted there.
    fn at(&mut self, curve: &SketchEntityId, point: CurvePoint) -> Option<SketchEntityId> {
        if let Some(entity) = self.standing.get(&(curve.clone(), point)) {
            return Some(entity.clone());
        }
        let position = match self.position_on(curve, point)? {
            Standing::At(position) => Some(position),
            Standing::Unread => None,
        };
        let key = curve.as_str().split_once('#')?.1;
        let id = match point {
            CurvePoint::Center => {
                crate::identity::compose_checked::<SketchEntityId>(&SKETCH_CENTER, key)
            }
            CurvePoint::Start | CurvePoint::End => {
                let key = format!("{key}:{}", point.name());
                crate::identity::compose_checked::<SketchEntityId>(&SKETCH_END, key)
            }
        }
        .ok()?;
        self.mint(id.clone(), position);
        self.stand(id.clone(), curve, point);
        Some(id)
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

impl SketchPlaces<Planar> for Points {
    fn entity(&self, entity: &SketchEntityId) -> Operand<Planar> {
        Operand::Entity(entity.clone())
    }

    fn point(&mut self, curve: &SketchEntityId, point: CurvePoint) -> Option<Operand<Planar>> {
        self.at(curve, point).map(Operand::Entity)
    }

    fn position(&mut self, (entity, point): Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
        let at = match point {
            None => Self::position(self, entity)?,
            Some(point) => {
                let entity = self.at(entity, point)?;
                Self::position(self, &entity)?
            }
        };
        Some([at.u, at.v])
    }

    fn class(&self, entity: &SketchEntityId) -> Option<EntityClass> {
        if self.point_entities.contains(entity) {
            return Some(EntityClass::Point);
        }
        if let Some(curve) = self.curves.get(entity)? {
            return Some(EntityClass::from(curve));
        }
        match self.unread.get(entity)?.as_str() {
            "point" => Some(EntityClass::Point),
            "line" => Some(EntityClass::Line),
            "circle" | "arc" => Some(EntityClass::Circle),
            "spline" => Some(EntityClass::Curve),
            _ => None,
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

/// What a relation row states.
struct Stated {
    statement: Statement<Planar>,
    /// Whether the row names a point that its curve does not have.
    unplaced: bool,
    /// Whether the row names a parameter that states no quantity.
    unread: bool,
}

/// What a relation row states. A row that states no relation of the
/// vocabulary, or whose operands or value do not allow it, is a native
/// relation of its own kind.
fn relation(
    kind: &SectionRelationKind,
    points: &mut Points,
    kinds: &BTreeMap<ParameterId, ValueKind>,
) -> Result<Stated, CodecError> {
    let (name, stated) = kind.stated();
    let parameter = kind.parameter();
    let bound = parameter.and_then(|parameter| {
        let quantity = match kinds.get(parameter) {
            Some(ValueKind::Quantity(quantity)) => *quantity,
            Some(_) => return None,
            None => stated.quantity()?,
        };
        ScalarDimension::bound(parameter.clone(), quantity)
    });
    let unread = parameter.is_some() && bound.is_none();
    let values = values(kind, bound);
    let unplaced = stated
        .places()
        .into_iter()
        .any(|(curve, point)| point.is_some_and(|point| points.at(curve, point).is_none()));
    let statement = match stated.typed(points, values.first(), false) {
        Some(statement) => statement,
        None => {
            let kind = NonBlankString::new(creo_kind(name))
                .ok_or_else(|| CodecError::malformed("Creo v11 sketch relation kind is blank"))?;
            let native = stated.native(kind, Vec::new(), points, values);
            Statement::Relations(native, Vec::new())
        }
    };
    Ok(Stated {
        statement,
        unplaced,
        unread,
    })
}

/// The values of `kind`: `bound` where its parameter has a quantity, else the
/// value that the row stores, and then its further values.
fn values(kind: &SectionRelationKind, bound: Option<ScalarDimension>) -> Vec<ScalarDimension> {
    let length = |value: &Length| ScalarDimension::Length(Dimension::Literal(*value));
    let angle = |value: Angle| ScalarDimension::Angle(Dimension::Literal(value));
    let (stored, further) = match kind {
        SectionRelationKind::DistanceLociValue { distance, .. } => (Some(length(distance)), None),
        SectionRelationKind::PolarDistance {
            distance,
            angle: direction,
            ..
        } => (Some(length(distance)), direction.map(angle)),
        SectionRelationKind::PointCoordinateValues {
            values: [first, second],
            ..
        } => (Some(length(first)), Some(length(second))),
        SectionRelationKind::MidpointCoordinate { value, .. } => (Some(length(value)), None),
        SectionRelationKind::ArcAngle { angle: sweep, .. } => {
            (Some(angle(Angle::from(*sweep))), None)
        }
        SectionRelationKind::AngleDifference { value, .. } => (Some(angle(*value)), None),
        _ => (None, None),
    };
    bound.or(stored).into_iter().chain(further).collect()
}

#[cfg(test)]
mod tests;
