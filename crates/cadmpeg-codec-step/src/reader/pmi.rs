// SPDX-License-Identifier: Apache-2.0
//! STEP semantic product-manufacturing information.

use crate::ids::kind;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::num::NonZeroU32;

use super::claims::Claims;
use super::reference::{first_matching, references};
use super::{named_parameter, record_values, RecordExt, ValueExt};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{FitDeviations, Tolerance};
use cadmpeg_ir::design::parameter::{FitZone, LimitsAndFits};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{PmiId, ProductDefinitionId};
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::stated::StatedTolerance;
use cadmpeg_ir::pmi::{
    DatumReference, DimensionModifier, GeometricToleranceKind, Movable, PmiAnnotation,
    PmiDefinition, PmiDimension, PmiDimensionKind, PmiQuantity, PmiTarget, PmiValue,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::unknown::part::Cause;

use crate::ids;
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};
use crate::pmi_words;

use super::decode_text;
use super::geometry::GeometryData;
use super::StageOutcome;

mod annotations;
mod aspects;
pub(super) mod counts;
mod datum_references;
mod datum_targets;
pub(crate) mod dimensions;
mod frames;
mod general_tolerance;
mod notes;
mod presentations;
mod qualifications;
mod zones;

use annotations::{AnnotationDraft, Annotations};
use aspects::unresolved;
pub(super) use aspects::Aspects;
use dimensions::Sides;
pub(super) use frames::place_on_drawings;
pub(super) use presentations::settle_strokes;
pub(super) use presentations::{drawn_item, is_callout_name, occurrence_item, Outcome};

struct MeasureContext<'a> {
    length_scale: f64,
    angle_scale: f64,
    losses: &'a mut Vec<LossNote>,
    measured: BTreeMap<u64, Option<PmiValue>>,
}

fn collect_pmi_references(
    values: &[Value],
    ctx: &DecodeContext<'_>,
) -> Result<Vec<u64>, CodecError> {
    let mut ids = Vec::new();
    for value in values {
        for id in references(value, ctx) {
            let id = id?;
            ids.push(id);
        }
    }
    Ok(ids)
}

pub(super) fn decode(
    exchange: &Exchange,
    geometry: &GeometryData,
    products: &BTreeMap<u64, ProductDefinitionId>,
    prototypes: &BTreeMap<u64, ProductDefinitionId>,
    aspects: &mut Aspects<'_>,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
) -> Result<StageOutcome<Outcome>, CodecError> {
    let notes = notes::properties(exchange);
    let has_general_tolerance = general_tolerance::has_properties(exchange);
    if notes.is_empty()
        && !has_general_tolerance
        && !exchange.has_entity_matching(is_pmi_entity_name)
    {
        return Ok(StageOutcome {
            value: Outcome::default(),
            claims: Claims::default(),
            losses: Vec::new(),
            notes: Vec::new(),
        });
    }
    let mut typed = HashSet::new();
    let mut losses = Vec::new();
    let mut annotations = Annotations::default();
    let decoded_general = general_tolerance::Reader {
        exchange,
        geometry,
        by_shape: products,
        by_definition: prototypes,
        typed: &mut typed,
        losses: &mut losses,
    }
    .read(ir, ctx)?;
    let mut parameters =
        datum_targets::parameters(exchange, geometry, &mut typed, &mut losses, ctx)?;
    let characteristic_values =
        characteristic_values(exchange, geometry, &mut typed, &mut losses, ctx)?;
    for (id, record) in exchange.entities("DATUM") {
        let identification = datum_identification_parameter(record)
            .and_then(|value| {
                decode_text(
                    exchange,
                    value,
                    &mut losses,
                    id,
                    "datum identification",
                    StepLossCode::MetadataStringInvalid,
                )
            })
            .and_then(NonBlankString::new);
        annotations.push(
            ir,
            id,
            AnnotationDraft {
                name: shape_aspect_parameter(record, 0).and_then(|value| {
                    decode_text(
                        exchange,
                        value,
                        &mut losses,
                        id,
                        "datum name",
                        StepLossCode::MetadataStringInvalid,
                    )
                }),
                targets: aspects.members_of_datum(id, ctx)?,
                visible: None,
                definition: PmiDefinition::Datum { identification },
            },
        );
        typed.insert(id);
    }

    for id in exchange.matching_entity_ids(is_datum_target_name) {
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        let parameters = parameters.entry(id).or_default();
        let form = shape_aspect_parameter(record, 1)
            .and_then(|value| {
                decode_text(
                    exchange,
                    value,
                    &mut losses,
                    id,
                    "datum target form",
                    StepLossCode::MetadataStringInvalid,
                )
            })
            .and_then(|value| parameters.form(&value));
        parameters.charge_unplaced(id, &mut losses);
        let identification = datum_target_identification_parameter(record)
            .and_then(|value| {
                decode_text(
                    exchange,
                    value,
                    &mut losses,
                    id,
                    "datum target identification",
                    StepLossCode::MetadataStringInvalid,
                )
            })
            .and_then(NonBlankString::new);
        let datum = aspects
            .datum_of_target(id)
            .filter(|datum| annotations.get(*datum).is_some());
        let region = aspects.region(id);
        let targets = aspects.target_feature(id, ctx)?;
        annotations.push(
            ir,
            id,
            AnnotationDraft {
                name: shape_aspect_parameter(record, 0).and_then(|value| {
                    decode_text(
                        exchange,
                        value,
                        &mut losses,
                        id,
                        "datum target name",
                        StepLossCode::MetadataStringInvalid,
                    )
                }),
                targets,
                visible: None,
                definition: PmiDefinition::DatumTarget {
                    form,
                    identification,
                    datum: datum.map(pmi_id),
                    placement: None,
                    movable: parameters.movable.then(Movable::default),
                    basis: region,
                },
            },
        );
        typed.insert(id);
    }

    datum_targets::state_coordinates(
        parameters,
        products,
        ir,
        &annotations,
        exchange,
        &mut typed,
        &mut losses,
    );

    for (id, record) in exchange.entities("DATUM_SYSTEM") {
        let constituents = record
            .parameters()
            .iter()
            .rev()
            .find_map(ValueExt::list)
            .unwrap_or_default();
        let mut datum_records = HashSet::new();
        let mut measurements = measure_context(geometry, id, &mut losses);
        let mut datum_references = Vec::new();
        let mut incomplete = None;
        for (index, constituent) in constituents.iter().enumerate() {
            let Some(precedence) = u32::try_from(index + 1).ok().and_then(NonZeroU32::new) else {
                continue;
            };
            match datum_references_for_compartment(
                constituent,
                precedence,
                exchange,
                &annotations,
                &mut datum_records,
                &mut measurements,
                ctx,
            )? {
                Ok(references) => datum_references.extend(references),
                Err(why) => {
                    incomplete.get_or_insert(why);
                }
            }
        }
        if let Some(why) = incomplete {
            exchange.lost().give_up(
                id,
                Cause::Undecoded,
                format!("DATUM_SYSTEM #{id} omitted: {why}"),
            );
            continue;
        }
        annotations.push(
            ir,
            id,
            AnnotationDraft {
                name: shape_aspect_parameter(record, 0).and_then(|value| {
                    decode_text(
                        exchange,
                        value,
                        &mut losses,
                        id,
                        "datum system name",
                        StepLossCode::MetadataStringInvalid,
                    )
                }),
                targets: Vec::new(),
                visible: None,
                definition: PmiDefinition::DatumSystem {
                    references: datum_references,
                },
            },
        );
        typed.insert(id);
        typed.extend(datum_records);
    }

    let qualifications = qualifications::by_measure(exchange);
    let statements = dimensions::StatementReader {
        exchange,
        geometry,
        qualifications: &qualifications,
        typed: &mut typed,
        losses: &mut losses,
    }
    .read();
    for id in exchange.matching_entity_ids(is_dimension_name) {
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        let Some((dimension_name, mut kind)) = dimension_descriptor(record) else {
            continue;
        };
        let mut name = None;
        for value in record
            .partials
            .iter()
            .flat_map(|partial| &partial.parameters)
        {
            if let Some(text) = decode_text(
                exchange,
                value,
                &mut losses,
                id,
                "dimension name",
                StepLossCode::MetadataStringInvalid,
            ) {
                name = Some(text);
                break;
            }
        }
        let mut name_is_kind = false;
        if matches!(kind, PmiDimensionKind::Size) {
            let category = if dimension_name.starts_with("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE") {
                let mut category = None;
                for value in record
                    .partials
                    .iter()
                    .find(|partial| partial.name == dimension_name)
                    .into_iter()
                    .flat_map(|partial| partial.parameters.iter().rev())
                {
                    if let Some(text) = decode_text(
                        exchange,
                        value,
                        &mut losses,
                        id,
                        "dimension category",
                        StepLossCode::MetadataStringInvalid,
                    ) {
                        category = Some(text);
                        break;
                    }
                }
                category
            } else {
                None
            };
            let named = category.as_deref().or(name.as_deref());
            if let Some(named) = named.and_then(dimensions::named_size) {
                kind = named;
                name_is_kind = category.is_none();
            }
        }
        let values = characteristic_values.get(&id);
        let limits = values.and_then(|values| values.limits);
        let dimension =
            |kind: &PmiDimensionKind, limits: Option<(PmiValue, PmiValue)>, omit_nominal: bool| {
                admit_dimension(
                    kind,
                    if omit_nominal {
                        None
                    } else {
                        values.and_then(|values| values.nominal)
                    },
                    limits,
                    values.map_or(&[][..], |values| values.modifiers.as_slice()),
                )
            };
        let Some(entity_kind) =
            pmi_words::native(&dimension_name.to_ascii_lowercase()).map(PmiDimensionKind::Native)
        else {
            continue;
        };
        let replaceable = !matches!(
            kind,
            PmiDimensionKind::AngularSize
                | PmiDimensionKind::AngularLocation
                | PmiDimensionKind::Native(_)
        );
        let attempts = [
            (&kind, limits, false, false, false),
            (&entity_kind, limits, true, false, false),
            (&kind, None, false, true, false),
            (&entity_kind, None, true, true, false),
            (&kind, limits, false, false, true),
            (&kind, None, false, true, true),
        ];
        let mut first_error = None;
        let mut definition = None;
        for (attempt_kind, attempt_limits, replaces_kind, omits_limits, omits_nominal) in attempts {
            if (replaces_kind && !replaceable)
                || (omits_limits && limits.is_none())
                || (omits_nominal && values.and_then(|values| values.nominal).is_none())
            {
                continue;
            }
            match dimension(attempt_kind, attempt_limits, omits_nominal) {
                Ok(built) => {
                    let error = first_error.take().unwrap_or_default();
                    if replaces_kind {
                        losses.push(StepLossCode::PmiDimensionKindQuantityMismatch.note(format!(
                            "dimension #{id}: {error}; the dimension keeps the kind {} in place of {kind:?}",
                            dimension_name.to_ascii_lowercase()
                        )));
                    }
                    if omits_nominal {
                        losses.push(StepLossCode::PmiDimensionKindQuantityMismatch.note(format!(
                            "dimension #{id}: {error}; the dimension keeps {kind:?} and no nominal"
                        )));
                    }
                    if omits_limits {
                        losses.push(StepLossCode::DimensionalLimitsOmitted.note(format!(
                            "dimension #{id}: {error}; the dimension keeps no limits"
                        )));
                    }
                    definition = Some(built);
                    break;
                }
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        let Some(AdmittedDimension {
            dimension: mut definition,
            native_options,
            source_settings,
        }) = definition
        else {
            return Err(CodecError::malformed(format_args!(
                "dimension #{id}: {}",
                first_error.unwrap_or_default()
            )));
        };
        if name_is_kind && definition.dimension == kind {
            name = None;
        }
        let dimension_targets = dimension_targets(id, record, aspects, &mut losses, ctx)?;
        definition.first_side = dimension_targets.first_side;
        if matches!(definition.dimension, PmiDimensionKind::CurveLength { .. }) {
            let path = match dimensions::path(record) {
                Some(path) => aspects.resolve(path, ctx)?,
                None => Vec::new(),
            };
            definition.dimension = PmiDimensionKind::CurveLength { path };
        } else if let Some(path) = dimensions::path(record) {
            losses.push(StepLossCode::PmiDimensionPathOmitted.note(format!(
                "dimension #{id} follows the path #{path}, and its kind {:?} has no path",
                definition.dimension
            )));
        }
        if let Some(why) = dimension_targets.unstated {
            losses.push(
                StepLossCode::PmiLocationSidesUnstated
                    .note(format!("dimension #{id} {dimension_name} {}", why.text())),
            );
        }
        if definition.first_side.is_some() && !definition.dimension.admits_first_side() {
            losses.push(StepLossCode::PmiLocationSidesUnstated.note(format!(
                "dimension #{id} has a kind without sides, so its targets keep no division"
            )));
            definition.first_side = None;
        }
        match dimensions::angle_selection(record) {
            Ok(None) => {}
            Ok(selection)
                if matches!(
                    definition.dimension,
                    PmiDimensionKind::AngularSize | PmiDimensionKind::AngularLocation
                ) =>
            {
                definition.angle_selection = selection;
            }
            Ok(_) => losses.push(StepLossCode::PmiAngleSelectionUnparsed.note(format!(
                "dimension #{id} states an angle selection and is no angular dimension"
            ))),
            Err(why) => losses.push(
                StepLossCode::PmiAngleSelectionUnparsed.note(format!("dimension #{id} {why}")),
            ),
        }
        if let Some(statements) = statements.get(&id) {
            statements.apply_direction(id, &mut definition, &mut losses);
        }
        let index = annotations.push(
            ir,
            id,
            AnnotationDraft {
                name,
                targets: dimension_targets.targets,
                visible: None,
                definition: PmiDefinition::Dimension(definition),
            },
        );
        let annotation = &mut ir.model.pmi[index.get()];
        if dimension_targets.unstated == Some(SidesUnstated::NoAspect) {
            annotation.unstated = Some(Unstated::Members);
        }
        annotation.native_options = native_options;
        annotation.source_settings = source_settings;
        typed.insert(id);
    }

    // The dimensions that a PLUS_MINUS_TOLERANCE tolerances. ISO 10303-47
    // states `plus_minus_tolerance` UR1: one tolerance for each dimension.
    let mut toleranced = BTreeSet::new();
    let mut stated = BTreeSet::new();
    for (id, record) in exchange.entities("PLUS_MINUS_TOLERANCE") {
        let refs = collect_pmi_references(record.parameters(), ctx)?;
        let dimension_id = refs
            .iter()
            .copied()
            .find(|reference| annotations.get(*reference).is_some());
        stated.extend(dimension_id);
        let dimension = dimension_id.and_then(|reference| annotations.get(reference));
        let additional = || {
            let dimension = dimension_id.unwrap_or_default();
            if toleranced.contains(&dimension) {
                (
                    Cause::Unreadable,
                    format!(
                        "PLUS_MINUS_TOLERANCE #{id} tolerances dimension #{dimension}, which an earlier PLUS_MINUS_TOLERANCE tolerances (ISO 10303-47 plus_minus_tolerance UR1)"
                    ),
                )
            } else {
                (
                    Cause::Undecoded,
                    format!(
                        "PLUS_MINUS_TOLERANCE #{id} tolerances dimension #{dimension}, which holds a tolerance from its own representation"
                    ),
                )
            }
        };
        let limits = refs.iter().find_map(|reference| {
            exchange
                .records()
                .get(*reference)
                .filter(|candidate| candidate.simple_name() == Some("TOLERANCE_VALUE"))
        });
        let fit = refs
            .iter()
            .find_map(|reference| {
                let record = exchange.records().get(*reference)?;
                (record.simple_name() == Some("LIMITS_AND_FITS")).then(
                    || -> Result<_, CodecError> {
                        let mut text = |index: usize, role: &str| {
                            record
                                .parameter(index)
                                .and_then(|value| {
                                    decode_text(
                                        exchange,
                                        value,
                                        &mut losses,
                                        *reference,
                                        role,
                                        StepLossCode::MetadataStringInvalid,
                                    )
                                })
                                .unwrap_or_default()
                        };
                        let form_variance = text(0, "limits-and-fits form variance");
                        let zone_variance = text(1, "limits-and-fits zone variance");
                        let grade = text(2, "limits-and-fits grade");
                        let source = text(3, "limits-and-fits source");
                        let zone = named_zone(&zone_variance);
                        Ok((
                            *reference,
                            step_fit(&form_variance, zone, &grade, &source),
                            if zone.is_some() {
                                String::new()
                            } else {
                                zone_variance
                            },
                        ))
                    },
                )
            })
            .transpose()?;
        if let (Some(index), Some(limits)) = (dimension, limits) {
            let mut measurements = measure_context(geometry, id, &mut losses);
            let lower = limits
                .parameters()
                .first()
                .map(|value| measure(value, exchange, &mut measurements, ctx))
                .transpose()?
                .flatten();
            let upper = limits
                .parameters()
                .get(1)
                .map(|value| measure(value, exchange, &mut measurements, ctx))
                .transpose()?
                .flatten();
            if let (Some(lower), Some(upper)) = (lower, upper) {
                let annotation = &mut ir.model.pmi[index.get()];
                let stated = StatedTolerance::Deviations { lower, upper };
                let quantity = match &annotation.definition {
                    PmiDefinition::Dimension(dimension) => dimension.quantity(),
                    _ => None,
                };
                if let Err(why) = stated.check(quantity) {
                    exchange.lost().give_up_for(
                        id,
                        Cause::Unreadable,
                        &StepLossCode::DecodeWarning.note(format!(
                            "PLUS_MINUS_TOLERANCE #{id}: {why}; the dimension has no tolerance from it"
                        )),
                    );
                } else if state_deviations(annotation, stated) {
                    typed.insert(id);
                    typed.extend(refs);
                    toleranced.extend(dimension_id);
                } else {
                    let (cause, why) = additional();
                    exchange
                        .lost()
                        .give_up_for(id, cause, &StepLossCode::DecodeWarning.note(why));
                }
            } else {
                exchange.lost().give_up_for(
                    id,
                    Cause::Undecoded,
                    &StepLossCode::DecodeWarning.note(format!(
                        "PLUS_MINUS_TOLERANCE #{id} does not contain both deviation values"
                    )),
                );
            }
        } else if let (Some(_), Some((fit_id, None, _))) = (dimension, &fit) {
            exchange.lost().give_up_for(
                id,
                Cause::Undecoded,
                &StepLossCode::DecodeWarning.note(format!(
                    "LIMITS_AND_FITS #{fit_id} has no usable letter and grade; the designation is not transferred"
                )),
            );
        } else if let (Some(index), Some((fit_id, Some(fit), zone_variance))) = (dimension, fit) {
            if set_dimension_tolerance(
                &mut ir.model.pmi[index.get()].definition,
                Tolerance::Fit {
                    fit,
                    mate: None,
                    deviations: None,
                },
            ) {
                let annotation = &mut ir.model.pmi[index.get()];
                annotation
                    .source_settings
                    .remove(&cadmpeg_ir::codec_name!("step:tolerance_display"));
                if let Some(zone_variance) = NonBlankString::new(zone_variance) {
                    annotation.native_options.insert(
                        cadmpeg_ir::codec_name!("step:zone_variance"),
                        NativeOption::Text(Dimension::Literal(zone_variance)),
                    );
                }
                typed.extend([id, fit_id]);
                toleranced.extend(dimension_id);
            } else {
                let (cause, why) = additional();
                exchange
                    .lost()
                    .give_up_for(id, cause, &StepLossCode::DecodeWarning.note(why));
            }
        } else {
            exchange.lost().give_up_for(
                id,
                Cause::Undecoded,
                &StepLossCode::DecodeWarning.note(format!(
                    "PLUS_MINUS_TOLERANCE #{id} has no resolvable dimension and limits"
                )),
            );
        }
    }

    let mut theoretical = BTreeMap::<u64, &str>::new();
    let mut general_marked = BTreeSet::<u64>::new();
    for (&id, values) in &characteristic_values {
        let mut notes = values.modifiers.iter();
        if let Some(note) = notes.find(|note| pmi_words::is_theoretical(note)) {
            theoretical.insert(id, note);
        }
        if values
            .modifiers
            .iter()
            .any(|note| pmi_words::is_general_tolerance_note(note))
        {
            general_marked.insert(id);
        }
        if values.limited {
            stated.insert(id);
        }
    }
    for (&id, statements) in &statements {
        if let Some(index) = annotations.get(id) {
            statements.apply_qualifiers(id, &mut ir.model.pmi[index.get()], &mut losses);
        }
        if let Some(qualifier) = statements.theoretical() {
            theoretical.entry(id).or_insert(qualifier);
        }
        if statements.states_limit() {
            stated.insert(id);
        }
    }
    for (id, text) in theoretical {
        if let Some(index) = annotations.get(id) {
            let annotation = &mut ir.model.pmi[index.get()];
            state_theoretical(annotation, text, stated.contains(&id));
        }
    }
    general_tolerance::apply_to_dimensions(
        &decoded_general,
        &general_marked,
        &stated,
        &annotations,
        ir,
        &mut losses,
    );

    for id in exchange.matching_entity_ids(|name| tolerance_kind(Some(name)).is_some()) {
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        let Some(tolerance) = record
            .partials
            .iter()
            .find_map(|partial| {
                (partial.name != "GEOMETRIC_TOLERANCE")
                    .then(|| tolerance_kind(Some(&partial.name)))
                    .flatten()
            })
            .or_else(|| {
                record
                    .partials
                    .iter()
                    .find_map(|partial| tolerance_kind(Some(&partial.name)))
            })
        else {
            continue;
        };
        let reference_values = record
            .partials
            .iter()
            .find(|partial| partial.name == "GEOMETRIC_TOLERANCE")
            .map_or(record.parameters(), |partial| partial.parameters.as_slice());
        let refs = collect_pmi_references(reference_values, ctx)?;
        let mut measurements = measure_context(geometry, id, &mut losses);
        let magnitude = reference_values
            .get(2)
            .map(|value| measure(value, exchange, &mut measurements, ctx))
            .transpose()?
            .flatten()
            .and_then(cadmpeg_ir::pmi::PmiMagnitude::new);
        let stated = reference_values
            .get(2)
            .is_some_and(|value| !matches!(value, Value::Omitted));
        if magnitude.is_none() && stated {
            let display_name = record
                .partials
                .iter()
                .map(|partial| partial.name.as_str())
                .map(std::string::ToString::to_string)
                .collect::<Vec<_>>()
                .join("+");
            measurements
                .losses
                .push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                    "{display_name} #{id}: its magnitude is not a measure of at least 0 and is not transferred"
                )));
        }
        let defined_unit = record
            .partials
            .iter()
            .find(|partial| partial.name == "GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT")
            .and_then(|partial| partial.parameters.first())
            .map(|value| measure(value, exchange, &mut measurements, ctx))
            .transpose()?
            .flatten();
        let (defined_area_unit, defined_area_second_unit) = if let Some(partial) = record
            .partials
            .iter()
            .find(|partial| partial.name == "GEOMETRIC_TOLERANCE_WITH_DEFINED_AREA_UNIT")
        {
            let area = partial
                .parameters
                .first()
                .and_then(ValueExt::enumeration)
                .and_then(pmi_words::area_unit);
            let second = partial
                .parameters
                .get(1)
                .map(|value| measure(value, exchange, &mut measurements, ctx))
                .transpose()?
                .flatten();
            (area, second)
        } else {
            (None, None)
        };
        let zone_limits = zones::limits(record, exchange, &mut measurements, ctx)?;
        let mut names_datums = false;
        let datum_system = first_matching(datum_system_parameter(record), ctx, |id| {
            names_datums = true;
            annotations.get(id).is_some_and(|index| {
                matches!(
                    ir.model.pmi[index.get()].definition,
                    PmiDefinition::DatumSystem { .. }
                )
            })
        })?
        .map(pmi_id)
        .or_else(|| {
            let (references, records) = datum_references::listed(
                datum_system_parameter(record)?,
                exchange,
                &annotations,
                aspects,
            )?;
            typed.extend(records);
            let system = PmiId::from(ids::presentation(kind!("datum-system"), id));
            let draft = AnnotationDraft {
                name: None,
                targets: Vec::new(),
                visible: None,
                definition: PmiDefinition::DatumSystem { references },
            };
            ir.model.pmi.push(draft.annotation(system.clone()));
            Some(system)
        });
        let datums_unread = names_datums && datum_system.is_none();
        let targets = tolerance_targets(
            id,
            record,
            products,
            &annotations,
            aspects,
            &mut losses,
            ctx,
        )?;
        let index = annotations.push(
            ir,
            id,
            AnnotationDraft {
                name: named_parameter(record, "GEOMETRIC_TOLERANCE", 0)
                    .or_else(|| record.parameter(0))
                    .and_then(|value| {
                        decode_text(
                            exchange,
                            value,
                            &mut losses,
                            id,
                            "geometric tolerance name",
                            StepLossCode::MetadataStringInvalid,
                        )
                    }),
                targets,
                visible: None,
                definition: PmiDefinition::GeometricTolerance {
                    tolerance,
                    magnitude,
                    defined_unit,
                    defined_area_unit,
                    defined_area_second_unit,
                    datum_system,
                    modifiers: tolerance_modifiers(record, exchange, ctx)?,
                    displacement: zone_limits.displacement,
                    maximum_upper: zone_limits.maximum_upper,
                    composite_of: None,
                    zones: Vec::new(),
                },
            },
        );
        if datums_unread {
            ir.model.pmi[index.get()].unstated = Some(Unstated::Members);
            losses.push(StepLossCode::PmiDatumSystemUnresolved.note(format!(
                "geometric tolerance #{id} names datums that form no datum system of the document; it transfers without a datum system"
            )));
        }
        typed.insert(id);
        typed.extend(refs.iter().copied().filter(|reference| {
            exchange
                .records()
                .get(*reference)
                .is_some_and(is_measure_record)
        }));
        for value in record
            .partials
            .iter()
            .flat_map(|partial| partial.parameters.iter())
        {
            for reference in references(value, ctx) {
                let reference = reference?;
                if exchange
                    .records()
                    .get(reference)
                    .is_some_and(is_measure_record)
                {
                    typed.insert(reference);
                }
            }
        }
    }

    attach_segments(exchange, ir, &annotations, &mut typed, &mut losses);
    losses.extend(zones::attach(
        exchange,
        geometry,
        ir,
        &annotations,
        aspects,
        &mut typed,
        ctx,
    )?);
    notes::Reader {
        exchange,
        by_shape: products,
        by_definition: prototypes,
        aspects,
        typed: &mut typed,
        losses: &mut losses,
    }
    .read(notes, ir, &mut annotations, ctx)?;
    let hidden = hidden_presentation_annotation_ids(exchange, ctx)?;
    let presentations = presentations::read(
        presentations::Source {
            exchange,
            geometry,
            products,
            hidden: &hidden,
        },
        ir,
        &mut annotations,
        aspects,
        &mut typed,
        &mut losses,
        ctx,
    )?;
    for (id, statements) in &statements {
        statements.apply_format(*id, ir, &mut typed, &mut losses);
        statements.claim_qualifications(&qualifications, &mut typed);
    }
    qualifications::state(
        &qualifications,
        exchange,
        &annotations,
        ir,
        &mut typed,
        &mut losses,
    );
    let (claims, aspect_losses) = aspects.take_outcome();
    typed.extend(claims);
    losses.extend(aspect_losses);
    mark_characteristic_representations(exchange, &annotations, &mut typed, ctx)?;
    let mut strings = BTreeSet::new();
    losses.retain(|loss| {
        loss.code != StepLossCode::MetadataStringInvalid.kind()
            || strings.insert(loss.message.clone())
    });
    Ok(StageOutcome {
        value: presentations,
        claims: typed.into(),
        losses,
        notes: Vec::new(),
    })
}

fn set_dimension_tolerance(definition: &mut PmiDefinition, value: Tolerance) -> bool {
    let PmiDefinition::Dimension(dimension) = definition else {
        return false;
    };
    let merged = match (dimension.tolerance.take(), value) {
        (None, value) => value,
        (Some(Tolerance::Deviations(stored)), Tolerance::Fit { fit, mate, .. })
        | (
            Some(Tolerance::Fit {
                fit,
                mate,
                deviations: None,
            }),
            Tolerance::Deviations(stored),
        ) => Tolerance::Fit {
            fit,
            mate,
            deviations: Some(FitDeviations::Unchecked(stored)),
        },
        (previous, _) => {
            dimension.tolerance = previous;
            return false;
        }
    };
    dimension.tolerance = Some(merged);
    true
}

fn state_deviations(annotation: &mut PmiAnnotation, stated: StatedTolerance) -> bool {
    if let Some(deviations) = stated.deviations(None) {
        return set_dimension_tolerance(
            &mut annotation.definition,
            Tolerance::Deviations(deviations),
        );
    }
    let lower_name = cadmpeg_ir::codec_name!("step:lower_deviation");
    let PmiDefinition::Dimension(PmiDimension {
        tolerance: None
        | Some(Tolerance::Fit {
            deviations: None, ..
        }),
        ..
    }) = &annotation.definition
    else {
        return false;
    };
    if annotation.native_options.contains_key(&lower_name) {
        return false;
    }
    let names = [lower_name, cadmpeg_ir::codec_name!("step:upper_deviation")];
    for (name, value) in names.into_iter().zip(stated.values()) {
        annotation
            .native_options
            .insert(name, NativeOption::measured(value));
    }
    true
}

pub(crate) fn named_zone(zone_variance: &str) -> Option<FitZone> {
    let zone = zone_variance.trim();
    if zone.eq_ignore_ascii_case("hole") {
        Some(FitZone::Hole)
    } else if zone.eq_ignore_ascii_case("shaft") {
        Some(FitZone::Shaft)
    } else {
        None
    }
}

/// A `LIMITS_AND_FITS` designation: the zone its zone variance names, or
/// else the letter's case (ISO 286 capitals for a hole); the letter is
/// stored in capitals, and a letter and grade written whole in
/// `form_variance` are split.
fn step_fit(
    form_variance: &str,
    named: Option<FitZone>,
    grade: &str,
    source: &str,
) -> Option<LimitsAndFits> {
    let form_variance = form_variance.trim();
    let (letters, grade) = if grade.trim().is_empty() {
        let split = form_variance
            .find(|character: char| character.is_ascii_digit())
            .unwrap_or(form_variance.len());
        (&form_variance[..split], &form_variance[split..])
    } else {
        (form_variance, grade.trim())
    };
    if grade.is_empty() || !grade.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let zone = if letters.is_empty() || !letters.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    } else if let Some(zone) = named {
        zone
    } else if letters.chars().all(|c| c.is_ascii_uppercase()) {
        FitZone::Hole
    } else if letters.chars().all(|c| c.is_ascii_lowercase()) {
        FitZone::Shaft
    } else {
        return None;
    };
    Some(LimitsAndFits {
        source: pmi_words::fit_standard(source),
        ..LimitsAndFits::new(
            NonBlankString::new(letters.to_ascii_uppercase())?,
            zone,
            NonBlankString::new(grade)?,
        )
    })
}

struct AdmittedDimension {
    dimension: PmiDimension,
    native_options: cadmpeg_ir::design::options::NativeOptions,
    source_settings: cadmpeg_ir::design::options::NativeOptions,
}

fn admit_dimension(
    kind: &PmiDimensionKind,
    nominal: Option<PmiValue>,
    limits: Option<(PmiValue, PmiValue)>,
    notes: &[String],
) -> Result<AdmittedDimension, &'static str> {
    let stated = limits.map(|(lower, upper)| StatedTolerance::Limits { lower, upper });
    let mut dimension = PmiDimension::admit(kind.clone(), nominal, stated)?;
    let mut native_options = cadmpeg_ir::design::options::NativeOptions::new();
    let mut source_settings = cadmpeg_ir::design::options::NativeOptions::new();
    if dimension.tolerance.is_some() {
        source_settings.insert(
            cadmpeg_ir::codec_name!("step:tolerance_display"),
            NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!(
                "limits"
            ))),
        );
    } else if let Some((lower, upper)) = limits {
        for (name, limit) in [
            (cadmpeg_ir::codec_name!("step:lower_limit"), lower),
            (cadmpeg_ir::codec_name!("step:upper_limit"), upper),
        ] {
            native_options.insert(name, NativeOption::measured(limit));
        }
    }
    dimension.modifiers = notes
        .iter()
        .filter(|note| {
            !pmi_words::is_theoretical(note) && !pmi_words::is_general_tolerance_note(note)
        })
        .filter_map(|note| pmi_words::dimension_modifier(note))
        .collect();
    Ok(AdmittedDimension {
        dimension,
        native_options,
        source_settings,
    })
}

fn state_theoretical(annotation: &mut PmiAnnotation, text: &str, stated: bool) {
    let PmiDefinition::Dimension(dimension) = &mut annotation.definition else {
        return;
    };
    match dimension.tolerance {
        Some(Tolerance::Basic) => {}
        Some(_) => {
            dimension
                .modifiers
                .insert(DimensionModifier::TheoreticallyExact);
        }
        None if stated => dimension
            .modifiers
            .extend(pmi_words::native(text).map(DimensionModifier::Native)),
        None => dimension.tolerance = Some(Tolerance::Basic),
    }
}

fn mark_characteristic_representations(
    exchange: &Exchange,
    annotations: &Annotations,
    typed: &mut HashSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    for (id, record) in exchange.entities("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION") {
        let Some(_) = first_matching(record_values(record), ctx, |reference| {
            annotations.get(reference).is_some()
        })?
        else {
            continue;
        };
        typed.insert(id);
        for parameter in record_values(record) {
            for representation_id in references(parameter, ctx) {
                let representation_id = representation_id?;
                let Some(representation) = exchange.records().get(representation_id) else {
                    continue;
                };
                if !representation
                    .partials
                    .iter()
                    .any(|partial| partial.name == "SHAPE_DIMENSION_REPRESENTATION")
                {
                    continue;
                }
                typed.insert(representation_id);
                for parameter in record_values(representation) {
                    for reference in references(parameter, ctx) {
                        let reference = reference?;
                        if exchange
                            .records()
                            .get(reference)
                            .is_some_and(is_measure_record)
                        {
                            typed.insert(reference);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

struct DimensionTargets {
    targets: Vec<InstanceTarget<PmiTarget>>,
    first_side: Option<NonZeroU32>,
    unstated: Option<SidesUnstated>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidesUnstated {
    /// One aspect is both sides, which `dimensional_location` WR1 excludes.
    OneAspect,
    NoReference,
    NoAspect,
}

impl SidesUnstated {
    fn text(self) -> &'static str {
        match self {
            Self::OneAspect => "names one aspect as both of its sides",
            Self::NoReference => "does not name its aspects",
            Self::NoAspect => "names a record that is no shape aspect",
        }
    }
}

fn dimension_targets(
    id: u64,
    record: &RawRecord,
    aspects: &mut Aspects<'_>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<DimensionTargets, CodecError> {
    let stated = dimensions::sides(record);
    let unaspected = match &stated {
        Some(_) => SidesUnstated::NoAspect,
        None => SidesUnstated::NoReference,
    };
    let sides = stated.filter(|sides| match sides {
        Sides::Size(aspect) => *aspect == id || aspects.is_aspect(*aspect),
        Sides::Location(relating, related) => {
            aspects.is_aspect(*relating) && aspects.is_aspect(*related)
        }
    });
    let result = match sides {
        Some(Sides::Size(aspect)) => DimensionTargets {
            targets: aspects.resolve(aspect, ctx)?,
            first_side: None,
            unstated: None,
        },
        Some(Sides::Location(relating, related)) if relating == related => DimensionTargets {
            targets: aspects.resolve(relating, ctx)?,
            first_side: None,
            unstated: Some(SidesUnstated::OneAspect),
        },
        Some(Sides::Location(relating, related)) => {
            let mut targets = aspects.resolve(relating, ctx)?;
            let first = targets.len();
            for target in aspects.resolve(related, ctx)? {
                if !targets[first..].contains(&target) {
                    targets.push(target);
                }
            }
            let first_side = u32::try_from(first)
                .ok()
                .and_then(NonZeroU32::new)
                .filter(|_| first < targets.len());
            DimensionTargets {
                targets,
                first_side,
                unstated: None,
            }
        }
        None => {
            let mut targets = Vec::new();
            for value in record_values(record) {
                for reference in references(value, ctx) {
                    let reference = reference?;
                    if aspects.is_aspect(reference) {
                        targets.extend(aspects.resolve(reference, ctx)?);
                    }
                }
            }
            DimensionTargets {
                targets,
                first_side: None,
                unstated: Some(unaspected),
            }
        }
    };
    charge_missing_path_occurrences("dimension", id, &result.targets, losses);
    Ok(result)
}

fn charge_missing_path_occurrences(
    kind: &str,
    id: u64,
    targets: &[InstanceTarget<PmiTarget>],
    losses: &mut Vec<LossNote>,
) {
    let mut seen = BTreeSet::new();
    for target in targets {
        let Some(path) = &target.path else {
            continue;
        };
        for step in &path.0 {
            if let cadmpeg_ir::design::selection::StepRef::Native(name) = &step.occurrence {
                let occ = match &name.value {
                    cadmpeg_ir::design::names::NativeNameValue::Text(text) => {
                        text.as_str().to_owned()
                    }
                    other => format!("{other:?}"),
                };
                if seen.insert(occ.clone()) {
                    let entity = target_summary(&target.entity);
                    losses.push(StepLossCode::PmiAspectUnresolved.note(format!(
                        "{kind} #{id} references missing occurrence {occ} on target {entity}"
                    )));
                }
            }
        }
    }
}

fn target_summary(target: &PmiTarget) -> String {
    match target {
        PmiTarget::Body { body } => format!("body {body}"),
        PmiTarget::Face { face } => format!("face {face}"),
        PmiTarget::Edge { edge } => format!("edge {edge}"),
        PmiTarget::Vertex { vertex } => format!("vertex {vertex}"),
        PmiTarget::Point { point } => format!("point {point}"),
        PmiTarget::Curve { curve } => format!("curve {curve}"),
        PmiTarget::Surface { surface } => format!("surface {surface}"),
        PmiTarget::Tessellation { tessellation } => format!("tessellation {tessellation}"),
        PmiTarget::Product { product } => format!("product {product}"),
        PmiTarget::Occurrence { occurrence } => format!("occurrence {occurrence}"),
        PmiTarget::Annotation { annotation } => format!("annotation {annotation}"),
        PmiTarget::Feature { feature } => format!("feature {feature}"),
        PmiTarget::ViewElement { view, .. } => format!("view element in {view}"),
        PmiTarget::Subd { subd } => format!("subd {subd}"),
        PmiTarget::External { document, object } => format!("external {document}#{object}"),
        PmiTarget::Unresolved { native } => format!("unresolved {native:?}"),
    }
}

fn tolerance_targets(
    id: u64,
    record: &RawRecord,
    products: &BTreeMap<u64, ProductDefinitionId>,
    annotations: &Annotations,
    aspects: &mut Aspects<'_>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<InstanceTarget<PmiTarget>>, CodecError> {
    let Some(target) = tolerance_target(record) else {
        return Ok(Vec::new());
    };
    if let Some(product) = products.get(&target) {
        return Ok(vec![InstanceTarget::new(PmiTarget::Product {
            product: product.clone(),
        })]);
    }
    let named = aspects.exchange.records().get(target);
    let is = |matches: fn(&str) -> bool| {
        named.is_some_and(|record| record.partials.iter().any(|partial| matches(&partial.name)))
    };
    if is(is_dimension_name) {
        if !is(is_shape_aspect_name) {
            if annotations.get(target).is_some() {
                return Ok(vec![InstanceTarget::new(PmiTarget::Annotation {
                    annotation: pmi_id(target),
                })]);
            }
            losses.push(StepLossCode::PmiToleranceOnDimension.note(format!(
                "geometric tolerance #{id} tolerances dimension #{target}, which is no annotation; it keeps the targets of the dimension"
            )));
        }
        return Ok(match named {
            Some(dimension) => dimension_targets(target, dimension, aspects, losses, ctx)?.targets,
            None => Vec::new(),
        });
    }
    if is(is_shape_aspect_name) {
        let targets = aspects.resolve(target, ctx)?;
        charge_missing_path_occurrences("geometric tolerance", id, &targets, losses);
        return Ok(targets);
    }
    losses.push(StepLossCode::PmiProductTargetUnresolved.note(format!(
        "geometric tolerance #{id} names #{target}, which is no shape aspect and no decoded product"
    )));
    Ok(vec![InstanceTarget::new(unresolved(target))])
}

fn attach_segments(
    exchange: &Exchange,
    ir: &mut CadIr,
    annotations: &Annotations,
    typed: &mut HashSet<u64>,
    losses: &mut Vec<LossNote>,
) {
    let mut uppers = BTreeMap::<u64, u64>::new();
    for (id, record) in exchange.entities("GEOMETRIC_TOLERANCE_RELATIONSHIP") {
        let parameter = |index| named_parameter(record, "GEOMETRIC_TOLERANCE_RELATIONSHIP", index);
        let name = parameter(0).and_then(|name| {
            decode_text(
                exchange,
                name,
                losses,
                id,
                "geometric tolerance relationship name",
                StepLossCode::MetadataStringInvalid,
            )
        });
        let ends = parameter(2)
            .and_then(ValueExt::reference)
            .zip(parameter(3).and_then(ValueExt::reference));
        let joined = name
            .as_deref()
            .filter(|name| matches!(name.trim(), "composite" | "composite tolerance"))
            .ok_or_else(|| {
                format!(
                    "has the name {:?}, which states no composite tolerance",
                    name.as_deref().unwrap_or_default()
                )
            })
            .and_then(|_| {
                let (upper, lower) = ends.ok_or("does not name two tolerances")?;
                let definition = |id| {
                    let index = annotations.get(id)?;
                    match &ir.model.pmi[index.get()].definition {
                        PmiDefinition::GeometricTolerance { tolerance, .. } => Some(tolerance),
                        _ => None,
                    }
                };
                let (Some(first), Some(second)) = (definition(upper), definition(lower)) else {
                    return Err("names a tolerance that is not transferred".to_owned());
                };
                if first != second {
                    return Err("joins tolerances of two characteristics".to_owned());
                }
                if uppers.contains_key(&lower) {
                    return Err(format!("gives tolerance #{lower} a second upper segment"));
                }
                let mut above = Some(upper);
                while let Some(segment) = above {
                    if segment == lower {
                        return Err(format!("makes tolerance #{lower} its own upper segment"));
                    }
                    above = uppers.get(&segment).copied();
                }
                Ok((upper, lower))
            });
        match joined {
            Ok((upper, lower)) => {
                uppers.insert(lower, upper);
                if let Some(index) = annotations.get(lower) {
                    if let PmiDefinition::GeometricTolerance { composite_of, .. } =
                        &mut ir.model.pmi[index.get()].definition
                    {
                        *composite_of = Some(pmi_id(upper));
                        typed.insert(id);
                    }
                }
            }
            Err(why) => losses.push(
                StepLossCode::PmiToleranceRelationshipUnmapped
                    .note(format!("GEOMETRIC_TOLERANCE_RELATIONSHIP #{id} {why}")),
            ),
        }
    }
}

fn datum_references_for_compartment(
    value: &Value,
    precedence: NonZeroU32,
    exchange: &Exchange,
    annotations: &Annotations,
    typed: &mut HashSet<u64>,
    measurements: &mut MeasureContext<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Result<Vec<DatumReference>, String>, CodecError> {
    let Some(compartment_id) = value.reference() else {
        return Ok(Err(format!("compartment {precedence} is no reference")));
    };
    let Some(compartment) = exchange.records().get(compartment_id).filter(|record| {
        record.partial("DATUM_REFERENCE_COMPARTMENT").is_some()
            || record.partial("DATUM_REFERENCE_ELEMENT").is_some()
    }) else {
        return Ok(Err(format!(
            "#{compartment_id} is no datum reference compartment"
        )));
    };
    typed.insert(compartment_id);
    let mut compartment_modifiers = Vec::new();
    for modifier in datum_modifiers(compartment)
        .and_then(ValueExt::list)
        .into_iter()
        .flatten()
    {
        if let Some(modifier) = datum_modifier(modifier, exchange, typed, measurements, ctx)? {
            compartment_modifiers.push(modifier);
        }
    }
    let base = datum_base(compartment);
    let mut output = Vec::new();
    if is_common_datum_list(base) {
        let members = match base {
            Some(Value::Typed(_, members)) => members.list().unwrap_or_default(),
            _ => &[],
        };
        for element_id in members.iter().filter_map(ValueExt::reference) {
            let Some(element) = exchange.records().get(element_id) else {
                continue;
            };
            if element.partial("DATUM_REFERENCE_ELEMENT").is_none() {
                continue;
            }
            let Some(datum) = datum_base(element).and_then(ValueExt::reference) else {
                continue;
            };
            if annotations.get(datum).is_none() {
                continue;
            }
            let mut modifiers = compartment_modifiers
                .iter()
                .map(std::borrow::ToOwned::to_owned)
                .collect::<Vec<_>>();
            for modifier in datum_modifiers(element)
                .and_then(ValueExt::list)
                .into_iter()
                .flatten()
            {
                if let Some(modifier) =
                    datum_modifier(modifier, exchange, typed, measurements, ctx)?
                {
                    modifiers.push(modifier);
                }
            }
            typed.extend([element_id, datum]);
            output.push(DatumReference {
                modifiers,
                ..DatumReference::new(pmi_id(datum), precedence)
            });
        }
        return Ok(if output.is_empty() || output.len() != members.len() {
            Err(format!(
                "a member of the common datum #{compartment_id} is not transferred"
            ))
        } else {
            Ok(output)
        });
    }
    let mut unread = None;
    if let Some(base) = base {
        visit_datum_ids(base, ctx, &mut |datum| {
            if annotations.get(datum).is_none() {
                unread.get_or_insert(datum);
                return Ok(());
            }
            typed.insert(datum);
            output.push(DatumReference {
                modifiers: compartment_modifiers.clone(),
                ..DatumReference::new(pmi_id(datum), precedence)
            });
            Ok(())
        })?;
    }
    Ok(match (unread, output.len()) {
        (Some(datum), _) => Err(format!(
            "datum #{datum} of #{compartment_id} is not transferred"
        )),
        (None, 0) => Err(format!("#{compartment_id} names no datum")),
        (None, 1) => Ok(output),
        (None, _) => Err(format!(
            "#{compartment_id} names several datums that are not a common datum"
        )),
    })
}

fn datum_base(record: &RawRecord) -> Option<&Value> {
    record
        .partial("GENERAL_DATUM_REFERENCE")
        .and_then(|partial| partial.parameters.first())
        .or_else(|| record.parameter(4))
}

fn datum_modifiers(record: &RawRecord) -> Option<&Value> {
    record
        .partial("GENERAL_DATUM_REFERENCE")
        .and_then(|partial| partial.parameters.get(1))
        .or_else(|| record.parameter(5))
}

fn is_common_datum_list(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Typed(kind, _)) if kind == "COMMON_DATUM_LIST")
}

fn visit_datum_ids(
    value: &Value,
    ctx: &DecodeContext<'_>,
    visitor: &mut impl FnMut(u64) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let _nested = ctx.enter_nested("step_pmi_datum_id_walk")?;
    match value {
        Value::Reference(id) => visitor(*id)?,
        Value::Typed(_, inner) => visit_datum_ids(inner, ctx, visitor)?,
        Value::List(values) => {
            for value in values {
                visit_datum_ids(value, ctx, visitor)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn datum_modifier(
    value: &Value,
    exchange: &Exchange,
    typed: &mut HashSet<u64>,
    measurements: &mut MeasureContext<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<DatumModifier>, CodecError> {
    let _nested = ctx.enter_nested("step_pmi_datum_modifier_walk")?;
    match value {
        Value::Enumeration(word) => Ok(pmi_words::datum_modifier(word)),
        Value::Typed(_, value) => datum_modifier(value, exchange, typed, measurements, ctx),
        Value::Reference(id) => {
            let record = exchange.records().get(*id);
            let Some(partial) =
                record.and_then(|record| record.partial("DATUM_REFERENCE_MODIFIER_WITH_VALUE"))
            else {
                measurements.losses.push(StepLossCode::PmiDatumModifierUnread.note(format!(
                    "a datum reference names the modifier #{id}, which is no DATUM_REFERENCE_MODIFIER_WITH_VALUE"
                )));
                return Ok(None);
            };
            let word = partial.parameters.first().and_then(ValueExt::enumeration);
            let stated = partial.parameters.get(1);
            let measure_id = stated.and_then(ValueExt::reference);
            let value = match stated {
                Some(value @ (Value::Reference(_) | Value::Typed(..))) => {
                    measure(value, exchange, measurements, ctx)?
                }
                _ => None,
            };
            let modifier = word.and_then(|word| pmi_words::valued_datum_modifier(word, value));
            if matches!(modifier, None | Some(DatumModifier::Native(_))) {
                measurements.losses.push(StepLossCode::PmiDatumModifierUnread.note(format!(
                    "DATUM_REFERENCE_MODIFIER_WITH_VALUE #{id} has no value that its modifier takes, or a modifier of no AP242 name"
                )));
            } else {
                typed.insert(*id);
                typed.extend(measure_id);
                if measure_id.is_none() {
                    measurements.losses.push(StepLossCode::PmiLengthUnitUnresolved.note(format!(
                        "DATUM_REFERENCE_MODIFIER_WITH_VALUE #{id} states a length without a unit; the document length scale was used"
                    )));
                }
            }
            Ok(modifier)
        }
        _ => {
            measurements
                .losses
                .push(StepLossCode::PmiDatumModifierUnread.note(
                    "a modifier of a datum reference is no enumerator and no DATUM_REFERENCE_MODIFIER_WITH_VALUE",
                ));
            Ok(None)
        }
    }
}

pub(super) fn is_presentation_annotation(name: &str) -> bool {
    name.starts_with("ANNOTATION_")
        && (name.ends_with("_OCCURRENCE") || name.ends_with("_OCCURRENCE_WITH_LEADER_LINE"))
        || matches!(
            name,
            "TESSELLATED_ANNOTATION_OCCURRENCE"
                | "LEADER_CURVE"
                | "LEADER_DIRECTED_CALLOUT"
                | "LEADER_DIRECTED_DIMENSION"
        )
}

pub(super) fn is_supported_invisibility_target(record: &RawRecord) -> bool {
    record
        .partials
        .iter()
        .any(|partial| is_presentation_annotation(&partial.name) || is_callout_name(&partial.name))
}

fn hidden_presentation_annotation_ids(
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeSet<u64>, CodecError> {
    let mut hidden = BTreeSet::new();
    for record in exchange.records().values() {
        let Some(items) = record
            .partials
            .iter()
            .find(|partial| partial.name == "INVISIBILITY")
            .and_then(|partial| partial.parameters.first())
        else {
            continue;
        };
        for target in references(items, ctx) {
            let target = target?;
            if exchange
                .records()
                .get(target)
                .is_some_and(is_supported_invisibility_target)
            {
                hidden.insert(target);
            }
        }
    }
    Ok(hidden)
}

fn introduced<'a>(
    record: &'a RawRecord,
    entity: &str,
    inherited: usize,
    index: usize,
) -> Option<&'a Value> {
    if record.simple_name() == Some(entity) {
        record.parameter(inherited + index)
    } else {
        named_parameter(record, entity, index)
    }
}

pub(super) fn pmi_id(id: u64) -> PmiId {
    PmiId::from(ids::presentation(kind!("pmi"), id))
}

fn datum_identification_parameter(record: &RawRecord) -> Option<&Value> {
    if record.simple_name() == Some("DATUM") {
        record.parameter(4)
    } else {
        named_parameter(record, "DATUM", 0)
    }
}

fn datum_system_parameter(record: &RawRecord) -> Option<&Value> {
    match record.simple_name() {
        Some(name) if is_datum_referenced_tolerance_name(name) => record.parameter(4),
        _ => named_parameter(record, "GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE", 0),
    }
}

fn is_datum_referenced_tolerance_name(name: &str) -> bool {
    matches!(
        name,
        "ANGULARITY_TOLERANCE"
            | "CIRCULAR_RUNOUT_TOLERANCE"
            | "COAXIALITY_TOLERANCE"
            | "CONCENTRICITY_TOLERANCE"
            | "PARALLELISM_TOLERANCE"
            | "PERPENDICULARITY_TOLERANCE"
            | "SYMMETRY_TOLERANCE"
            | "TOTAL_RUNOUT_TOLERANCE"
    )
}

fn datum_target_identification_parameter(record: &RawRecord) -> Option<&Value> {
    record
        .partial("DATUM_TARGET")
        .and_then(|partial| partial.parameters.last())
        .or_else(|| record.parameter(4))
}

fn is_datum_feature_name(name: &str) -> bool {
    name == "DATUM_FEATURE" || name.ends_with("_WITH_DATUM_FEATURE")
}

fn is_datum_target_name(name: &str) -> bool {
    matches!(name, "DATUM_TARGET" | "PLACED_DATUM_TARGET_FEATURE")
}

fn is_pmi_entity_name(name: &str) -> bool {
    matches!(
        name,
        "SHAPE_ASPECT"
            | "DATUM_FEATURE"
            | "DATUM"
            | "DATUM_SYSTEM"
            | "PLUS_MINUS_TOLERANCE"
            | "DRAUGHTING_MODEL_ITEM_ASSOCIATION"
            | "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER"
            | "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION"
            | "DRAUGHTING_MODEL"
            | "ANNOTATION_PLANE"
            | "FEATURE_FOR_DATUM_TARGET_RELATIONSHIP"
            | "GEOMETRIC_ITEM_SPECIFIC_USAGE"
    ) || is_dimension_name(name)
        || tolerance_kind(Some(name)).is_some()
        || is_datum_target_name(name)
        || is_presentation_annotation(name)
        || is_callout_name(name)
}

// Simple STEP instances contain only their most-derived entity name. The
// parser does not load an EXPRESS inheritance graph, so keep the supported
// shape_aspect lineage here for leaf names that do not identify that lineage
// by the `_SHAPE_ASPECT` suffix.
const SHAPE_ASPECT_SUBTYPE_NAMES: &[&str] = &[
    "APEX",
    "APPLIED_AREA",
    "ASSEMBLY_BOND_DEFINITION",
    "ASSEMBLY_JOINT",
    "ASSEMBLY_SHAPE_CONSTRAINT",
    "ASSEMBLY_SHAPE_JOINT",
    "BASIC_ROUND_HOLE_OCCURRENCE",
    "BASIC_ROUND_HOLE_OCCURRENCE_IN_ASSEMBLY",
    "BEAD_END",
    "BOSS_TOP",
    "CENTRE_OF_SYMMETRY",
    "CHAMFER",
    "CHAMFER_OFFSET",
    "CIRCULAR_CLOSED_PROFILE",
    "CLOSED_PATH_PROFILE",
    "COMMON_DATUM",
    "COMPONENT_FEATURE",
    "COMPONENT_FEATURE_JOINT",
    "COMPONENT_MATING_CONSTRAINT_CONDITION",
    "COMPONENT_TERMINAL",
    "CONNECTION_ZONE_BASED_ASSEMBLY_JOINT",
    "CONNECTION_ZONE_INTERFACE_PLANE_RELATIONSHIP",
    "CONNECTIVITY_DEFINITION",
    "CONTACTING_FEATURE",
    "CONTACT_FEATURE",
    "COUNTERBORE_HOLE_OCCURRENCE",
    "COUNTERBORE_HOLE_OCCURRENCE_IN_ASSEMBLY",
    "COUNTERDRILL_HOLE_OCCURRENCE",
    "COUNTERDRILL_HOLE_OCCURRENCE_IN_ASSEMBLY",
    "COUNTERSINK_HOLE_OCCURRENCE",
    "COUNTERSINK_HOLE_OCCURRENCE_IN_ASSEMBLY",
    "CROSS_SECTIONAL_ALTERNATIVE_SHAPE_ELEMENT",
    "CROSS_SECTIONAL_GROUP_SHAPE_ELEMENT",
    "CROSS_SECTIONAL_GROUP_SHAPE_ELEMENT_WITH_LACING",
    "CROSS_SECTIONAL_GROUP_SHAPE_ELEMENT_WITH_TUBULAR_COVER",
    "CROSS_SECTIONAL_OCCURRENCE_SHAPE_ELEMENT",
    "CROSS_SECTIONAL_PART_SHAPE_ELEMENT",
    "DATUM",
    "DATUM_FEATURE",
    "DATUM_REFERENCE_COMPARTMENT",
    "DATUM_REFERENCE_ELEMENT",
    "DATUM_SYSTEM",
    "DATUM_SYSTEM_FOR_COMPOSITE_GROUP_ELEMENT",
    "DATUM_TARGET",
    "DEFAULT_MODEL_GEOMETRIC_VIEW",
    "DIMENSIONAL_LOCATION_WITH_DATUM_FEATURE",
    "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE",
    "DIRECTED_ANGLE",
    "DIRECTED_TOLERANCE_ZONE",
    "DIRECTION_FEATURE_TOLERANCE_ZONE",
    "EDGE_ROUND",
    "EXTENSION",
    "FILLET",
    "GENERAL_DATUM_REFERENCE",
    "GEOMETRIC_ALIGNMENT",
    "GEOMETRIC_CONTACT",
    "GEOMETRIC_INTERSECTION",
    "HARNESS_NODE",
    "HARNESS_SEGMENT",
    "HOLE_BOTTOM",
    "INSTANCED_FEATURE",
    "JOGGLE_TERMINATION",
    "LINEAR_PROFILE",
    "MATED_PART_RELATIONSHIP",
    "MODIFIED_PATTERN",
    "NGON_CLOSED_PROFILE",
    "OPEN_PATH_PROFILE",
    "ORIENTED_TOLERANCE_ZONE",
    "PARALLEL_OFFSET",
    "PARTIAL_CIRCULAR_PROFILE",
    "PATH_FEATURE_COMPONENT",
    "PERPENDICULAR_TO",
    "PHYSICAL_COMPONENT_FEATURE",
    "PHYSICAL_COMPONENT_INTERFACE_TERMINAL",
    "PHYSICAL_COMPONENT_TERMINAL",
    "PLACED_DATUM_TARGET_FEATURE",
    "PLACED_FEATURE",
    "POCKET_BOTTOM",
    "PROFILE_FLOOR",
    "RECTANGULAR_CLOSED_PROFILE",
    "RIB_TOP_FLOOR",
    "ROUNDED_U_PROFILE",
    "SHAPE_ASPECT_OCCURRENCE",
    "SLOT_END",
    "SPOTFACE_OCCURRENCE",
    "SPOTFACE_OCCURRENCE_IN_ASSEMBLY",
    "SQUARE_U_PROFILE",
    "TANGENT",
    "TAPER",
    "TEE_PROFILE",
    "TERMINAL_FEATURE",
    "TERMINAL_LOCATION_GROUP",
    "THREAD_RUNOUT",
    "TOLERANCE_ZONE",
    "TOLERANCE_ZONE_WITH_DATUM",
    "TRANSITION_FEATURE",
    "TRANSPORT_FEATURE",
    "TWISTED_CROSS_SECTIONAL_GROUP_SHAPE_ELEMENT",
    "VEE_PROFILE",
];

fn is_shape_aspect_name(name: &str) -> bool {
    name == "SHAPE_ASPECT"
        || name.ends_with("_SHAPE_ASPECT")
        || SHAPE_ASPECT_SUBTYPE_NAMES.binary_search(&name).is_ok()
}

fn shape_aspect_parameter(record: &RawRecord, index: usize) -> Option<&Value> {
    if let Some(partial) = record
        .partials
        .iter()
        .find(|partial| partial.name == "SHAPE_ASPECT")
    {
        partial.parameters.get(index)
    } else {
        record.parameter(index)
    }
}

fn is_measure_record(record: &RawRecord) -> bool {
    record.partials.iter().any(|partial| {
        partial.name == "MEASURE_REPRESENTATION_ITEM"
            || partial.name == "MEASURE_WITH_UNIT"
            || partial.name.ends_with("_MEASURE_WITH_UNIT")
    })
}

fn is_dimension_name(name: &str) -> bool {
    dimension_kind(name).is_some()
}

fn dimension_kind(name: &str) -> Option<PmiDimensionKind> {
    match name {
        "DIMENSIONAL_SIZE_WITH_PATH" | "DIMENSIONAL_LOCATION_WITH_PATH" => {
            Some(PmiDimensionKind::CurveLength { path: Vec::new() })
        }
        name if name == "DIMENSIONAL_SIZE" || name.starts_with("DIMENSIONAL_SIZE_") => {
            Some(PmiDimensionKind::Size)
        }
        name if name == "DIMENSIONAL_LOCATION" || name.starts_with("DIMENSIONAL_LOCATION_") => {
            Some(PmiDimensionKind::Location)
        }
        "DIRECTED_DIMENSIONAL_LOCATION" => Some(PmiDimensionKind::DirectedLocation),
        name if name == "ANGULAR_SIZE" || name.starts_with("ANGULAR_SIZE_") => {
            Some(PmiDimensionKind::AngularSize)
        }
        name if name == "ANGULAR_LOCATION" || name.starts_with("ANGULAR_LOCATION_") => {
            Some(PmiDimensionKind::AngularLocation)
        }
        "DIAMETER_SIZE" => Some(PmiDimensionKind::Diameter),
        "RADIUS_SIZE" => Some(PmiDimensionKind::Radius),
        _ => None,
    }
}

fn dimension_descriptor(record: &RawRecord) -> Option<(&str, PmiDimensionKind)> {
    let mut descriptor = None;
    for partial in &record.partials {
        let Some(kind) = dimension_kind(&partial.name) else {
            continue;
        };
        let specific = !matches!(kind, PmiDimensionKind::Size | PmiDimensionKind::Location);
        if descriptor.is_none() || specific {
            descriptor = Some((partial.name.as_str(), kind));
        }
    }
    descriptor
}

fn tolerance_kind(name: Option<&str>) -> Option<GeometricToleranceKind> {
    use GeometricToleranceKind as Kind;
    Some(match name? {
        "STRAIGHTNESS_TOLERANCE" => Kind::Straightness,
        "FLATNESS_TOLERANCE" => Kind::Flatness,
        "ROUNDNESS_TOLERANCE" => Kind::Roundness,
        "CYLINDRICITY_TOLERANCE" => Kind::Cylindricity,
        "COAXIALITY_TOLERANCE" => Kind::Coaxiality,
        "LINE_PROFILE_TOLERANCE" => Kind::LineProfile,
        "SURFACE_PROFILE_TOLERANCE" => Kind::SurfaceProfile,
        "ANGULARITY_TOLERANCE" => Kind::Angularity,
        "PERPENDICULARITY_TOLERANCE" => Kind::Perpendicularity,
        "PARALLELISM_TOLERANCE" => Kind::Parallelism,
        "POSITION_TOLERANCE" => Kind::Position,
        "CONCENTRICITY_TOLERANCE" => Kind::Concentricity,
        "SYMMETRY_TOLERANCE" => Kind::Symmetry,
        "CIRCULAR_RUNOUT_TOLERANCE" => Kind::CircularRunout,
        "TOTAL_RUNOUT_TOLERANCE" => Kind::TotalRunout,
        _ => return None,
    })
}

fn tolerance_modifiers(
    record: &RawRecord,
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<ToleranceModifier>, CodecError> {
    let mut modifiers = Vec::new();
    if let Some(partial) = record
        .partials
        .iter()
        .find(|partial| partial.name == "GEOMETRIC_TOLERANCE_WITH_MODIFIERS")
    {
        for value in &partial.parameters {
            modifier_values(value, &mut modifiers, ctx)?;
        }
    }
    if let Some(word) =
        named_parameter(record, "MODIFIED_GEOMETRIC_TOLERANCE", 0).and_then(ValueExt::enumeration)
    {
        let words = pmi_words::limit_condition(word).unwrap_or(std::slice::from_ref(&word));
        modifiers.extend(
            words
                .iter()
                .copied()
                .filter_map(pmi_words::tolerance_modifier),
        );
    }
    if tolerance_target(record)
        .and_then(|target| exchange.records().get(target))
        .is_some_and(|target| target.partial("ALL_AROUND_SHAPE_ASPECT").is_some())
        && !modifiers.contains(&ToleranceModifier::AllAround)
    {
        modifiers.push(ToleranceModifier::AllAround);
    }
    Ok(modifiers)
}

fn tolerance_target(record: &RawRecord) -> Option<u64> {
    match named_parameter(record, "GEOMETRIC_TOLERANCE", 3).or_else(|| record.parameter(3))? {
        Value::Reference(id) => Some(*id),
        _ => None,
    }
}

fn modifier_values(
    value: &Value,
    output: &mut Vec<ToleranceModifier>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let _nested = ctx.enter_nested("step_pmi_modifier_walk")?;
    match value {
        // AP242 has no such enumerator; writers state the scope of the aspect by it.
        Value::Enumeration(word) if word.eq_ignore_ascii_case("all_around") => {
            output.push(ToleranceModifier::AllAround);
        }
        Value::Enumeration(word) => output.extend(pmi_words::tolerance_modifier(word)),
        Value::List(values) => {
            for value in values {
                modifier_values(value, output, ctx)?;
            }
        }
        Value::Typed(_, value) => modifier_values(value, output, ctx)?,
        _ => {}
    }
    Ok(())
}

struct CharacteristicValues {
    nominal: Option<PmiValue>,
    limits: Option<(PmiValue, PmiValue)>,
    limited: bool,
    modifiers: Vec<String>,
}

fn characteristic_values(
    exchange: &Exchange,
    geometry: &GeometryData,
    typed: &mut HashSet<u64>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeMap<u64, CharacteristicValues>, CodecError> {
    let mut result = BTreeMap::<u64, CharacteristicValues>::new();
    let mut conflicting_nominals = HashSet::new();
    let mut conflicting_limits = HashSet::new();
    for (id, record) in exchange.entities("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION") {
        let mut measurements = measure_context(geometry, id, losses);
        let Some(characteristic) = first_matching(record_values(record), ctx, |id| {
            exchange.records().get(id).is_some_and(|record| {
                record
                    .partials
                    .iter()
                    .any(|partial| is_dimension_name(&partial.name))
            })
        })?
        else {
            continue;
        };
        let representation = first_matching(record_values(record), ctx, |id| {
            exchange.records().get(id).is_some_and(|record| {
                record
                    .partials
                    .iter()
                    .any(|partial| partial.name == "SHAPE_DIMENSION_REPRESENTATION")
            })
        })?;
        let representation_items = representation
            .and_then(|id| exchange.records().get(id))
            .and_then(|record| {
                record
                    .partials
                    .iter()
                    .find(|partial| partial.name == "SHAPE_DIMENSION_REPRESENTATION")
                    .and_then(|partial| partial.parameters.get(1))
                    .and_then(ValueExt::list)
            });
        let parameters = representation_items
            .map_or(MeasureParameters::Record(record), MeasureParameters::Items);
        let mut modifiers = BTreeSet::new();
        let values = characteristic_measure_values(
            &parameters,
            exchange,
            &mut measurements,
            &mut modifiers,
            typed,
            ctx,
        )?;
        let mut nominals = Vec::new();
        let mut lower_limits = Vec::new();
        let mut upper_limits = Vec::new();
        let mut others = Vec::new();
        let mut limited = false;
        for NamedMeasure { name, value } in values {
            let role = name.as_deref().map(str::to_ascii_lowercase);
            limited |= matches!(role.as_deref(), Some("lower limit" | "upper limit"));
            let Some(value) = value else {
                continue;
            };
            match role.as_deref() {
                Some("nominal value") => nominals.push(value),
                Some("lower limit") => lower_limits.push(value),
                Some("upper limit") => upper_limits.push(value),
                _ => others.push(value),
            }
        }
        let nominal = match (nominals.as_slice(), others.as_slice()) {
            ([nominal], _) | ([], [nominal]) => Some(*nominal),
            ([], []) => None,
            ([], others) => {
                losses.push(StepLossCode::DimensionalUnnamedMeasureAmbiguous.note(format!(
                    "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION #{id} has {} unnamed measure values; the nominal is ambiguous",
                    others.len()
                )));
                None
            }
            (nominals, _) => {
                losses.push(StepLossCode::DimensionalNominalAmbiguous.note(format!(
                    "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION #{id} has {} nominal value measures; the nominal is ambiguous",
                    nominals.len()
                )));
                None
            }
        };
        let limits = match (lower_limits.as_slice(), upper_limits.as_slice()) {
            ([lower], [upper]) => Some((*lower, *upper)),
            ([], []) => None,
            (lower, upper) => {
                losses.push(StepLossCode::DimensionalLimitsOmitted.note(format!(
                    "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION #{id} has {} lower and {} upper limit measures; the limits are omitted",
                    lower.len(),
                    upper.len()
                )));
                None
            }
        };
        let modifiers: Vec<String> = modifiers.into_iter().collect();
        if nominal.is_some() || limited || !modifiers.is_empty() {
            let previous = result
                .entry(characteristic)
                .or_insert_with(|| CharacteristicValues {
                    nominal: None,
                    limits: None,
                    limited: false,
                    modifiers: Vec::new(),
                });
            previous.limited |= limited;
            if !conflicting_nominals.contains(&characteristic) {
                match (previous.nominal, nominal) {
                    (Some(old), Some(new)) if old != new => {
                        previous.nominal = None;
                        conflicting_nominals.insert(characteristic);
                        losses.push(StepLossCode::DimensionalNominalAmbiguous.note(format!(
                            "dimensional characteristic #{characteristic} has conflicting nominal values across representations"
                        )));
                    }
                    (None, Some(value)) => previous.nominal = Some(value),
                    _ => {}
                }
            }
            if !conflicting_limits.contains(&characteristic) {
                match (&previous.limits, &limits) {
                    (Some(old), Some(new)) if old != new => {
                        previous.limits = None;
                        conflicting_limits.insert(characteristic);
                        losses.push(StepLossCode::DimensionalLimitsOmitted.note(format!(
                            "dimensional characteristic #{characteristic} has conflicting limits across representations"
                        )));
                    }
                    (None, Some(_)) => previous.limits = limits,
                    _ => {}
                }
            }
            previous.modifiers.extend(modifiers);
            previous.modifiers.sort();
            previous.modifiers.dedup();
        }
    }
    Ok(result)
}

enum MeasureParameters<'a> {
    Items(&'a [Value]),
    Record(&'a RawRecord),
}

impl MeasureParameters<'_> {
    fn visit(
        &self,
        mut visitor: impl FnMut(&Value) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match self {
            Self::Items(items) => {
                for value in *items {
                    visitor(value)?;
                }
            }
            Self::Record(record) => {
                for value in record_values(record) {
                    visitor(value)?;
                }
            }
        }
        Ok(())
    }
}

struct NamedMeasure {
    name: Option<String>,
    value: Option<PmiValue>,
}

fn characteristic_measure_values(
    parameters: &MeasureParameters<'_>,
    exchange: &Exchange,
    measurements: &mut MeasureContext<'_>,
    modifiers: &mut BTreeSet<String>,
    typed: &mut HashSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<NamedMeasure>, CodecError> {
    let mut measure_ids = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut walk = CharacteristicWalk {
        exchange,
        visited: &mut visited,
        measure_ids: &mut measure_ids,
        modifiers,
        typed,
        losses: measurements.losses,
        ctx,
    };
    parameters.visit(|parameter| collect_measure_ids(parameter, &mut walk))?;
    let mut values = Vec::new();
    for id in measure_ids {
        let value = measure(&Value::Reference(id), exchange, measurements, ctx)?;
        let name = exchange
            .records()
            .get(id)
            .and_then(|record| measure_item_name(id, record, exchange, measurements.losses));
        values.push(NamedMeasure { name, value });
    }
    if values.iter().all(|item| item.value.is_none()) {
        parameters.visit(|parameter| {
            if let Some(value) = measure(parameter, exchange, measurements, ctx)? {
                values.push(NamedMeasure {
                    name: None,
                    value: Some(value),
                });
            }
            Ok(())
        })?;
    }
    Ok(values)
}

struct CharacteristicWalk<'a, 'ctx> {
    exchange: &'a Exchange,
    visited: &'a mut BTreeSet<u64>,
    measure_ids: &'a mut BTreeSet<u64>,
    modifiers: &'a mut BTreeSet<String>,
    typed: &'a mut HashSet<u64>,
    losses: &'a mut Vec<LossNote>,
    ctx: &'a DecodeContext<'ctx>,
}

fn collect_measure_ids(
    value: &Value,
    walk: &mut CharacteristicWalk<'_, '_>,
) -> Result<(), CodecError> {
    let _nested = walk.ctx.enter_nested("step_pmi_measure_id_walk")?;
    match value {
        Value::Reference(id) => {
            if !walk.visited.insert(*id) {
                return Ok(());
            }
            if let Some(record) = walk.exchange.records().get(*id) {
                if is_measure_record(record) {
                    walk.measure_ids.insert(*id);
                } else if let Some(partial) = record
                    .partials
                    .iter()
                    .find(|partial| partial.name == "DESCRIPTIVE_REPRESENTATION_ITEM")
                {
                    let simple = record.simple_name().is_some();
                    let name = if simple {
                        partial.parameters.first()
                    } else {
                        named_parameter(record, "REPRESENTATION_ITEM", 0)
                    };
                    let name = name.and_then(|value| {
                        decode_text(
                            walk.exchange,
                            value,
                            walk.losses,
                            *id,
                            "dimension modifier role",
                            StepLossCode::MetadataStringInvalid,
                        )
                    });
                    if name
                        .as_deref()
                        .is_some_and(|name| name.eq_ignore_ascii_case("dimensional note"))
                    {
                        let description = partial
                            .parameters
                            .get(usize::from(simple))
                            .and_then(|value| {
                                decode_text(
                                    walk.exchange,
                                    value,
                                    walk.losses,
                                    *id,
                                    "dimension modifier",
                                    StepLossCode::MetadataStringInvalid,
                                )
                            })
                            .filter(|value| !value.trim().is_empty());
                        if let Some(description) = description {
                            walk.modifiers.insert(description);
                            walk.typed.insert(*id);
                        } else {
                            walk.losses.push(
                                StepLossCode::PmiDimensionModifierUnresolved
                                    .note(format!("dimensional note #{id} has no modifier value")),
                            );
                        }
                    }
                } else if let Some(partial) = record
                    .partials
                    .iter()
                    .find(|partial| partial.name == "COMPOUND_REPRESENTATION_ITEM")
                {
                    let index = usize::from(record.simple_name().is_some());
                    if let Some(items) = partial.parameters.get(index) {
                        let mut complete = true;
                        let mut any = false;
                        for item in references(items, walk.ctx) {
                            let item = item?;
                            collect_measure_ids(&Value::Reference(item), walk)?;
                            complete &= walk.typed.contains(&item);
                            any = true;
                        }
                        if complete && any {
                            walk.typed.insert(*id);
                        }
                    }
                    for (param_index, parameter) in partial.parameters.iter().enumerate() {
                        if param_index != index {
                            collect_measure_ids(parameter, walk)?;
                        }
                    }
                } else {
                    for partial in &record.partials {
                        for parameter in &partial.parameters {
                            collect_measure_ids(parameter, walk)?;
                        }
                    }
                }
            }
        }
        Value::List(values) => {
            for value in values {
                collect_measure_ids(value, walk)?;
            }
        }
        Value::Typed(_, value) => collect_measure_ids(value, walk)?,
        _ => {}
    }
    Ok(())
}

fn measure_item_name(
    id: u64,
    record: &RawRecord,
    exchange: &Exchange,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    record
        .partials
        .iter()
        .find(|partial| partial.name == "REPRESENTATION_ITEM")
        .and_then(|partial| partial.parameters.first())
        .or_else(|| {
            record
                .partials
                .iter()
                .find(|partial| partial.name == "MEASURE_REPRESENTATION_ITEM")
                .and_then(|partial| partial.parameters.first())
        })
        .and_then(|value| {
            decode_text(
                exchange,
                value,
                losses,
                id,
                "measure item name",
                StepLossCode::MetadataStringInvalid,
            )
        })
        .filter(|name| !name.is_empty())
}

fn measure_context<'a>(
    geometry: &GeometryData,
    id: u64,
    losses: &'a mut Vec<LossNote>,
) -> MeasureContext<'a> {
    MeasureContext {
        length_scale: geometry.units.length([id]).get(),
        angle_scale: geometry.units.angle([id]).get(),
        losses,
        measured: BTreeMap::new(),
    }
}

fn measure(
    value: &Value,
    exchange: &Exchange,
    measurements: &mut MeasureContext<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<PmiValue>, CodecError> {
    measure_inner(value, exchange, &mut BTreeSet::new(), measurements, ctx)
}

fn measure_inner(
    value: &Value,
    exchange: &Exchange,
    active: &mut BTreeSet<u64>,
    measurements: &mut MeasureContext<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<PmiValue>, CodecError> {
    let _nested = ctx.enter_nested("step_pmi_measure_eval_walk")?;
    Ok(match value {
        Value::Integer(value) => cadmpeg_core::convert::f64_from_i64(*value)
            .and_then(|value| PmiValue::new(value, PmiQuantity::Ratio)),
        Value::Real(value) => PmiValue::new(value.get(), PmiQuantity::Ratio),
        Value::Typed(name, value) => value.number().and_then(|number| {
            PmiValue::new(
                if name.contains("LENGTH") {
                    number * measurements.length_scale
                } else if name.contains("ANGLE") {
                    number * measurements.angle_scale
                } else {
                    number
                },
                if name.contains("LENGTH") {
                    PmiQuantity::Length
                } else if name.contains("ANGLE") {
                    PmiQuantity::Angle
                } else {
                    PmiQuantity::Ratio
                },
            )
        }),
        Value::Reference(id) => {
            if let Some(measured) = measurements.measured.get(id) {
                return Ok(*measured);
            }
            if active.contains(id) {
                return Ok(None);
            }
            let Some(record) = exchange.records().get(*id) else {
                return Ok(None);
            };
            active.insert(*id);
            let mut quantity = None;
            for parameter in record
                .partials
                .iter()
                .flat_map(|partial| &partial.parameters)
            {
                quantity = measure_quantity(parameter, ctx)?;
                if quantity.is_some() {
                    break;
                }
            }
            let unit = record
                .partials
                .iter()
                .flat_map(|partial| &partial.parameters)
                .filter_map(Value::reference)
                .find_map(|unit| Some((unit, unit_quantity(exchange.records().get(unit)?)?)));
            let quantity = quantity.unwrap_or_else(|| {
                if record
                    .partials
                    .iter()
                    .any(|partial| partial.name.contains("LENGTH"))
                {
                    PmiQuantity::Length
                } else if record
                    .partials
                    .iter()
                    .any(|partial| partial.name.contains("ANGLE"))
                {
                    PmiQuantity::Angle
                } else {
                    unit.map_or(PmiQuantity::Ratio, |(_, quantity)| quantity)
                }
            });
            let unit = unit.map(|(unit, _)| unit);
            let scale = match quantity {
                PmiQuantity::Length => {
                    let resolved = match unit {
                        Some(unit) => super::geometry::unit_scale_mm(
                            unit,
                            exchange,
                            &mut BTreeSet::new(),
                            ctx,
                        )?,
                        None => None,
                    };
                    if let Some(scale) = resolved {
                        scale.get()
                    } else {
                        let message = match unit {
                            Some(unit) => format!(
                                "PMI length measure #{id} unit #{unit} scale did not resolve; the document length scale was used"
                            ),
                            None => format!(
                                "PMI length measure #{id} has no unit reference; the document length scale was used"
                            ),
                        };
                        measurements
                            .losses
                            .push(StepLossCode::PmiLengthUnitUnresolved.note(message));
                        measurements.length_scale
                    }
                }
                PmiQuantity::Angle => {
                    let resolved = match unit {
                        Some(unit) => super::geometry::unit_scale_radians(
                            unit,
                            exchange,
                            &mut BTreeSet::new(),
                            ctx,
                        )?,
                        None => None,
                    };
                    if let Some(scale) = resolved {
                        scale.get()
                    } else {
                        let message = match unit {
                            Some(unit) => format!(
                                "PMI angle measure #{id} unit #{unit} scale did not resolve; the document plane-angle scale was used"
                            ),
                            None => format!(
                                "PMI angle measure #{id} has no unit reference; the document plane-angle scale was used"
                            ),
                        };
                        measurements
                            .losses
                            .push(StepLossCode::PmiAngleUnitUnresolved.note(message));
                        measurements.angle_scale
                    }
                }
                PmiQuantity::Ratio | PmiQuantity::Area => 1.0,
            };
            let mut result = None;
            for parameter in record
                .partials
                .iter()
                .flat_map(|partial| &partial.parameters)
            {
                result = ValueExt::typed_number(parameter)
                    .and_then(|number| PmiValue::new(number * scale, quantity));
                if result.is_none() {
                    result = measure_inner(parameter, exchange, active, measurements, ctx)?;
                }
                if result.is_some() {
                    break;
                }
            }
            active.remove(id);
            measurements.measured.insert(*id, result);
            result
        }
        Value::List(values) => {
            let mut result = None;
            for value in values {
                result = measure_inner(value, exchange, active, measurements, ctx)?;
                if result.is_some() {
                    break;
                }
            }
            result
        }
        _ => None,
    })
}

/// The quantity of a length or plane angle unit.
fn unit_quantity(unit: &RawRecord) -> Option<PmiQuantity> {
    if unit.partial("LENGTH_UNIT").is_some() {
        Some(PmiQuantity::Length)
    } else if unit.partial("PLANE_ANGLE_UNIT").is_some() {
        Some(PmiQuantity::Angle)
    } else {
        None
    }
}

fn measure_quantity(
    value: &Value,
    ctx: &DecodeContext<'_>,
) -> Result<Option<PmiQuantity>, CodecError> {
    let _depth = ctx.enter_nested("step_pmi_measure_quantity_walk")?;
    Ok(match value {
        Value::Typed(name, value) => {
            if name.contains("LENGTH") {
                Some(PmiQuantity::Length)
            } else if name.contains("ANGLE") {
                Some(PmiQuantity::Angle)
            } else if name.contains("RATIO") {
                Some(PmiQuantity::Ratio)
            } else {
                measure_quantity(value, ctx)?
            }
        }
        Value::List(values) => {
            let mut quantity = None;
            for value in values {
                quantity = measure_quantity(value, ctx)?;
                if quantity.is_some() {
                    break;
                }
            }
            quantity
        }
        _ => None,
    })
}

#[cfg(test)]
pub(crate) mod tests;
