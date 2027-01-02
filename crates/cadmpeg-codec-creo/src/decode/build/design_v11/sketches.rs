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
use cadmpeg_core::nonblank_literal;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec_id;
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
    CurvePoint, EntityClass, Place, SketchPlaces, Statement, StoredOperand,
};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::IdentityNamespace;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{Angle, Length};

use super::names::Names;
use super::options;
use crate::container::ContainerScan;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{
    Extrude, FillBoundary, MirrorCopy, Operation, Profile, Revolve, Sweep,
};
use crate::decode::section::relation::SectionRelationKind;
use crate::decode::section::{Section, SectionCurve, SectionGeometry};
use crate::decode::sketch_ids::{
    definition_id_counts, feature_definition_has_sketch_design, model_sketch_id_with_counts,
    section_owner_feature_id, sketch_feature_id,
};
use crate::loss::CreoLossCode;
use cadmpeg_core::decode::exactly_one;

const SKETCH_POINT: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "sketch_point");
const SKETCH_CENTER: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "sketch_center");
const SKETCH_END: IdentityNamespace =
    cadmpeg_ir::identity_namespace!("creo", "model", "sketch_end");

const END_AGREEMENT: f64 = 1e-6;

const DATUM_CURVE_CLASS: u32 = 949;

/// Which feature owns each section the decoder reads (§6.1): the sketch
/// feature whose row holds it, else the feature whose operation names it as
/// its profile, else the feature its definition record names. A datum-curve
/// row that is the only user of its one section is a sketch feature of that
/// section. A section no feature of the timeline holds is outside the
/// timeline, in a sketch feature of its own (§5.2).
pub(super) struct Owners<'a> {
    sketches: BTreeMap<&'a SketchId, FeatureId>,
    profiles: BTreeMap<&'a FeatureId, &'a SketchId>,
    listed: BTreeMap<FeatureId, &'a SketchId>,
    held: BTreeMap<FeatureId, &'a SketchId>,
    outside: Vec<&'a Section>,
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
                .filter(|(_, sketch)| **sketch == &section.id)
                .map(|(consumer, _)| *consumer)
                .collect::<Vec<_>>();
            let consumer = exactly_one(consumers.iter().copied()).cloned();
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
                    let sole_user = consumers.is_empty()
                        && !timeline.iter().any(|record| {
                            join.is_some_and(|join| join.row == record.id)
                                || matches!(
                                    &record.operation,
                                    Operation::Sketch(Some(sketch)) if *sketch == section.id
                                )
                        });
                    let datum_curve = timeline
                        .iter()
                        .any(|record| record.id == *holder && is_datum_curve(record));
                    if sole_user && datum_curve {
                        owners.listed.insert(holder.clone(), &section.id);
                    } else {
                        owners.held.insert(holder.clone(), &section.id);
                    }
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
        // A mirror repeats its source, so its own section is no operand of it.
        for record in timeline {
            if !matches!(record.operation, Operation::MirrorCopy(_)) {
                continue;
            }
            if let Some(section) = owners.profiles.remove(&record.id) {
                if owners.sketches.get(section) == Some(&record.id) {
                    owners.held.insert(record.id.clone(), section);
                }
            }
        }
        Ok(owners)
    }

    pub(super) fn owner(&self, sketch: &SketchId) -> Option<&FeatureId> {
        self.sketches.get(sketch)
    }

    pub(super) fn profile(&self, feature: &FeatureId) -> Option<&'a SketchId> {
        self.profiles.get(feature).copied()
    }

    pub(super) fn listed_sketch(&self, feature: &FeatureId) -> Option<&'a SketchId> {
        self.listed.get(feature).copied()
    }

    pub(super) fn held(&self, feature: &FeatureId) -> Option<&'a SketchId> {
        self.held.get(feature).copied()
    }

    pub(super) fn stated<'b>(&'b self, feature: &'b FeatureId) -> &'b FeatureId {
        self.unlisted.get(feature).unwrap_or(feature)
    }

    pub(super) fn outside(&self) -> impl Iterator<Item = (&'a Section, &FeatureId)> {
        self.outside
            .iter()
            .filter_map(|section| Some((*section, self.owner(&section.id)?)))
    }
}

fn is_datum_curve(record: &FeatureRecord) -> bool {
    matches!(record.operation, Operation::Native { .. })
        && record
            .class
            .is_some_and(|class| class.code() == DATUM_CURVE_CLASS)
}

fn profile<'a>(operation: &Operation, sections: &'a [Section]) -> Option<&'a Section> {
    let (sketch, native) = match operation {
        Operation::Extrude(Extrude { profile, .. })
        | Operation::Revolve(Revolve { profile, .. })
        | Operation::MirrorCopy(MirrorCopy { profile, .. })
        | Operation::Sweep(Sweep { profile, .. })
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

struct Join {
    row: FeatureId,
    definition: Option<FeatureId>,
}

fn joins(scan: &ContainerScan) -> Result<BTreeMap<SketchId, Join>, CodecError> {
    let mut joins = BTreeMap::new();
    let counts = definition_id_counts(scan);
    for definition in &scan.features.definitions {
        if !feature_definition_has_sketch_design(definition) {
            continue;
        }
        let Some(sketch) = model_sketch_id_with_counts(&counts, definition) else {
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

#[derive(Default)]
struct Dropped {
    single_point: Vec<String>,
    unplaced: Vec<String>,
    unread: Vec<String>,
    unjoined: Vec<String>,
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
            (
                CreoLossCode::SectionEndpointUnjoined,
                self.unjoined,
                "Curve endpoints disagree with their stored endpoint records and were left unjoined",
            ),
        ] {
            losses.extend(code.notes_naming(text, &ids));
        }
    }
}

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
        let mut sketch = project_sketch(section, owner, at.clone(), options);
        if let Some(record) = listed {
            sketch.source_settings = options::source_settings(record)?;
        }
        ir.design.sketches.push(sketch);
        let mut points = Points::new(section, at, &mut dropped.unjoined)?;
        let first = ir.design.sketch_entities.len();
        for curve in &section.curves {
            ctx.charge_entities(1, "project Creo v11 sketch entity")?;
            ir.design
                .sketch_entities
                .push(project_entity(section, curve, losses)?);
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
        points.classify(section, losses);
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
            reference: Some(InputReference::Picks(Selection::new(at, Picks::Unread))),
            ..ConstructionInput::new()
        }]
    };
    Sketch {
        native_options,
        native_ref: section.native_ref.clone().and_then(native_record_id),
        ..Sketch::new(
            section.id.clone(),
            owner.clone(),
            SketchPlane::Placed(Box::new(Construction::<kinds::Frame> {
                inputs,
                resolved,
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved_in: BTreeMap::new(),
            })),
            SketchSolve::new(EvaluationStatus::Current),
        )
    }
}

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

fn project_entity(
    section: &Section,
    curve: &SectionCurve,
    losses: &mut Vec<LossNote>,
) -> Result<SketchEntity<Planar>, CodecError> {
    if curve.stored.construction.is_none() {
        crate::decode::section::note_construction_inferred(&section.id, losses);
    }
    let definition = match (curve.millimetres.planar(), &curve.millimetres) {
        (Some(curve), _) => EntityDefinition::Free(curve),
        (None, SectionGeometry::Native { native_kind }) => native_form(native_kind.as_str())?,
        (None, _) => native_form("curve")?,
    };
    Ok(SketchEntity {
        construction: Some(curve.stored.construction.unwrap_or_else(|| {
            !section
                .profiles
                .iter()
                .flatten()
                .any(|used| used.entity == curve.stored.id)
        })),
        native_ref: record(section, curve.stored.native_ref.as_ref()).and_then(native_record_id),
        ..SketchEntity::new(curve.stored.id.clone(), section.id.clone(), definition)
    })
}

fn agree(a: FinitePoint2, b: FinitePoint2) -> bool {
    (a.get().u - b.get().u).portable_hypot(a.get().v - b.get().v) <= END_AGREEMENT
}

enum Standing {
    At(FinitePoint2),
    Unread,
}

struct Points {
    at: Anchor,
    sketch: SketchId,
    native_ref: Option<String>,
    unread_point: NonBlankString,
    curves: BTreeMap<SketchEntityId, Option<PlanarCurve>>,
    unread: BTreeMap<SketchEntityId, String>,
    point_entities: BTreeSet<SketchEntityId>,
    record_classes: BTreeMap<SketchEntityId, bool>,
    standing: BTreeMap<(SketchEntityId, CurvePoint), SketchEntityId>,
    minted: BTreeMap<SketchEntityId, SketchEntity<Planar>>,
    roles: BTreeMap<SketchEntityId, Vec<EntityRole<Planar>>>,
}

impl Points {
    fn new(section: &Section, at: Anchor, unjoined: &mut Vec<String>) -> Result<Self, CodecError> {
        let mut points = Self {
            at,
            sketch: section.id.clone(),
            native_ref: section.native_ref.clone(),
            unread_point: NonBlankString::new("creo:point")
                .ok_or_else(|| CodecError::malformed("Creo v11 point kind is blank"))?,
            curves: BTreeMap::new(),
            unread: BTreeMap::new(),
            point_entities: BTreeSet::new(),
            record_classes: BTreeMap::new(),
            standing: BTreeMap::new(),
            minted: BTreeMap::new(),
            roles: BTreeMap::new(),
        };
        let mut records = BTreeMap::new();
        for curve in &section.curves {
            let entity = &curve.stored;
            let geometry = curve.millimetres.planar();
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
                Some(geometry) => match geometry.ends() {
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
                                unjoined.push(format!("{}:{} ({record})", entity.id, end.name()));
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
        let mut classes = BTreeMap::<&str, bool>::new();
        for curve in &section.curves {
            for record in &curve.stored.endpoint_refs {
                *classes.entry(record).or_insert(true) &= curve.stored.construction == Some(true);
            }
        }
        for (record, (point, _)) in records {
            points.record_classes.insert(
                point,
                classes.get(record.as_str()).copied().unwrap_or(false),
            );
        }
        Ok(points)
    }

    fn classify(&mut self, section: &Section, losses: &mut Vec<LossNote>) {
        let mut inferred = false;
        for (point, entity) in &mut self.minted {
            let construction = self.record_classes.get(point) == Some(&true);
            entity.construction = construction.then_some(true);
            inferred |= entity.construction == Some(true);
        }
        if inferred {
            crate::decode::section::note_construction_inferred(&section.id, losses);
        }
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
                native_ref: self.native_ref.clone().and_then(native_record_id),
                ..SketchEntity::new(id, self.sketch.clone(), definition)
            },
        );
    }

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

    fn position_on(&self, curve: &SketchEntityId, point: CurvePoint) -> Option<Standing> {
        let geometry = self.curves.get(curve)?.as_ref();
        let unread = self.unread.get(curve).map(String::as_str);
        let index = match point {
            CurvePoint::Start => 0,
            CurvePoint::End => 1,
            CurvePoint::Center => {
                return match geometry {
                    Some(geometry) => geometry.center().map(Standing::At),
                    None => matches!(unread, Some("circle" | "arc")).then_some(Standing::Unread),
                }
            }
        };
        match geometry {
            Some(geometry) => match geometry.ends() {
                Some(ends) => Some(Standing::At(ends[index])),
                None => matches!(geometry, PlanarCurve::Nurbs(_)).then_some(Standing::Unread),
            },
            None => {
                (!matches!(unread, None | Some("circle" | "point"))).then_some(Standing::Unread)
            }
        }
    }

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
        if self.curves.contains_key(entity) || self.minted.contains_key(entity) {
            return Operand::Entity(entity.clone());
        }
        StoredOperand {
            record: Some(entity.as_str()),
            ..StoredOperand::new(&nonblank_literal!("creo:section_entity"))
        }
        .unresolved(codec_id!("creo"), &self.at)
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

    fn bounded(&self, entity: &SketchEntityId) -> Option<bool> {
        if let Some(curve) = self.curves.get(entity).and_then(Option::as_ref) {
            return Some(curve.is_bounded());
        }
        match self.unread.get(entity)?.as_str() {
            "arc" => Some(true),
            "circle" => Some(false),
            _ => None,
        }
    }
}

fn minted_point(record: &str) -> Option<SketchEntityId> {
    let key = record
        .strip_prefix("creo:featdefs:sketch#")?
        .replacen(":point#", "/", 1);
    crate::identity::compose_checked::<SketchEntityId>(&SKETCH_POINT, key).ok()
}

struct Stated {
    statement: Statement<Planar>,
    unplaced: bool,
    unread: bool,
}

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
