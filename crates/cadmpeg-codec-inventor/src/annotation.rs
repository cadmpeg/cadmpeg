// SPDX-License-Identifier: Apache-2.0
//! Part-model annotations, their tolerances, and their targets.
//!
//! A feature label names an annotation owner. A dimension owner names one
//! value record and its geometry intents. A relation joins each intent to a
//! selection item, and a naming selector names that item with a key of the
//! naming table of the segment. The key selects a name record. A generated
//! name record matches the generated-name attributes of the active body, and
//! an edge name record names an edge by its two faces. Where faces of the body
//! share one name, the named edges of the selected boundary give the face. A
//! frame or datum owner takes the faces of the tolerance feature that lists
//! it. A frame owner lists its frame rows, and each row is one tolerance.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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
use cadmpeg_ir::design::parameter::{FitZone, LimitsAndFits};
use cadmpeg_ir::ids::{EdgeId, FaceId, PmiId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::zones::{ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    DatumReference, DimensionModifier, GeometricToleranceKind, PmiAnnotation, PmiDefinition,
    PmiDimension, PmiDimensionKind as DimensionKind, PmiMagnitude, PmiQuantity, PmiTarget,
    PmiValue, Presentation, PresentationForm,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::topology::Unstated;

use crate::design::PmDcParameter;
use crate::feature::{PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily};
use crate::label::PmDcFeatureLabel;
use crate::loss::InventorLossCode;
use crate::pmdc::PmDcReference;
use crate::rse::{RseInventory, SegmentKind};
use crate::units::MM_PER_CM;
use names::{
    edge_name, edge_sketch_name, generated_name, sole, Axis, BodyNames, EntityKind, NameFamily,
    EDGE_NAME, EDGE_SKETCH_NAME, EDGE_SKETCH_NAME_ALT,
};
use records::{
    datum_feature, datum_frame, face_selector, frame_owner, frame_row, geometry_link,
    item_selector, leader_box, leader_owner, leader_text, naming_table, owner, relation,
    relation_intent_offset, tolerance_feature, tolerance_owner, value, Measure, RecessKind, Record,
    RowDatums, Segment, Selected, Selector, Shown, ThreadNote, ToleranceFeature, Value,
    AXIS_SELECTOR, DATUM_FEATURE, DATUM_FRAME, DATUM_OWNER, EDGE_ITEM, EDGE_SELECTOR,
    FACE_RELATION, FACE_SELECTOR, FEATURE_FACE_SELECTOR, FRAME_OWNER, FRAME_ROW, GEOMETRY,
    GEOMETRY_LINK, INTENT, LEADER_BOX, LEADER_OWNER, NAMING_TABLE, PAIR_RELATION, SIZE_RELATION,
    TEXT_TYPE, TOLERANCE_DEVIATION, TOLERANCE_FEATURE, TOLERANCE_SYMMETRIC, WORK_AXIS,
};

const EDGE_SELECTOR_TAIL_LEN: usize = 13;
const AXIS_SELECTOR_TAIL_LEN: usize = 12;
/// The basic minor diameter of an ISO metric internal thread is its major
/// diameter less this many pitches, `5 * sqrt(3) / 8`.
const METRIC_MINOR_PITCHES: f64 = 1.082_531_754_730_548_3;
/// Thread tables state the minor diameter to a thousandth of a millimetre.
const EPS_MINOR_DIAMETER_MM: f64 = 0.000_500_001;

pub(crate) const fn version_supported(version: u8) -> bool {
    matches!(version, 25 | 28)
}

pub(crate) struct Inputs<'a> {
    pub(crate) rse: &'a RseInventory<'a>,
    pub(crate) labels: &'a [PmDcFeatureLabel],
    pub(crate) parameters: &'a [PmDcParameter],
    pub(crate) properties: &'a [PmDcFeatureProperty],
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Label {
    owner: u32,
    name: Option<String>,
    participants: Vec<u32>,
}

#[derive(Debug, Default)]
struct Selections {
    collections: HashMap<u32, Vec<u32>>,
    face_items: HashMap<u32, Vec<u32>>,
    axes: HashMap<u32, Axis>,
}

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
    malformed: Vec<(u32, String)>,
}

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
                Err(error) => {
                    self.malformed.push((
                        record_ordinal,
                        format!("annotation relation is outside the established grammar: {error}"),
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
                Err(error) => {
                    self.malformed.push((
                        record_ordinal,
                        format!(
                            "annotation geometry link is outside the established grammar: {error}"
                        ),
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
                Err(error) => {
                    self.malformed.push((
                        record_ordinal,
                        format!(
                            "annotation face selector is outside the established grammar: {error}"
                        ),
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
                match face_selector(
                    ctx,
                    segment,
                    payload,
                    &[crate::pmdc::class_offsets::FACE_ITEM_TYPE],
                ) {
                    Ok(selector) => self
                        .feature_selectors
                        .entry(selector.source)
                        .or_default()
                        .push(selector),
                    Err(error) => {
                        self.malformed.push((
                            record_ordinal,
                            format!(
                                "tolerance-feature face selector is outside the established grammar: {error}"
                            ),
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
            EDGE_SELECTOR => match item_selector(
                segment,
                payload,
                Selected::Edge,
                &[EDGE_ITEM, WORK_AXIS],
                true,
                "edge selector",
            ) {
                Ok(selector) => self
                    .selectors
                    .entry(selector.item)
                    .or_default()
                    .push(selector),
                Err(error) => {
                    self.malformed.push((
                        record_ordinal,
                        format!(
                            "annotation edge selector is outside the established grammar: {error}"
                        ),
                    ));
                    if let Some(item) = last(EDGE_SELECTOR_TAIL_LEN, &[EDGE_ITEM, WORK_AXIS]) {
                        self.failed_items.insert(item);
                    }
                }
            },
            AXIS_SELECTOR => match item_selector(
                segment,
                payload,
                Selected::AxisFace,
                &[WORK_AXIS],
                false,
                "axis selector",
            ) {
                Ok(selector) => self
                    .selectors
                    .entry(selector.item)
                    .or_default()
                    .push(selector),
                Err(error) => {
                    self.malformed.push((
                        record_ordinal,
                        format!(
                            "annotation axis selector is outside the established grammar: {error}"
                        ),
                    ));
                    if let Some(item) = last(AXIS_SELECTOR_TAIL_LEN, &[WORK_AXIS]) {
                        self.failed_items.insert(item);
                    }
                }
            },
            NAMING_TABLE => match naming_table(payload) {
                Ok(table) => {
                    self.tables.insert(record_ordinal, table);
                }
                Err(error) => self.malformed.push((
                    record_ordinal,
                    format!("annotation naming table is outside the established grammar: {error}"),
                )),
            },
            _ => {}
        }
    }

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

struct Scope<'s, 'a, 'm> {
    segment: &'s Segment<'a>,
    joins: &'s Joins,
    parameters: &'s HashMap<u32, f64>,
    selections: &'s Selections,
    features: &'s HashMap<u32, Option<u32>>,
    tolerance_features: &'s HashMap<u32, Option<ToleranceFeature>>,
    members: &'s HashSet<u32>,
    names: &'s BodyNames<'m>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Malformed {
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) detail: String,
    pub(crate) annotation: Option<PmiId>,
}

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
    thread_decimal_commas_assumed: usize,
}

impl Outcome {
    fn add(slot: &mut usize, amount: usize) -> Result<(), CodecError> {
        *slot = slot
            .checked_add(amount)
            .ok_or_else(|| CodecError::malformed("Inventor annotation count overflows"))?;
        Ok(())
    }

    fn refuse(
        &mut self,
        segment: &Segment<'_>,
        ordinal: u32,
        detail: impl Into<String>,
        annotation: Option<PmiId>,
    ) {
        self.malformed.push(Malformed {
            segment_token: segment.token.clone(),
            record_ordinal: ordinal,
            detail: detail.into(),
            annotation,
        });
    }
}

pub(crate) type Projected = (Vec<LossNote>, Vec<Malformed>, Vec<NeedsParameter>);

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    inputs: &Inputs<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) -> Result<Projected, CodecError> {
    let names = BodyNames::new(ir);
    let mut outcome = Outcome::default();
    let mut annotations = Vec::new();
    for (rse_segment, version, table) in inputs.rse.record_tables(&[SegmentKind::PmDc]) {
        if !version_supported(version) {
            continue;
        }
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
                PmDcFeaturePropertyKind::WorkAxis { origin, span, .. } => {
                    let origin =
                        crate::units::point_mm(&origin.map(cadmpeg_ir::scalar::FiniteReal::get));
                    let span = span.map(cadmpeg_ir::scalar::FiniteReal::get);
                    selections.axes.insert(
                        ordinal,
                        Axis {
                            origin,
                            span: Vector3::from(span),
                        },
                    );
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
        outcome.refuse(segment, *ordinal, detail.as_str(), None);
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
    let mut leaders = Vec::new();
    for label in labels {
        let Some(record) = segment.records.get(&label.owner) else {
            continue;
        };
        if record.type_id == LEADER_OWNER {
            leaders.push((record.payload, label));
            continue;
        }
        if record.type_id == FRAME_OWNER {
            annotations.extend(frame(
                ctx,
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
    let emitted_ids: HashSet<PmiId> = annotations.iter().map(|item| item.id.clone()).collect();
    for (payload, label) in leaders {
        if let Some(annotation) = leader(
            ctx,
            &scope,
            &emitted_ids,
            (payload, label.owner),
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
        MM_PER_CM
    } else {
        1.0
    };
    let nominal = match &value.shown {
        Shown::Nominal => Err(value.nominal_parameter),
        Shown::Recess(recess) => Err(recess.diameter),
        Shown::Thread(thread) => Ok(thread.diameter),
    }
    .or_else(|parameter| {
        scope
            .parameters
            .get(&parameter)
            .map(|model_value| model_value * scale)
            .ok_or(parameter)
    });
    let nominal = match nominal {
        Ok(nominal) => nominal,
        Err(parameter) => {
            outcome.needs_parameter.push(NeedsParameter {
                segment_token: segment.token.clone(),
                parameter,
                annotation: annotation_id(segment, owner_ordinal)?,
            });
            return Ok(None);
        }
    };
    let nominal = PmiValue::new(nominal, quantity);
    let Tolerance {
        mut stated,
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
        Outcome::add(&mut outcome.tolerance_unresolved, 1)?;
    }
    let targets = targets(scope, &owner.intents, outcome)?;
    Outcome::add(&mut outcome.dimensions, 1)?;
    if value.hole_parameters_assumed {
        Outcome::add(&mut outcome.hole_parameters_assumed, 1)?;
    }
    let assumed_thread =
        |thread: &ThreadNote| !thread_verified(scope, value.nominal_parameter, thread);
    if matches!(&value.shown, Shown::Thread(thread) if assumed_thread(thread)) {
        Outcome::add(&mut outcome.thread_diameters_assumed, 1)?;
    }
    if matches!(&value.shown, Shown::Thread(thread) if thread.decimal_comma_assumed) {
        Outcome::add(&mut outcome.thread_decimal_commas_assumed, 1)?;
    }
    let mut annotation = PmiAnnotation::new(
        annotation_id(segment, owner_ordinal)?,
        targets.into_iter().map(Into::into).collect(),
        PmiDefinition::Dimension(definition),
    );
    annotation.name = name.map(str::to_owned);
    annotation.native_options = note_options(scope, &value);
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

/// The facts of a hole note beside the diameter that it shows. A fact whose
/// parameter has no model value is absent.
fn note_options(scope: &Scope<'_, '_, '_>, value: &Value) -> NativeOptions {
    let bore = (
        cadmpeg_ir::codec_name!("inventor:hole_diameter"),
        value.nominal_parameter,
        PmiQuantity::Length,
    );
    let (measures, texts) = match &value.shown {
        Shown::Nominal => (Vec::new(), Vec::new()),
        Shown::Recess(recess) => {
            let (name, quantity) = match recess.kind {
                RecessKind::Counterbore => (
                    cadmpeg_ir::codec_name!("inventor:counterbore_depth"),
                    PmiQuantity::Length,
                ),
                RecessKind::Countersink => (
                    cadmpeg_ir::codec_name!("inventor:countersink_angle"),
                    PmiQuantity::Angle,
                ),
            };
            (vec![bore, (name, recess.extent, quantity)], Vec::new())
        }
        Shown::Thread(thread) => (
            vec![
                bore,
                (
                    cadmpeg_ir::codec_name!("inventor:hole_depth"),
                    thread.hole_depth,
                    PmiQuantity::Length,
                ),
                (
                    cadmpeg_ir::codec_name!("inventor:thread_depth"),
                    thread.thread_depth,
                    PmiQuantity::Length,
                ),
            ],
            vec![
                (
                    cadmpeg_ir::codec_name!("inventor:thread_designation"),
                    &thread.designation,
                ),
                (
                    cadmpeg_ir::codec_name!("inventor:thread_class"),
                    &thread.class,
                ),
                (
                    cadmpeg_ir::codec_name!("inventor:tap_drill"),
                    &thread.tap_drill,
                ),
            ],
        ),
    };
    let measures = measures
        .into_iter()
        .filter_map(|(name, parameter, quantity)| {
            let scale = if quantity == PmiQuantity::Length {
                MM_PER_CM
            } else {
                1.0
            };
            let value = PmiValue::new(scope.parameters.get(&parameter)? * scale, quantity)?;
            Some((name, NativeOption::measured(value)))
        });
    let texts = texts
        .into_iter()
        .map(|(name, text)| (name, NativeOption::text(text.as_str())));
    measures.chain(texts).collect()
}

/// Whether the bore of the note is the basic minor diameter of its
/// designation, so that the note states the thread that its hole holds.
fn thread_verified(scope: &Scope<'_, '_, '_>, bore: u32, thread: &ThreadNote) -> bool {
    let minor = thread.diameter - METRIC_MINOR_PITCHES * thread.pitch;
    thread.untoleranced
        && scope
            .parameters
            .get(&bore)
            .is_some_and(|bore| (bore * MM_PER_CM - minor).abs() <= EPS_MINOR_DIAMETER_MM)
}

fn annotation_id(segment: &Segment<'_>, owner: u32) -> Result<PmiId, CodecError> {
    row_id(segment, &owner.to_string())
}

fn row_id(segment: &Segment<'_>, key: &str) -> Result<PmiId, CodecError> {
    PmiId::try_from(format!("inventor:annotation:pmi#{}-{key}", segment.token))
        .map_err(|_| CodecError::malformed("invalid Inventor annotation identity"))
}

fn targets(
    scope: &Scope<'_, '_, '_>,
    intents: &[u32],
    outcome: &mut Outcome,
) -> Result<Vec<PmiTarget>, CodecError> {
    let mut targets = Vec::new();
    for intent in intents {
        let failed = scope.joins.failed_intents.contains(intent);
        let resolved = intent_targets(scope, *intent);
        if failed || resolved.is_empty() {
            Outcome::add(&mut outcome.unresolved_targets, 1)?;
        }
        for target in resolved {
            match target {
                Some(target) if !targets.contains(&target) => targets.push(target),
                Some(_) => {}
                None => Outcome::add(&mut outcome.unresolved_targets, 1)?,
            }
        }
    }
    Ok(targets)
}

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
    let face = match &selector.selected {
        Selected::Face { boundary } => selected_face(scope, table, selector.key, boundary)?,
        Selected::AxisFace => {
            let face = sole(named(scope, table, selector.key, EntityKind::Face))?;
            let axis = scope.selections.axes.get(&selector.item)?;
            scope.names.coaxial(face, axis).then_some(face)?
        }
        Selected::Edge => {
            let ordinal = *table.get(&selector.key)?;
            let record = scope.segment.records.get(&ordinal)?;
            let edge =
                if record.type_id == EDGE_SKETCH_NAME || record.type_id == EDGE_SKETCH_NAME_ALT {
                    let name = edge_sketch_name(record.payload).ok()?;
                    sole(scope.names.matches(&name.generated(), EntityKind::Edge))?
                } else {
                    sole(edges_between(scope, table, selector.key)?)?
                };
            return Some(PmiTarget::Edge {
                edge: EdgeId::mint(edge).ok()?,
            });
        }
    };
    Some(PmiTarget::Face {
        face: FaceId::mint(face).ok()?,
    })
}

/// The face that carries the name of `key`. Pieces of a split face carry one
/// name; the selected piece is the one that every named edge of `boundary`
/// with an edge in the body bounds.
fn selected_face<'m>(
    scope: &Scope<'_, '_, 'm>,
    table: &HashMap<u32, u32>,
    key: u32,
    boundary: &[u32],
) -> Option<&'m str> {
    let faces = named(scope, table, key, EntityKind::Face);
    if faces.len() < 2 {
        return sole(faces);
    }
    let bounds: Vec<_> = boundary
        .iter()
        .filter_map(|entity| edges_between(scope, table, *entity))
        .filter(|edges| !edges.is_empty())
        .collect();
    if bounds.is_empty() {
        return None;
    }
    sole(
        faces
            .into_iter()
            .filter(|face| bounds.iter().all(|edges| scope.names.bounds(face, edges))),
    )
}

/// The edges between a face of the first and a face of the second face name
/// of the edge name record of `key`.
fn edges_between<'m>(
    scope: &Scope<'_, '_, 'm>,
    table: &HashMap<u32, u32>,
    key: u32,
) -> Option<HashSet<&'m str>> {
    let payload = scope.segment.record(*table.get(&key)?, EDGE_NAME)?;
    let [first, second] = edge_name(payload)
        .ok()??
        .map(|face| named(scope, table, face, EntityKind::Face));
    Some(scope.names.shared_edges(&first, &second))
}

fn named<'m>(
    scope: &Scope<'_, '_, 'm>,
    table: &HashMap<u32, u32>,
    key: u32,
    kind: EntityKind,
) -> Vec<&'m str> {
    let name = table
        .get(&key)
        .and_then(|ordinal| scope.segment.records.get(ordinal))
        .and_then(|record| generated_name(NameFamily::of(record.type_id)?, record.payload).ok());
    name.map_or_else(Vec::new, |name| scope.names.matches(&name, kind))
}

fn owner_targets(
    scope: &Scope<'_, '_, '_>,
    owner: u32,
    intents: &[u32],
    outcome: &mut Outcome,
) -> Result<Vec<PmiTarget>, CodecError> {
    let mut intent_outcome = Outcome::default();
    let found = targets(scope, intents, &mut intent_outcome)?;
    if found.is_empty() {
        match scope.features.get(&owner) {
            Some(Some(feature)) => return feature_faces(scope, *feature, None, outcome),
            Some(None) => Outcome::add(&mut outcome.unresolved_targets, 1)?,
            None => {}
        }
    }
    Outcome::add(
        &mut outcome.unresolved_targets,
        intent_outcome.unresolved_targets,
    )?;
    Ok(found)
}

fn feature_faces(
    scope: &Scope<'_, '_, '_>,
    feature: u32,
    parent: Option<u32>,
    outcome: &mut Outcome,
) -> Result<Vec<PmiTarget>, CodecError> {
    let Some(parsed) = scope.tolerance_features.get(&feature) else {
        outcome.refuse(
            scope.segment,
            parent.unwrap_or(feature),
            "tolerance feature lists a member that is no tolerance feature",
            None,
        );
        return Ok(Vec::new());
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
        return Ok(Vec::new());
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
                        None => Outcome::add(&mut outcome.unresolved_targets, 1)?,
                    }
                }
            }
            None => Outcome::add(&mut outcome.unresolved_targets, 1)?,
        }
    }
    if parent.is_none() {
        for member in &parsed.members {
            for face in feature_faces(scope, *member, Some(feature), outcome)? {
                if novel(&face) {
                    faces.push(face);
                }
            }
        }
    }
    Ok(faces)
}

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

struct Tolerance {
    stated: Option<DimensionTolerance>,
    resolved: bool,
    kept: Option<(FiniteReal, FiniteReal)>,
}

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
        stated: tolerance.flatten(),
        kept,
    }
}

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
    Some(LimitsAndFits::new(
        cadmpeg_core::text::NonBlankString::new(letters.to_ascii_uppercase())?,
        zone,
        cadmpeg_core::text::NonBlankString::new(grade)?,
    ))
}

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
        let targets = owner_targets(scope, owner, intent.as_slice(), outcome)?;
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

fn characteristic(code: u32) -> Option<GeometricToleranceKind> {
    Some(match code {
        1 => GeometricToleranceKind::Straightness,
        2 => GeometricToleranceKind::Flatness,
        3 => GeometricToleranceKind::Roundness,
        5 => GeometricToleranceKind::SurfaceProfile,
        6 => GeometricToleranceKind::Angularity,
        7 => GeometricToleranceKind::Perpendicularity,
        8 => GeometricToleranceKind::Parallelism,
        9 => GeometricToleranceKind::Position,
        10 => GeometricToleranceKind::Concentricity,
        11 => GeometricToleranceKind::CircularRunout,
        12 => GeometricToleranceKind::Symmetry,
        13 => GeometricToleranceKind::TotalRunout,
        _ => return None,
    })
}

const ZONE_SHAPE_CYLINDRICAL: u32 = 23;
const ZONE_SHAPE_SPHERICAL: u32 = 42;
const MATERIAL_LMC: u32 = 15;
const MATERIAL_MMC: u32 = 16;
const ZONE_FLAG_STATISTICAL: u32 = 4;
const ZONE_FLAG_PROJECTED: u32 = 8;
const ZONE_FLAG_ALL_OVER: u32 = 32;
const DATUM_FRAME_MATERIAL_NONE: u32 = 1;
const DATUM_FRAME_MATERIAL_MMC: u32 = 2;

struct Zone {
    zones: Vec<ToleranceZone>,
    modifiers: Vec<ToleranceModifier>,
    all_over: bool,
}

fn decode_zone_modifiers(
    zone_modifiers: [u32; 3],
    second_value: Option<f64>,
    third_value: Option<f64>,
) -> Option<Zone> {
    if third_value.is_some_and(|value| value != 0.0) {
        return None;
    }
    let zones = match zone_modifiers[0] {
        0 => Vec::new(),
        ZONE_SHAPE_CYLINDRICAL => {
            vec![ToleranceZone::new(ToleranceZoneForm::CylindricalOrCircular)]
        }
        ZONE_SHAPE_SPHERICAL => vec![ToleranceZone::new(ToleranceZoneForm::Spherical)],
        _ => return None,
    };
    let mut modifiers = Vec::new();
    match zone_modifiers[1] {
        0 => {}
        MATERIAL_LMC => modifiers.push(ToleranceModifier::LeastMaterialRequirement),
        MATERIAL_MMC => modifiers.push(ToleranceModifier::MaximumMaterialRequirement),
        _ => return None,
    }
    match zone_modifiers[2] {
        0 | ZONE_FLAG_ALL_OVER => {
            if second_value.is_some_and(|value| value != 0.0) {
                return None;
            }
        }
        ZONE_FLAG_STATISTICAL => {
            if second_value.is_some_and(|value| value != 0.0) {
                return None;
            }
            modifiers.push(ToleranceModifier::StatisticalTolerance);
        }
        ZONE_FLAG_PROJECTED => {
            if let Some(value) = second_value {
                let length = PositiveLength::new(value * MM_PER_CM)?;
                modifiers.push(ToleranceModifier::ProjectedZone {
                    length: Some(length),
                });
            }
        }
        _ => return None,
    }
    Some(Zone {
        zones,
        modifiers,
        all_over: zone_modifiers[2] == ZONE_FLAG_ALL_OVER,
    })
}

fn v25_datum_modifier(code: u32) -> Option<Vec<DatumModifier>> {
    match code {
        0 => Some(Vec::new()),
        MATERIAL_LMC => Some(vec![DatumModifier::LeastMaterialRequirement]),
        MATERIAL_MMC => Some(vec![DatumModifier::MaximumMaterialRequirement]),
        _ => None,
    }
}

fn v28_datum_modifier(code: u32) -> Option<Vec<DatumModifier>> {
    match code {
        DATUM_FRAME_MATERIAL_NONE => Some(Vec::new()),
        DATUM_FRAME_MATERIAL_MMC => Some(vec![DatumModifier::MaximumMaterialRequirement]),
        _ => None,
    }
}

fn datum_references(
    ctx: &DecodeContext<'_>,
    scope: &Scope<'_, '_, '_>,
    datum_ids: &HashMap<u32, PmiId>,
    row: &records::FrameRow,
) -> Option<Vec<DatumReference>> {
    if let Some(frame_ord) = row.frame_reference {
        let payload = scope.segment.record(frame_ord, DATUM_FRAME)?;
        let slots = datum_frame(ctx, scope.segment, payload).ok()?;
        return slots
            .into_iter()
            .zip(1_u32..)
            .map(|((datum, material_code), precedence)| {
                let modifiers = v28_datum_modifier(material_code)?;
                Some(DatumReference {
                    modifiers,
                    ..DatumReference::new(
                        datum_ids.get(&datum)?.clone(),
                        std::num::NonZeroU32::new(precedence)?,
                    )
                })
            })
            .collect();
    }
    let RowDatums::Compartments(compartments) = &row.datums else {
        return None;
    };
    let mut references = Vec::new();
    for ((first, second), precedence) in compartments.iter().zip(1_u32..) {
        for slot in std::iter::once(first).chain(second) {
            references.push(DatumReference {
                modifiers: v25_datum_modifier(slot.material)?,
                ..DatumReference::new(
                    datum_ids.get(&slot.datum)?.clone(),
                    std::num::NonZeroU32::new(precedence)?,
                )
            });
        }
    }
    Some(references)
}

/// Whether the row states its datums in the way of its version, with
/// established material conditions.
fn datums_supported(row: &records::FrameRow) -> bool {
    let RowDatums::Compartments(compartments) = &row.datums else {
        return false;
    };
    if row.frame_reference.is_some() {
        return compartments.is_empty();
    }
    compartments
        .iter()
        .flat_map(|(first, second)| std::iter::once(first).chain(second))
        .all(|slot| v25_datum_modifier(slot.material).is_some())
}

fn frame(
    ctx: &DecodeContext<'_>,
    scope: &Scope<'_, '_, '_>,
    datum_ids: &HashMap<u32, PmiId>,
    (payload, owner_ordinal): (View<'_>, u32),
    name: Option<&str>,
    outcome: &mut Outcome,
) -> Result<Vec<PmiAnnotation>, CodecError> {
    let segment = scope.segment;
    let Ok(owner) = frame_owner(segment, payload) else {
        outcome.refuse(
            segment,
            owner_ordinal,
            "frame owner is outside the established grammar",
            Some(annotation_id(segment, owner_ordinal)?),
        );
        return Ok(Vec::new());
    };
    let rows = owner
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let key = if index == 0 {
                owner_ordinal.to_string()
            } else {
                format!("{owner_ordinal}-{row}")
            };
            read_row(ctx, scope, datum_ids, *row, &key, outcome)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut kept_rows = Vec::new();
    for row in rows.into_iter().flatten() {
        let attached = owner.intent.is_some() || scope.features.contains_key(&owner_ordinal);
        if row.all_over && attached {
            Outcome::add(&mut outcome.frames_native, 1)?;
        } else {
            kept_rows.push(row);
        }
    }
    let mut attached: Option<Vec<PmiTarget>> = None;
    let mut annotations = Vec::new();
    for row in kept_rows {
        let targets = if row.all_over {
            body_targets(scope, outcome)?
        } else {
            match &attached {
                Some(targets) => targets.clone(),
                None => {
                    let resolved =
                        owner_targets(scope, owner_ordinal, owner.intent.as_slice(), outcome)?;
                    attached.insert(resolved).clone()
                }
            }
        };
        let mut tolerance = row.tolerance;
        tolerance.name = name.map(str::to_owned);
        tolerance.targets = targets.into_iter().map(Into::into).collect();
        Outcome::add(
            &mut outcome.datum_systems_unresolved,
            usize::from(tolerance.unstated.is_some()),
        )?;
        Outcome::add(&mut outcome.frames, 1)?;
        annotations.extend(row.datum_system);
        annotations.push(tolerance);
    }
    Ok(annotations)
}

fn body_targets(
    scope: &Scope<'_, '_, '_>,
    outcome: &mut Outcome,
) -> Result<Vec<PmiTarget>, CodecError> {
    Outcome::add(
        &mut outcome.unresolved_targets,
        usize::from(scope.names.bodies.is_empty()),
    )?;
    Ok(scope
        .names
        .bodies
        .iter()
        .map(|body| PmiTarget::Body {
            body: (*body).clone(),
        })
        .collect())
}

struct RowTolerance {
    all_over: bool,
    datum_system: Option<PmiAnnotation>,
    /// The tolerance, without its name and targets.
    tolerance: PmiAnnotation,
}

/// One row of a frame, or `None` with its refusal in `outcome`.
fn read_row(
    ctx: &DecodeContext<'_>,
    scope: &Scope<'_, '_, '_>,
    datum_ids: &HashMap<u32, PmiId>,
    row_ordinal: u32,
    key: &str,
    outcome: &mut Outcome,
) -> Result<Option<RowTolerance>, CodecError> {
    let segment = scope.segment;
    let id = row_id(segment, key)?;
    let row = segment
        .record(row_ordinal, FRAME_ROW)
        .and_then(|payload| frame_row(segment, payload).ok());
    let Some(row) = row else {
        outcome.refuse(
            segment,
            row_ordinal,
            "frame row is outside the established grammar",
            Some(id),
        );
        return Ok(None);
    };
    let system_id = row_id(segment, &format!("{key}-datums"))?;
    let kind = characteristic(row.characteristic);
    let magnitude = scope.parameters.get(&row.magnitude).map(|value| {
        PmiValue::new(value * MM_PER_CM, PmiQuantity::Length).and_then(PmiMagnitude::new)
    });
    let second_value = scope.parameters.get(&row.secondary[0]).copied();
    let third_value = scope.parameters.get(&row.secondary[1]).copied();
    let zone = decode_zone_modifiers(row.zone_modifiers, second_value, third_value)
        .filter(|zone| !zone.all_over || kind == Some(GeometricToleranceKind::SurfaceProfile));
    let native = kind.is_none()
        || !datums_supported(&row)
        || zone.is_none()
        || matches!(magnitude, Some(None));
    let missing = std::iter::once(row.magnitude)
        .chain(row.secondary.iter().copied())
        .filter(|parameter| !scope.parameters.contains_key(parameter))
        .collect::<Vec<_>>();
    let references = datum_references(ctx, scope, datum_ids, &row);
    let (false, true, Some(kind), Some(Some(magnitude)), Some(zone)) =
        (native, missing.is_empty(), kind, magnitude, zone)
    else {
        if native {
            Outcome::add(&mut outcome.frames_native, 1)?;
        } else {
            let mut dropped = vec![id];
            if references.is_some_and(|references| !references.is_empty()) {
                dropped.push(system_id);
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
        return Ok(None);
    };
    let unstated = references.is_none().then_some(Unstated::Members);
    let datum_system = references
        .filter(|references| !references.is_empty())
        .map(|references| {
            PmiAnnotation::new(
                system_id,
                Vec::new(),
                PmiDefinition::DatumSystem { references },
            )
        });
    let mut tolerance = PmiAnnotation::new(
        id,
        Vec::new(),
        PmiDefinition::GeometricTolerance {
            tolerance: kind,
            magnitude: Some(magnitude),
            defined_unit: None,
            defined_area_unit: None,
            defined_area_second_unit: None,
            datum_system: datum_system.as_ref().map(|system| system.id.clone()),
            modifiers: zone.modifiers,
            displacement: None,
            maximum_upper: None,
            composite_of: None,
            zones: zone.zones,
        },
    );
    tolerance.unstated = unstated;
    Ok(Some(RowTolerance {
        all_over: zone.all_over,
        datum_system,
        tolerance,
    }))
}

fn leader(
    ctx: &DecodeContext<'_>,
    scope: &Scope<'_, '_, '_>,
    emitted_ids: &HashSet<PmiId>,
    (payload, owner_ordinal): (View<'_>, u32),
    name: Option<&str>,
    outcome: &mut Outcome,
) -> Result<Option<PmiAnnotation>, CodecError> {
    let segment = scope.segment;
    let parsed = (|| -> Option<(records::LeaderOwner, String)> {
        let owner = leader_owner(segment, payload).ok()?;
        let box_payload = segment.record(owner.leader_box, LEADER_BOX)?;
        let text_ordinal = leader_box(segment, box_payload).ok()?;
        let text_payload = segment.record(text_ordinal, TEXT_TYPE)?;
        let raw_text = leader_text(ctx, segment, text_payload).ok()?;
        let text = raw_text.replace("\r\n", "\n").replace('\r', "\n");
        (!text.trim().is_empty()).then_some((owner, text))
    })();
    let Some((owner, text)) = parsed else {
        Outcome::add(&mut outcome.leaders_native, 1)?;
        return Ok(None);
    };
    let mut semantics = Vec::new();
    if let Some(attached) = owner.attached {
        let id = annotation_id(segment, attached)?;
        if emitted_ids.contains(&id) {
            semantics.push(id);
        }
    }
    let resolved_targets = if let Some(intent) = owner.intent.filter(|intent| {
        scope.joins.items.contains_key(intent) || scope.joins.failed_intents.contains(intent)
    }) {
        owner_targets(scope, owner_ordinal, &[intent], outcome)?
    } else if let Some(Some(feature)) = scope.features.get(&owner_ordinal) {
        feature_faces(scope, *feature, None, outcome)?
    } else {
        Vec::new()
    };
    let mut presentation = Presentation::new(Some(text), None, semantics);
    presentation.form = Some(PresentationForm::Leader { path: Vec::new() });
    let mut annotation = PmiAnnotation::new(
        annotation_id(segment, owner_ordinal)?,
        resolved_targets.into_iter().map(Into::into).collect(),
        PmiDefinition::Presentation(presentation),
    );
    annotation.name = name.map(str::to_owned);
    Ok(Some(annotation))
}

fn losses(outcome: &Outcome) -> Vec<LossNote> {
    let mut losses = Vec::new();
    losses.extend(InventorLossCode::PmiTargetUnresolved.counted(outcome.unresolved_targets, |count| format!("{count} annotation selection items name no unique active-body face or edge; their annotations carry no target for them")));
    losses.extend(InventorLossCode::PmiToleranceUnresolved.counted(outcome.tolerance_unresolved, |count| format!("{count} dimensions store a tolerance outside the established forms or values; they transfer without a tolerance")));
    losses.extend(
        InventorLossCode::PmiLeaderNative.counted(outcome.leaders_native, |count| {
            format!("{count} leader annotations have unresolved text and target fields; they stay native")
        }),
    );
    losses.extend(InventorLossCode::PmiFrameNative.counted(outcome.frames_native, |count| format!("{count} feature control frames store a characteristic code, zone or datum modifiers, or further values outside the established grammar; they stay native")));
    losses.extend(InventorLossCode::PmiDatumSystemUnresolved.counted(outcome.datum_systems_unresolved, |count| format!("{count} feature control frames name datums through a datum reference frame or an unresolved datum feature; they transfer without a datum system")));
    losses.extend(InventorLossCode::PmiThreadDiameterAssumed.counted(outcome.thread_diameters_assumed, |count| format!("{count} thread hole notes state as their nominal diameter the size of their ISO metric designation, with tolerance form 0; the hole diameter is not the minor diameter of that designation, or a tolerance field is not zero")));
    losses.extend(InventorLossCode::PmiThreadDecimalCommaAssumed.counted(outcome.thread_decimal_commas_assumed, |count| format!("{count} thread hole note(s) contained a comma followed by three digits; assumed decimal comma rather than thousands grouping")));
    losses.extend(InventorLossCode::PmiHoleParametersAssumed.counted(outcome.hole_parameters_assumed, |count| format!("{count} plain hole notes store an earlier unaligned run that also reads as four parameter references; their hole parameters are read as the run that the plain hole flags follow")));
    let malformed = outcome.malformed.len();
    losses.extend(InventorLossCode::PmiRecordMalformed.counted(malformed, |malformed| format!(
            "{malformed} annotation records are outside the established grammar; their annotations or joins stay native"
        )));
    losses
}

#[cfg(test)]
mod tests;
