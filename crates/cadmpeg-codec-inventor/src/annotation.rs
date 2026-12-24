// SPDX-License-Identifier: Apache-2.0
//! Part-model annotations, their tolerances, and their targets.
//!
//! A feature label names an annotation owner. A dimension owner names one
//! value record and its geometry intents. A relation joins each intent to a
//! selection item, and a naming selector names that item with a key of the
//! naming table of the segment. The key selects a name record. A generated
//! name record matches the generated-name attributes of the active body, and
//! an edge name record names an edge by its two faces. A frame or datum owner
//! takes the faces of the tolerance feature that lists it.

mod names;
mod records;

use cadmpeg_ir::design::options::NativeOptions;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{
    DeviationPair, FitDeviations, LimitSide, Tolerance as DimensionTolerance,
};
use cadmpeg_ir::ids::{EdgeId, FaceId, PmiId};
use cadmpeg_ir::pmi::{
    DatumReference, DimensionModifier, FitZone, GeometricToleranceKind, LimitsAndFits,
    PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind as DimensionKind, PmiMagnitude,
    PmiQuantity, PmiTarget, PmiValue,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::design::PmDcParameter;
use crate::feature::{
    PmDcFeatureLabel, PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
};
use crate::loss::InventorLossCode;
use crate::pmdc::PmDcReference;
use crate::rse::{RecordFrameState, RseInventory, SegmentBulkState, SegmentKind};
use names::{
    edge_name, edge_sketch_name, generated_name, BodyNames, EntityKind, NameFamily, EDGE_NAME,
    EDGE_SKETCH_NAME, EDGE_SKETCH_NAME_ALT,
};
use records::{
    datum_feature, edge_selector, face_selector, frame_row, geometry_link, naming_table, owner,
    relation, relation_intent_offset, tolerance_feature, tolerance_owner, trailing_reference,
    value, Measure, Record, Segment, Selector, ToleranceFeature, Value, DATUM_FEATURE, DATUM_OWNER,
    EDGE_ITEM, EDGE_SELECTOR, FACE_RELATION, FACE_SELECTOR, FEATURE_FACE_SELECTOR, FRAME_OWNER,
    FRAME_ROW, GEOMETRY, GEOMETRY_LINK, INTENT, LEADER_OWNER, NAMING_TABLE, PAIR_RELATION,
    SIZE_RELATION, TOLERANCE_DEVIATION, TOLERANCE_FEATURE, TOLERANCE_SYMMETRIC, WORK_AXIS,
};

/// Internal centimetres per neutral millimetre.
const MILLIMETRES_PER_CENTIMETRE: f64 = 10.0;
/// Byte length of the trailing item, context, key, and flag fields of an edge
/// selector.
const EDGE_SELECTOR_TAIL_LEN: usize = 13;

/// Segment major versions whose annotation records follow this grammar.
pub(crate) const fn version_supported(version: u8) -> bool {
    matches!(version, 25 | 28)
}

pub(crate) struct Inputs<'a> {
    pub(crate) rse: &'a RseInventory<'a>,
    pub(crate) labels: &'a [PmDcFeatureLabel],
    pub(crate) parameters: &'a [PmDcParameter],
    pub(crate) properties: &'a [PmDcFeatureProperty],
}

/// A feature label of one segment: the record that it labels, its name, and
/// its participants.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Label {
    owner: u32,
    name: Option<String>,
    participants: Vec<u32>,
}

/// The face collections and face items of one segment.
#[derive(Debug, Default)]
struct Selections {
    /// Face collection to its face items.
    collections: HashMap<u32, Vec<u32>>,
    /// Face item to the source indexes of its face selectors.
    face_items: HashMap<u32, Vec<u32>>,
}

/// Per-segment indexes from intents to selectors, and the records that
/// failed their grammar.
#[derive(Default)]
struct Joins {
    items: HashMap<u32, Vec<u32>>,
    geometry: HashMap<u32, Vec<u32>>,
    selectors: HashMap<u32, Vec<Selector>>,
    feature_selectors: HashMap<u32, Vec<Selector>>,
    tables: HashMap<u32, HashMap<u32, u32>>,
    failed_intents: HashSet<u32>,
    failed_items: HashSet<u32>,
    failed_sources: HashSet<u32>,
    /// The records outside the grammar that only annotations read, with why.
    malformed: Vec<(u32, &'static str)>,
}

/// The ordinal that a qualified reference at `offset` of a payload names, when
/// it names a record of one of `types`.
fn reference_at(
    segment: &Segment<'_>,
    payload: View<'_>,
    offset: usize,
    types: &[[u8; 16]],
) -> Option<u32> {
    let reference = PmDcReference::from_packed(View::u32_le_at(payload.window(), offset)?);
    (reference.qualified()
        && segment
            .target_type(reference)
            .is_some_and(|type_id| types.contains(&type_id)))
    .then(|| reference.record_ordinal())
    .flatten()
}

impl Joins {
    fn new(ctx: &DecodeContext<'_>, segment: &Segment<'_>) -> Self {
        let mut joins = Self::default();
        let mut ordinals: Vec<_> = segment.records.keys().copied().collect();
        ordinals.sort_unstable();
        for record_ordinal in ordinals {
            let Some(record) = segment.records.get(&record_ordinal) else {
                continue;
            };
            joins.admit(ctx, segment, record_ordinal, record);
        }
        joins
    }

    fn admit(
        &mut self,
        ctx: &DecodeContext<'_>,
        segment: &Segment<'_>,
        record_ordinal: u32,
        record: &Record<'_>,
    ) {
        let payload = record.payload;
        let last = |back: usize, types: &[[u8; 16]]| {
            payload
                .window()
                .len()
                .checked_sub(back)
                .and_then(|offset| reference_at(segment, payload, offset, types))
        };
        match record.type_id {
            SIZE_RELATION | FACE_RELATION | PAIR_RELATION => match relation(segment, payload) {
                Ok((intent, items)) => self.items.entry(intent).or_default().extend(items),
                Err(_) => {
                    self.malformed.push((
                        record_ordinal,
                        "annotation relation is outside the established grammar",
                    ));
                    if let Some(intent) =
                        reference_at(segment, payload, relation_intent_offset(segment), &[INTENT])
                    {
                        self.failed_intents.insert(intent);
                    }
                }
            },
            GEOMETRY_LINK => match geometry_link(segment, payload) {
                Ok((item, geometry)) => self.geometry.entry(item).or_default().push(geometry),
                Err(_) => {
                    self.malformed.push((
                        record_ordinal,
                        "annotation geometry link is outside the established grammar",
                    ));
                    if let Some(item) = last(4, &[EDGE_ITEM, WORK_AXIS]) {
                        self.failed_items.insert(item);
                    }
                }
            },
            FACE_SELECTOR => match face_selector(ctx, segment, payload, &[GEOMETRY]) {
                Ok(selector) => self
                    .selectors
                    .entry(selector.item)
                    .or_default()
                    .push(selector),
                Err(_) => {
                    self.malformed.push((
                        record_ordinal,
                        "annotation face selector is outside the established grammar",
                    ));
                    if let Some(item) = last(4, &[GEOMETRY]) {
                        self.failed_items.insert(item);
                    }
                }
            },
            FEATURE_FACE_SELECTOR => {
                let state_offset = segment.state_header_len();
                let state = View::i32_le_at(payload.window(), state_offset);
                if state == Some(0) {
                    return;
                }
                match face_selector(ctx, segment, payload, &[crate::feature::FACE_ITEM_TYPE]) {
                    Ok(selector) => self
                        .feature_selectors
                        .entry(selector.source)
                        .or_default()
                        .push(selector),
                    Err(_) => {
                        self.malformed.push((
                            record_ordinal,
                            "tolerance-feature face selector is outside the established grammar",
                        ));
                        if let Some(source) = state_offset
                            .checked_sub(4)
                            .and_then(|offset| View::u32_le_at(payload.window(), offset))
                        {
                            self.failed_sources.insert(source);
                        }
                    }
                }
            }
            EDGE_SELECTOR => match edge_selector(ctx, segment, payload) {
                Ok(selector) => self
                    .selectors
                    .entry(selector.item)
                    .or_default()
                    .push(selector),
                Err(_) => {
                    self.malformed.push((
                        record_ordinal,
                        "annotation edge selector is outside the established grammar",
                    ));
                    if let Some(item) = last(EDGE_SELECTOR_TAIL_LEN, &[EDGE_ITEM, WORK_AXIS]) {
                        self.failed_items.insert(item);
                    }
                }
            },
            NAMING_TABLE => match naming_table(payload) {
                Ok(table) => {
                    self.tables.insert(record_ordinal, table);
                }
                Err(_) => self.malformed.push((
                    record_ordinal,
                    "annotation naming table is outside the established grammar",
                )),
            },
            _ => {}
        }
    }

    /// The selectors that name a selection item directly or through its
    /// stored geometry, or `None` when a selector of the item failed its
    /// grammar.
    fn item_selectors(&self, item: u32) -> Option<Vec<&Selector>> {
        if self.failed_items.contains(&item) {
            return None;
        }
        let mut found = Vec::new();
        found.extend(self.selectors.get(&item).into_iter().flatten());
        for geometry in self.geometry.get(&item).into_iter().flatten() {
            if self.failed_items.contains(geometry) {
                return None;
            }
            found.extend(self.selectors.get(geometry).into_iter().flatten());
        }
        Some(found)
    }
}

/// The joins of one segment that an annotation projection reads.
struct Scope<'s, 'a, 'm> {
    segment: &'s Segment<'a>,
    joins: &'s Joins,
    parameters: &'s HashMap<u32, f64>,
    selections: &'s Selections,
    /// The tolerance feature whose label lists each annotation owner, or
    /// `None` when the labels of two tolerance features list the owner.
    features: &'s HashMap<u32, Option<u32>>,
    /// Each tolerance feature of the segment, or `None` when it fails its
    /// grammar.
    tolerance_features: &'s HashMap<u32, Option<ToleranceFeature>>,
    /// The ordinals that a tolerance feature lists as members.
    members: &'s HashSet<u32>,
    names: &'s BodyNames<'m>,
}

/// An annotation record outside the established grammar, and the
/// annotation that it takes out of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Malformed {
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) detail: &'static str,
    pub(crate) annotation: Option<PmiId>,
}

/// An annotation whose value needs a parameter record that carries no decoded
/// parameter. The annotation leaves the document with that record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NeedsParameter {
    pub(crate) segment_token: String,
    pub(crate) parameter: u32,
    pub(crate) annotation: PmiId,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Outcome {
    dimensions: usize,
    frames: usize,
    frames_native: usize,
    leaders_native: usize,
    datum_systems_unresolved: usize,
    unresolved_targets: usize,
    malformed: Vec<Malformed>,
    needs_parameter: Vec<NeedsParameter>,
    tolerance_unresolved: usize,
    hole_parameters_assumed: usize,
    thread_diameters_assumed: usize,
}

impl Outcome {
    /// Records that record `ordinal` of `segment` is outside the grammar,
    /// and the annotation `annotation` it takes out of the document.
    fn refuse(
        &mut self,
        segment: &Segment<'_>,
        ordinal: u32,
        detail: &'static str,
        annotation: Option<PmiId>,
    ) {
        self.malformed.push(Malformed {
            segment_token: segment.token.clone(),
            record_ordinal: ordinal,
            detail,
            annotation,
        });
    }
}

/// The losses of a projection, the annotation records outside the
/// established grammar, and the annotations whose value needs a parameter
/// that is not decoded.
pub(crate) type Projected = (Vec<LossNote>, Vec<Malformed>, Vec<NeedsParameter>);

/// Projects the part annotations into `ir`. Returns the losses, the
/// annotation records outside the established grammar, and the dimensions
/// whose nominal parameter is not decoded.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    inputs: &Inputs<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) -> Result<Projected, CodecError> {
    let names = BodyNames::new(ir);
    let mut outcome = Outcome::default();
    let mut annotations = Vec::new();
    for rse_segment in &inputs.rse.segments {
        if rse_segment.kind != SegmentKind::PmDc {
            continue;
        }
        let Some(version) = rse_segment.registry.map(|join| join.version_major) else {
            continue;
        };
        if !version_supported(version) {
            continue;
        }
        let SegmentBulkState::Framed(bulk) = &rse_segment.bulk else {
            continue;
        };
        let RecordFrameState::Framed(table) = &bulk.records else {
            continue;
        };
        let segment = Segment {
            token: rse_segment.pair.token.as_str().to_owned(),
            version,
            records: table
                .records
                .iter()
                .map(|record| {
                    (
                        record.ordinal,
                        Record {
                            type_id: record.type_id,
                            payload: record.payload,
                        },
                    )
                })
                .collect(),
        };
        let token_key = rse_segment.pair.token.key();
        let parameters = inputs
            .parameters
            .iter()
            .filter(|parameter| &parameter.identity.segment_token == token_key)
            .map(|parameter| {
                (
                    parameter.identity.record_ordinal,
                    parameter.model_value.get(),
                )
            })
            .collect::<HashMap<_, _>>();
        let mut selections = Selections::default();
        for property in inputs
            .properties
            .iter()
            .filter(|property| &property.identity.segment_token == token_key)
        {
            let ordinal = property.identity.record_ordinal;
            match &property.kind {
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::FaceCollection,
                    items,
                } => {
                    selections.collections.insert(
                        ordinal,
                        items
                            .references()
                            .iter()
                            .filter_map(|reference| reference.record_ordinal())
                            .collect(),
                    );
                }
                PmDcFeaturePropertyKind::FaceItem { index_references } => {
                    selections
                        .face_items
                        .insert(ordinal, index_references.values().to_vec());
                }
                _ => {}
            }
        }
        let labels: Vec<Label> = inputs
            .labels
            .iter()
            .filter(|label| &label.identity.segment_token == token_key)
            .filter_map(|label| {
                Some(Label {
                    owner: label.header.owner.record_ordinal()?,
                    name: label.name().map(str::to_owned),
                    participants: label
                        .participants
                        .references()
                        .iter()
                        .filter_map(|reference| reference.record_ordinal())
                        .collect(),
                })
            })
            .collect();
        annotations.extend(project_segment(
            ctx,
            &segment,
            &labels,
            (&parameters, &selections),
            &names,
            &mut outcome,
        )?);
    }
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(annotations.len()),
        "Inventor part annotations",
    )?;
    ir.model.pmi.extend(annotations);
    ir.model
        .pmi
        .sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    let losses = losses(&outcome);
    Ok((losses, outcome.malformed, outcome.needs_parameter))
}

fn project_segment(
    ctx: &DecodeContext<'_>,
    segment: &Segment<'_>,
    labels: &[Label],
    (parameters, selections): (&HashMap<u32, f64>, &Selections),
    names: &BodyNames<'_>,
    outcome: &mut Outcome,
) -> Result<Vec<PmiAnnotation>, CodecError> {
    let joins = Joins::new(ctx, segment);
    for (ordinal, detail) in &joins.malformed {
        outcome.refuse(segment, *ordinal, detail, None);
    }
    let mut features = HashMap::new();
    for label in labels {
        if segment.record(label.owner, TOLERANCE_FEATURE).is_none() {
            continue;
        }
        for participant in &label.participants {
            features
                .entry(*participant)
                .and_modify(|feature: &mut Option<u32>| {
                    if *feature != Some(label.owner) {
                        *feature = None;
                    }
                })
                .or_insert(Some(label.owner));
        }
    }
    let tolerance_features: HashMap<u32, Option<ToleranceFeature>> = segment
        .records
        .iter()
        .filter(|(_, record)| record.type_id == TOLERANCE_FEATURE)
        .map(|(ordinal, record)| {
            (
                *ordinal,
                tolerance_feature(ctx, segment, record.payload).ok(),
            )
        })
        .collect();
    let members: HashSet<u32> = tolerance_features
        .values()
        .flatten()
        .flat_map(|parsed| parsed.members.iter().copied())
        .collect();
    let scope = Scope {
        segment,
        joins: &joins,
        parameters,
        selections,
        features: &features,
        tolerance_features: &tolerance_features,
        members: &members,
        names,
    };
    let names_by_owner = labels
        .iter()
        .map(|label| (label.owner, label.name.clone()))
        .collect::<HashMap<_, _>>();
    let (mut annotations, datum_ids) = datums(ctx, &scope, &names_by_owner, outcome)?;
    for label in labels {
        let Some(record) = segment.records.get(&label.owner) else {
            continue;
        };
        if record.type_id == LEADER_OWNER {
            outcome.leaders_native += 1;
            continue;
        }
        if record.type_id == FRAME_OWNER {
            annotations.extend(frame(
                &scope,
                &datum_ids,
                (record.payload, label.owner),
                label.name.as_deref(),
                outcome,
            )?);
            continue;
        }
        let Some(measure) = Measure::of(record.type_id) else {
            continue;
        };
        if let Some(annotation) = dimension(
            ctx,
            &scope,
            measure,
            (record.payload, label.owner),
            label.name.as_deref(),
            outcome,
        )? {
            annotations.push(annotation);
        }
    }
    Ok(annotations)
}

fn dimension(
    ctx: &DecodeContext<'_>,
    scope: &Scope<'_, '_, '_>,
    measure: Measure,
    (payload, owner_ordinal): (View<'_>, u32),
    name: Option<&str>,
    outcome: &mut Outcome,
) -> Result<Option<PmiAnnotation>, CodecError> {
    let segment = scope.segment;
    let mut refuse = |ordinal, detail| -> Result<Option<PmiAnnotation>, CodecError> {
        let annotation = annotation_id(segment, owner_ordinal)?;
        outcome.refuse(segment, ordinal, detail, Some(annotation));
        Ok(None)
    };
    let Ok(owner) = owner(segment, payload, measure) else {
        return refuse(
            owner_ordinal,
            "dimension owner is outside the established grammar",
        );
    };
    let Some(value_payload) = segment.record(owner.value, measure.value_type()) else {
        return refuse(
            owner_ordinal,
            "dimension owner names no value record of its measure",
        );
    };
    let Ok(value) = value(ctx, segment, value_payload, measure) else {
        return refuse(
            owner.value,
            "dimension value is outside the established grammar",
        );
    };
    if value.measure != measure.code() {
        return refuse(
            owner.value,
            "dimension value stores a measure other than that of its owner",
        );
    }
    let kind = match measure {
        Measure::Linear => DimensionKind::Location,
        Measure::Angular => DimensionKind::Angular,
        Measure::Diameter | Measure::HoleNote => DimensionKind::Diameter,
        Measure::Radial => DimensionKind::Radius,
    };
    let quantity = if measure == Measure::Angular {
        PmiQuantity::Angle
    } else {
        PmiQuantity::Length
    };
    let scale = if quantity == PmiQuantity::Length {
        MILLIMETRES_PER_CENTIMETRE
    } else {
        1.0
    };
    let nominal = match value.thread_diameter {
        Some(diameter) => diameter,
        None => {
            let Some(&model_value) = scope.parameters.get(&value.nominal_parameter) else {
                outcome.needs_parameter.push(NeedsParameter {
                    segment_token: segment.token.clone(),
                    parameter: value.nominal_parameter,
                    annotation: annotation_id(segment, owner_ordinal)?,
                });
                return Ok(None);
            };
            model_value * scale
        }
    };
    let nominal = PmiValue::new(nominal, quantity);
    let Tolerance {
        tolerance: mut stated,
        resolved,
        kept,
    } = tolerance(&value, scale);
    let display_without_tolerance =
        value.display == 1 && stated.is_none() && (!resolved || kept.is_some());
    let mut definition = PmiDimension::new(kind);
    match value.display {
        1 if display_without_tolerance => {}
        1 if stated.is_none() => stated = Some(DimensionTolerance::Basic),
        1 => {
            definition
                .modifiers
                .insert(DimensionModifier::TheoreticallyExact);
        }
        2 => {
            definition.modifiers.insert(DimensionModifier::Reference);
        }
        _ => {}
    }
    definition.nominal = nominal.map(Dimension::Literal);
    let displayed_form = (stated.is_some() || kept.is_some()) && value.tolerance != 0;
    definition.tolerance = stated;
    if !resolved {
        outcome.tolerance_unresolved += 1;
    }
    let targets = targets(scope, &owner.intents, outcome);
    outcome.dimensions += 1;
    if value.hole_parameters_assumed {
        outcome.hole_parameters_assumed += 1;
    }
    if value.thread_diameter.is_some() {
        outcome.thread_diameters_assumed += 1;
    }
    let mut annotation = PmiAnnotation::new(
        annotation_id(segment, owner_ordinal)?,
        targets.into_iter().map(Into::into).collect(),
        PmiDefinition::Dimension(definition),
    );
    annotation.name = name.map(str::to_owned);
    if display_without_tolerance {
        annotation.native_options.insert(
            cadmpeg_ir::codec_name!("inventor:display"),
            NativeOption::Integer(Dimension::Literal(i64::from(value.display))),
        );
    }
    if let Some((lower, upper)) = kept {
        for (name, deviation) in [
            (cadmpeg_ir::codec_name!("inventor:lower_deviation"), lower),
            (cadmpeg_ir::codec_name!("inventor:upper_deviation"), upper),
        ] {
            annotation.native_options.insert(
                name,
                NativeOption::measured(PmiValue::from_parts(deviation, quantity)),
            );
        }
    }
    if displayed_form {
        annotation.source_settings.insert(
            cadmpeg_ir::codec_name!("inventor:tol_type"),
            NativeOption::Integer(Dimension::Literal(i64::from(value.tolerance))),
        );
    }
    Ok(Some(annotation))
}

fn annotation_id(segment: &Segment<'_>, owner: u32) -> Result<PmiId, CodecError> {
    PmiId::try_from(format!("inventor:annotation:pmi#{}-{owner}", segment.token))
        .map_err(|_| CodecError::malformed("invalid Inventor annotation identity"))
}

/// The distinct targets of the intents of an owner.
fn targets(scope: &Scope<'_, '_, '_>, intents: &[u32], outcome: &mut Outcome) -> Vec<PmiTarget> {
    let mut targets = Vec::new();
    for intent in intents {
        if scope.joins.failed_intents.contains(intent) {
            outcome.unresolved_targets += 1;
        }
        let resolved = intent_targets(scope, *intent);
        if resolved.is_empty() {
            outcome.unresolved_targets += 1;
        }
        for target in resolved {
            match target {
                Some(target) if !targets.contains(&target) => targets.push(target),
                Some(_) => {}
                None => outcome.unresolved_targets += 1,
            }
        }
    }
    targets
}

/// The faces or edges that the selectors of an intent name, one for each
/// selection item. `None` marks an unresolved item.
fn intent_targets(scope: &Scope<'_, '_, '_>, intent: u32) -> Vec<Option<PmiTarget>> {
    scope
        .joins
        .items
        .get(&intent)
        .into_iter()
        .flatten()
        .map(|item| {
            let selectors = scope.joins.item_selectors(*item)?;
            agreed_target(scope, &selectors)
        })
        .collect()
}

/// The target that every selector selects, when they agree.
fn agreed_target(scope: &Scope<'_, '_, '_>, selectors: &[&Selector]) -> Option<PmiTarget> {
    let mut found: Option<PmiTarget> = None;
    for selector in selectors {
        let target = selector_target(scope, selector)?;
        match &found {
            None => found = Some(target),
            Some(previous) if *previous == target => {}
            Some(_) => return None,
        }
    }
    found
}

fn selector_target(scope: &Scope<'_, '_, '_>, selector: &Selector) -> Option<PmiTarget> {
    let table = scope.joins.tables.get(&selector.table)?;
    if selector.face {
        let face = name_entity(scope, table, selector.key, EntityKind::Face)?;
        return Some(PmiTarget::Face {
            face: FaceId::mint(face).ok()?,
        });
    }
    let ordinal = *table.get(&selector.key)?;
    let record = scope.segment.records.get(&ordinal)?;
    if record.type_id == EDGE_SKETCH_NAME || record.type_id == EDGE_SKETCH_NAME_ALT {
        let name = edge_sketch_name(record.payload).ok()?;
        let edge = scope.names.select(&name.generated(), EntityKind::Edge)?;
        return Some(PmiTarget::Edge {
            edge: EdgeId::mint(edge).ok()?,
        });
    }
    let faces = edge_name(scope.segment.record(ordinal, EDGE_NAME)?).ok()??;
    let first = name_entity(scope, table, faces[0], EntityKind::Face)?;
    let second = name_entity(scope, table, faces[1], EntityKind::Face)?;
    let edge = scope.names.shared_edge(first, second)?;
    Some(PmiTarget::Edge {
        edge: EdgeId::mint(edge).ok()?,
    })
}

fn name_entity<'m>(
    scope: &Scope<'_, '_, 'm>,
    table: &HashMap<u32, u32>,
    key: u32,
    kind: EntityKind,
) -> Option<&'m str> {
    let record = scope.segment.records.get(table.get(&key)?)?;
    let family = NameFamily::of(record.type_id)?;
    let name = generated_name(family, record.payload).ok()?;
    scope.names.select(&name, kind)
}

/// The targets of a frame or datum owner: those of its intent, or else the
/// faces of the tolerance feature that lists it.
fn owner_targets(
    scope: &Scope<'_, '_, '_>,
    owner: u32,
    intents: &[u32],
    outcome: &mut Outcome,
) -> Vec<PmiTarget> {
    let mut intent_outcome = Outcome::default();
    let found = targets(scope, intents, &mut intent_outcome);
    if found.is_empty() {
        match scope.features.get(&owner) {
            Some(Some(feature)) => return feature_faces(scope, *feature, None, outcome),
            Some(None) => outcome.unresolved_targets += 1,
            None => {}
        }
    }
    outcome.unresolved_targets += intent_outcome.unresolved_targets;
    found
}

/// The faces of a tolerance feature and of its member tolerance features.
fn feature_faces(
    scope: &Scope<'_, '_, '_>,
    feature: u32,
    parent: Option<u32>,
    outcome: &mut Outcome,
) -> Vec<PmiTarget> {
    let Some(parsed) = scope.tolerance_features.get(&feature) else {
        outcome.refuse(
            scope.segment,
            parent.unwrap_or(feature),
            "tolerance feature lists a member that is no tolerance feature",
            None,
        );
        return Vec::new();
    };
    let Some(parsed) = parsed
        .as_ref()
        .filter(|parsed| (parsed.attachments == 0) == scope.members.contains(&feature))
    else {
        outcome.refuse(
            scope.segment,
            feature,
            "tolerance feature is outside the established grammar or disagrees with its membership",
            None,
        );
        return Vec::new();
    };
    let mut faces = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut novel = |target: &PmiTarget| match target {
        PmiTarget::Face { face } => seen.insert((true, face.as_str().to_owned())),
        PmiTarget::Edge { edge } => seen.insert((false, edge.as_str().to_owned())),
        _ => true,
    };
    if let Some(collection) = parsed.face_collection {
        match scope.selections.collections.get(&collection) {
            Some(items) => {
                for item in items {
                    match face_item_faces(scope, *item) {
                        Some(item_faces) => {
                            for face in item_faces {
                                if novel(&face) {
                                    faces.push(face);
                                }
                            }
                        }
                        None => outcome.unresolved_targets += 1,
                    }
                }
            }
            None => outcome.unresolved_targets += 1,
        }
    }
    if parent.is_none() {
        for member in &parsed.members {
            for face in feature_faces(scope, *member, Some(feature), outcome) {
                if novel(&face) {
                    faces.push(face);
                }
            }
        }
    }
    faces
}

/// The faces that the face selectors listed by a face item select, or
/// `None` when a listed selector is missing, malformed, or selects nothing.
fn face_item_faces(scope: &Scope<'_, '_, '_>, item: u32) -> Option<Vec<PmiTarget>> {
    let sources = scope.selections.face_items.get(&item)?;
    let mut faces = Vec::new();
    for source in sources {
        if scope.joins.failed_sources.contains(source) {
            return None;
        }
        let [selector] = scope.joins.feature_selectors.get(source)?.as_slice() else {
            return None;
        };
        if selector.item != item {
            return None;
        }
        faces.push(selector_target(scope, selector)?);
    }
    Some(faces)
}

/// The tolerance of a value record.
struct Tolerance {
    tolerance: Option<DimensionTolerance>,
    /// The tolerance form is one of the established codes.
    resolved: bool,
    /// The stored lower and upper deviations that state no tolerance zone, or
    /// that a fit stores in the wrong order.
    kept: Option<(FiniteReal, FiniteReal)>,
}

/// A value record's tolerance: symmetric, deviation, and limit forms are
/// displays of one pair of deviations (the form stays `inventor:tol_type`);
/// form 2 holds a designation beside its stored deviations, and form 4 is a
/// maximum. Two equal deviations are no tolerance.
fn tolerance(value: &Value, scale: f64) -> Tolerance {
    let at = |internal: f64| FiniteReal::new(internal * scale);
    let stored = |lower: f64, upper: f64| at(lower).zip(at(upper));
    let mut kept = None;
    let mut zone = |lower: f64, upper: f64| {
        let (lower, upper) = stored(lower, upper)?;
        match DeviationPair::new(lower, upper) {
            DeviationPair::Ordered(deviations) => {
                Some(Some(DimensionTolerance::Deviations(deviations)))
            }
            DeviationPair::Equal(_) => {
                kept = Some((lower, upper));
                Some(None)
            }
            DeviationPair::Reversed(_) => None,
        }
    };
    let tolerance = match value.tolerance {
        0 => Some(None),
        TOLERANCE_SYMMETRIC => zone(-value.upper.abs(), value.upper.abs()),
        TOLERANCE_DEVIATION | 3 => zone(value.lower, value.upper),
        2 => stored(value.lower, value.upper)
            .zip(fit(&value.hole_fit, &value.shaft_fit))
            .map(|((lower, upper), (fit, mate))| {
                let deviations = match DeviationPair::new(lower, upper) {
                    DeviationPair::Ordered(deviations) => {
                        Some(FitDeviations::Unchecked(deviations))
                    }
                    DeviationPair::Equal(both) if both.get() == 0.0 => None,
                    DeviationPair::Equal(_) | DeviationPair::Reversed(_) => {
                        kept = Some((lower, upper));
                        None
                    }
                };
                Some(DimensionTolerance::Fit {
                    fit,
                    mate,
                    deviations,
                })
            }),
        4 => Some(Some(DimensionTolerance::SingleLimit(LimitSide::Maximum))),
        _ => None,
    };
    Tolerance {
        resolved: tolerance.is_some(),
        tolerance: tolerance.flatten(),
        kept,
    }
}

/// The designations a record stores: the first stored, the hole slot before
/// the shaft slot, is the dimension's own, and the other is its mate.
fn fit(hole: &str, shaft: &str) -> Option<(LimitsAndFits, Option<LimitsAndFits>)> {
    let hole = (!hole.is_empty()).then(|| designation(hole, FitZone::Hole));
    let shaft = (!shaft.is_empty()).then(|| designation(shaft, FitZone::Shaft));
    match (hole, shaft) {
        (Some(hole), Some(shaft)) => Some((hole?, Some(shaft?))),
        (Some(fit), None) | (None, Some(fit)) => Some((fit?, None)),
        (None, None) => None,
    }
}

/// One designation: its fundamental-deviation letters, in the case ISO 286
/// gives the zone, and its grade.
fn designation(class: &str, zone: FitZone) -> Option<LimitsAndFits> {
    let split = class.find(|character: char| character.is_ascii_digit())?;
    let (letters, grade) = class.split_at(split);
    let valid_letters = match zone {
        FitZone::Hole => letters
            .chars()
            .all(|character| character.is_ascii_uppercase()),
        FitZone::Shaft => letters
            .chars()
            .all(|character| character.is_ascii_lowercase()),
    };
    if !valid_letters || !grade.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }
    Some(LimitsAndFits {
        form_variance: cadmpeg_core::text::NonBlankString::new(letters.to_ascii_uppercase())?,
        zone,
        grade: cadmpeg_core::text::NonBlankString::new(grade)?,
        source: None,
    })
}

/// The datum annotations of a segment, and the datum annotation of each
/// datum feature.
fn datums(
    ctx: &DecodeContext<'_>,
    scope: &Scope<'_, '_, '_>,
    labels: &HashMap<u32, Option<String>>,
    outcome: &mut Outcome,
) -> Result<(Vec<PmiAnnotation>, HashMap<u32, PmiId>), CodecError> {
    let segment = scope.segment;
    let mut annotations: Vec<PmiAnnotation> = Vec::new();
    let mut ids = HashMap::new();
    let mut features: Vec<_> = segment
        .records
        .iter()
        .filter(|(_, record)| record.type_id == DATUM_FEATURE)
        .map(|(ordinal, record)| (*ordinal, record.payload))
        .collect();
    features.sort_by_key(|(ordinal, _)| *ordinal);
    for (feature, payload) in features {
        let Ok((owner, label)) = datum_feature(ctx, segment, payload) else {
            outcome.refuse(
                segment,
                feature,
                "datum feature is outside the established grammar",
                None,
            );
            continue;
        };
        let id = annotation_id(segment, owner)?;
        let Some(owner_payload) = segment.record(owner, DATUM_OWNER) else {
            outcome.refuse(segment, feature, "datum feature names no datum owner", None);
            continue;
        };
        let Ok(intent) = tolerance_owner(segment, owner_payload) else {
            outcome.refuse(
                segment,
                owner,
                "datum owner is outside the established grammar",
                Some(id),
            );
            continue;
        };
        let targets = owner_targets(scope, owner, intent.as_slice(), outcome);
        let identification = cadmpeg_core::text::NonBlankString::new(label);
        if let Some(existing) = annotations.iter_mut().find(|item| item.id == id) {
            if let PmiDefinition::Datum {
                identification: current,
            } = &mut existing.definition
            {
                if current.is_none() {
                    *current = identification;
                } else if identification.is_some() && *current != identification {
                    outcome.refuse(
                        segment,
                        feature,
                        "datum features state different labels for one owner",
                        None,
                    );
                    continue;
                }
            }
            ids.insert(feature, id);
            continue;
        }
        ids.insert(feature, id.clone());
        annotations.push(PmiAnnotation {
            unstated: None,
            id,
            name: labels.get(&owner).cloned().flatten(),
            visible: None,
            targets: targets.into_iter().map(Into::into).collect(),
            definition: PmiDefinition::Datum { identification },
            native_ref: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        });
    }
    Ok((annotations, ids))
}

/// The identity of the datum system of the frame owner `owner_ordinal`.
fn datum_system_id(segment: &Segment<'_>, owner_ordinal: u32) -> Result<PmiId, CodecError> {
    PmiId::try_from(format!(
        "inventor:annotation:pmi#{}-{owner_ordinal}-datums",
        segment.token
    ))
    .map_err(|_| CodecError::malformed("invalid Inventor datum-system identity"))
}

fn characteristic(code: u32) -> Option<GeometricToleranceKind> {
    Some(match code {
        1 => GeometricToleranceKind::Straightness,
        2 => GeometricToleranceKind::Flatness,
        3 => GeometricToleranceKind::Roundness,
        5 => GeometricToleranceKind::SurfaceProfile,
        7 => GeometricToleranceKind::Perpendicularity,
        9 => GeometricToleranceKind::Position,
        10 => GeometricToleranceKind::Concentricity,
        11 => GeometricToleranceKind::CircularRunout,
        12 => GeometricToleranceKind::Symmetry,
        13 => GeometricToleranceKind::TotalRunout,
        _ => return None,
    })
}

/// A geometric tolerance and its datum system from a frame owner.
fn frame(
    scope: &Scope<'_, '_, '_>,
    datum_ids: &HashMap<u32, PmiId>,
    (payload, owner_ordinal): (View<'_>, u32),
    name: Option<&str>,
    outcome: &mut Outcome,
) -> Result<Vec<PmiAnnotation>, CodecError> {
    let segment = scope.segment;
    let mut refuse = |ordinal, detail| -> Result<Vec<PmiAnnotation>, CodecError> {
        let annotation = annotation_id(segment, owner_ordinal)?;
        outcome.refuse(segment, ordinal, detail, Some(annotation));
        Ok(Vec::new())
    };
    let Ok(intent) = tolerance_owner(segment, payload) else {
        return refuse(
            owner_ordinal,
            "frame owner is outside the established grammar",
        );
    };
    let Some((row_ordinal, row_payload)) =
        trailing_reference(payload).and_then(|row| Some((row, segment.record(row, FRAME_ROW)?)))
    else {
        return refuse(owner_ordinal, "frame owner names no frame row");
    };
    let Ok(row) = frame_row(segment, row_payload) else {
        return refuse(row_ordinal, "frame row is outside the established grammar");
    };
    let kind = characteristic(row.characteristic);
    let magnitude = scope.parameters.get(&row.magnitude).map(|value| {
        PmiValue::new(value * MILLIMETRES_PER_CENTIMETRE, PmiQuantity::Length)
            .and_then(PmiMagnitude::new)
    });
    let native = kind.is_none()
        || !row.plain
        || matches!(magnitude, Some(None))
        || row.secondary.iter().any(|parameter| {
            scope
                .parameters
                .get(parameter)
                .is_some_and(|value| *value != 0.0)
        });
    let missing = std::iter::once(row.magnitude)
        .chain(row.secondary.iter().copied())
        .filter(|parameter| !scope.parameters.contains_key(parameter))
        .collect::<Vec<_>>();
    let (false, true, Some(kind), Some(Some(magnitude))) =
        (native, missing.is_empty(), kind, magnitude)
    else {
        if native {
            outcome.frames_native += 1;
        } else {
            let mut dropped = vec![annotation_id(segment, owner_ordinal)?];
            if row.frame_reference.is_none()
                && !row.datums.is_empty()
                && row.datums.iter().all(|datum| datum_ids.contains_key(datum))
            {
                dropped.push(datum_system_id(segment, owner_ordinal)?);
            }
            for parameter in missing {
                outcome
                    .needs_parameter
                    .extend(dropped.iter().map(|annotation| NeedsParameter {
                        segment_token: segment.token.clone(),
                        parameter,
                        annotation: annotation.clone(),
                    }));
            }
        }
        return Ok(Vec::new());
    };
    let mut annotations = Vec::new();
    let datum_system = if row.frame_reference.is_some() {
        outcome.datum_systems_unresolved += 1;
        None
    } else {
        let references: Option<Vec<DatumReference>> = row
            .datums
            .iter()
            .zip(1_u32..)
            .map(|(datum, precedence)| {
                Some(DatumReference {
                    datum: datum_ids.get(datum)?.clone(),
                    precedence: std::num::NonZeroU32::new(precedence)?,
                    modifiers: Vec::new(),
                })
            })
            .collect();
        match references {
            None => {
                outcome.datum_systems_unresolved += 1;
                None
            }
            Some(references) if references.is_empty() => None,
            Some(references) => {
                let id = datum_system_id(segment, owner_ordinal)?;
                annotations.push(PmiAnnotation {
                    unstated: None,
                    id: id.clone(),
                    name: None,
                    visible: None,
                    targets: Vec::new(),
                    definition: PmiDefinition::DatumSystem { references },
                    native_ref: None,
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                });
                Some(id)
            }
        }
    };
    annotations.push(PmiAnnotation {
        unstated: None,
        id: annotation_id(segment, owner_ordinal)?,
        name: name.map(str::to_owned),
        visible: None,
        targets: owner_targets(scope, owner_ordinal, intent.as_slice(), outcome)
            .into_iter()
            .map(Into::into)
            .collect(),
        definition: PmiDefinition::GeometricTolerance {
            tolerance: kind,
            magnitude: Some(magnitude),
            defined_unit: None,
            defined_area_unit: None,
            defined_area_second_unit: None,
            datum_system,
            modifiers: Vec::new(),
            displacement: None,
            maximum_upper: None,
            composite_of: None,
            zones: Vec::new(),
        },
        native_ref: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    });
    outcome.frames += 1;
    Ok(annotations)
}

fn losses(outcome: &Outcome) -> Vec<LossNote> {
    let mut losses = Vec::new();
    if outcome.unresolved_targets > 0 {
        losses.push(InventorLossCode::PmiTargetUnresolved.note(format!(
            "{} annotation selection items name no unique active-body face or edge; their annotations carry no target for them",
            outcome.unresolved_targets
        )));
    }
    if outcome.tolerance_unresolved > 0 {
        losses.push(InventorLossCode::PmiToleranceUnresolved.note(format!(
            "{} dimensions store a tolerance outside the established forms or values; they transfer without a tolerance",
            outcome.tolerance_unresolved
        )));
    }
    if outcome.leaders_native > 0 {
        losses.push(InventorLossCode::PmiLeaderNative.note(format!(
            "{} leader annotations have unresolved text and target fields; they stay native",
            outcome.leaders_native
        )));
    }
    if outcome.frames_native > 0 {
        losses.push(InventorLossCode::PmiFrameNative.note(format!(
            "{} feature control frames store a characteristic code, zone or datum modifiers, or further values outside the established grammar; they stay native",
            outcome.frames_native
        )));
    }
    if outcome.datum_systems_unresolved > 0 {
        losses.push(InventorLossCode::PmiDatumSystemUnresolved.note(format!(
            "{} feature control frames name datums through a datum reference frame or an unresolved datum feature; they transfer without a datum system",
            outcome.datum_systems_unresolved
        )));
    }
    if outcome.thread_diameters_assumed > 0 {
        losses.push(InventorLossCode::PmiThreadDiameterAssumed.note(format!(
            "{} thread hole notes state as their nominal diameter the size of their ISO metric designation, with tolerance form 0; their nominal parameter, tap-drill, class, and tolerance fields are not read",
            outcome.thread_diameters_assumed
        )));
    }
    if outcome.hole_parameters_assumed > 0 {
        losses.push(InventorLossCode::PmiHoleParametersAssumed.note(format!(
            "{} plain hole notes store an earlier unaligned run that also reads as four parameter references; their hole parameters are read as the run that the plain hole flags follow",
            outcome.hole_parameters_assumed
        )));
    }
    let malformed = outcome.malformed.len();
    if malformed > 0 {
        losses.push(InventorLossCode::PmiRecordMalformed.note(format!(
            "{malformed} annotation records are outside the established grammar; their annotations or joins stay native"
        )));
    }
    losses
}

#[cfg(test)]
mod tests;
