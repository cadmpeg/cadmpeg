// SPDX-License-Identifier: Apache-2.0
//! Geometric validation-property decoding into declared measures, and the
//! material properties of parts.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{DeclaredMeasureId, IdentityKey, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};
use cadmpeg_ir::unknown::part::Cause;

use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::decode_text;
use super::geometry::GeometryData;
use super::topology::TopologyData;
use super::StageOutcome;
use super::{RecordExt, ValueExt};

#[derive(Clone, Copy)]
enum Stated {
    Volume(f64),
    SolidArea(f64),
    WettedArea(f64),
    SolidCentroid([f64; 3]),
    SheetArea(f64),
    SheetCentroid([f64; 3]),
}

#[derive(Clone, Copy)]
pub(super) struct ValidationSources<'a> {
    pub(super) input: &'a [u8],
    pub(super) exchange: &'a Exchange,
    pub(super) geometry: &'a GeometryData,
    pub(super) topology: &'a TopologyData,
    pub(super) definitions_by_shape: &'a BTreeMap<u64, ProductDefinitionId>,
}

pub(super) fn decode(
    sources: ValidationSources<'_>,
    aspects: &mut super::pmi::Aspects<'_>,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
    compared_counts: &Claims,
) -> Result<StageOutcome<()>, CodecError> {
    let ValidationSources {
        input,
        exchange,
        geometry,
        topology,
        definitions_by_shape,
    } = sources;
    if !exchange.has_entity("PROPERTY_DEFINITION") {
        let mut losses = Vec::new();
        quality_reports::check_exchange(exchange, &mut losses);
        return Ok(StageOutcome {
            value: (),
            claims: Claims::default(),
            notes: Vec::new(),
            losses,
        });
    }
    if !exchange.has_entity("PROPERTY_DEFINITION_REPRESENTATION") {
        let (claims, losses) = materials::decode(exchange, definitions_by_shape, ir, ctx)?;
        return Ok(StageOutcome {
            value: (),
            claims: claims.into(),
            notes: Vec::new(),
            losses,
        });
    }
    let mut losses = Vec::new();
    let mut representations = BTreeMap::new();
    for (&id, record) in exchange.records() {
        let Some(representation_items) = super::representation::items(record) else {
            continue;
        };
        let items: BTreeSet<u64> = representation_items.collect();
        if !items.is_empty() {
            representations.insert(id, items);
        }
    }
    let mut properties = BTreeMap::new();
    let mut property_definitions = BTreeMap::new();
    for (id, record) in exchange.entities("PROPERTY_DEFINITION") {
        let Some(property) = record.partial("PROPERTY_DEFINITION") else {
            continue;
        };
        let definition = property.parameters.get(2).and_then(ValueExt::reference);
        if let Some(definition) = definition {
            property_definitions.insert(id, definition);
        }
        let name = property.parameters.first().and_then(|value| {
            decode_text(
                exchange,
                value,
                &mut losses,
                id,
                "validation property name",
                StepLossCode::MetadataStringInvalid,
            )
        });
        let Some(name) = name else {
            continue;
        };
        if name.eq_ignore_ascii_case("geometric validation property") {
            let description = property.parameters.get(1).and_then(|value| {
                decode_text(
                    exchange,
                    value,
                    &mut losses,
                    id,
                    "validation property description",
                    StepLossCode::MetadataStringInvalid,
                )
            });
            properties.insert(id, (description, definition));
        }
    }
    let (sdr_items, sdr_claims) =
        sdr_aspect_items(exchange, &property_definitions, &representations);
    let target_sources = TargetSources {
        exchange,
        topology,
        definitions_by_shape,
        sdr_items: &sdr_items,
    };
    let mut resolved_targets: BTreeMap<u64, DeclaredTarget> = BTreeMap::new();
    let mut aspect_claims_by_definition: BTreeMap<u64, HashSet<u64>> = BTreeMap::new();
    let mut measures = BTreeMap::new();
    let mut typed = HashSet::new();
    let mut validation_points = BTreeSet::new();
    let mut validation_representations = BTreeSet::new();
    let mut given_up_items = BTreeSet::new();
    let mut unsupported_points = BTreeMap::new();

    for (relation_id, relation) in exchange.entities("PROPERTY_DEFINITION_REPRESENTATION") {
        let Some(relation) = relation.partial("PROPERTY_DEFINITION_REPRESENTATION") else {
            continue;
        };
        let Some(property_id) = relation.parameters.first().and_then(ValueExt::reference) else {
            continue;
        };
        let Some((description, definition)) = properties.get(&property_id) else {
            continue;
        };
        let Some(representation_id) = relation.parameters.get(1).and_then(ValueExt::reference)
        else {
            continue;
        };
        let Some(item_ids) = representations.get(&representation_id) else {
            continue;
        };
        validation_representations.insert(representation_id);
        let target = match *definition {
            None => DeclaredTarget::Unresolved,
            Some(definition) => {
                if let Some(target) = resolved_targets.get(&definition) {
                    target.clone()
                } else {
                    let (target, aspect_claims) =
                        resolve_target(definition, target_sources, aspects, &mut losses, ctx)?;
                    resolved_targets.insert(definition, target.clone());
                    if !matches!(target, DeclaredTarget::Unresolved) && !aspect_claims.is_empty() {
                        aspect_claims_by_definition.insert(definition, aspect_claims);
                    }
                    target
                }
            }
        };
        for &item_id in item_ids {
            if given_up_items.contains(&item_id) || compared_counts.contains(item_id) {
                continue;
            }
            let Some(item) = exchange.records().get(item_id) else {
                continue;
            };
            if item.partial("CARTESIAN_POINT").is_some() {
                validation_points.insert(item_id);
            }
            let scale = geometry.units.length([item_id, representation_id]).get();
            let Some(stated) = stated(item_id, item, exchange, &mut losses) else {
                let why = StepLossCode::ValidationItemUnsupported.note(format!(
                    "geometric validation property #{property_id} has unsupported item #{item_id}"
                ));
                if item.partial("CARTESIAN_POINT").is_some() {
                    unsupported_points.insert(item_id, why);
                } else {
                    exchange.lost().give_up_for(item_id, Cause::Undecoded, &why);
                }
                given_up_items.insert(item_id);
                continue;
            };
            let Some((quantity, precision)) =
                scaled(input, stated, item_id, item, exchange, scale, ctx)?
            else {
                given_up_items.insert(item_id);
                continue;
            };
            for id in [property_id, relation_id, representation_id, item_id] {
                typed.insert(id);
            }
            if let Some(definition_id) = definition {
                if !matches!(target, DeclaredTarget::Unresolved) {
                    if let Some(claims) = sdr_claims.get(definition_id) {
                        typed.extend(claims.iter().copied());
                    }
                    if let Some(claims) = aspect_claims_by_definition.get(definition_id) {
                        typed.extend(claims.iter().copied());
                    }
                }
            }
            if let Some(unit) = measure_unit(item) {
                collect_unit_records(unit, exchange, &mut typed);
            }
            let id = DeclaredMeasureId::from(ids::data(
                kind!("declared_measure"),
                IdentityKey::from(property_id).dash(item_id),
            ));
            let mut measure = DeclaredMeasure::new(id.clone(), target.clone(), quantity)
                .with_basis(MeasureBasis::Validation);
            if let Some(precision) = precision.and_then(NonNegativeReal::new) {
                measure = measure.with_precision(precision);
            }
            if let Some(description) = description {
                measure = measure.with_label(description.clone());
            }
            measures.insert(id, measure);
        }
    }
    ir.model.declared_measures.extend(measures.into_values());
    ir.model
        .declared_measures
        .sort_by(|left, right| left.id.cmp(&right.id));
    let mut referenced_validation_points = BTreeSet::new();
    if !validation_points.is_empty() {
        for (&record_id, record) in exchange.records() {
            if validation_representations.contains(&record_id) {
                continue;
            }
            for value in record
                .partials
                .iter()
                .flat_map(|partial| &partial.parameters)
            {
                super::reference::each_entity(
                    value,
                    ctx,
                    "step_validation_reference_walk",
                    |id| {
                        if validation_points.contains(&id) {
                            referenced_validation_points.insert(id);
                        }
                    },
                )?;
            }
        }
    }
    let mut removed_points = BTreeSet::new();
    ir.geometry.points.retain(|point| {
        let Some(id) = super::step_instance_id(point.id.as_str()) else {
            return true;
        };
        let retained =
            !validation_points.contains(&id) || referenced_validation_points.contains(&id);
        if !retained {
            removed_points.insert(point.id.as_str().to_owned());
            if let Some(why) = unsupported_points.remove(&id) {
                exchange.lost().give_up_for(id, Cause::Undecoded, &why);
            }
        }
        retained
    });
    losses.extend(unsupported_points.into_values());
    ir.model.attributes.retain(|attribute| {
        !matches!(&attribute.target.entity, AttributeTarget::Point(point) if removed_points.contains(point.as_str()))
    });
    let (material_claims, mut material_losses) =
        materials::decode(exchange, definitions_by_shape, ir, ctx)?;
    typed.extend(material_claims);
    losses.append(&mut material_losses);
    quality_reports::check_exchange(exchange, &mut losses);
    Ok(StageOutcome {
        value: (),
        claims: typed.into(),
        notes: Vec::new(),
        losses,
    })
}

fn sdr_aspect_items(
    exchange: &Exchange,
    property_definitions: &BTreeMap<u64, u64>,
    representations: &BTreeMap<u64, BTreeSet<u64>>,
) -> (BTreeMap<u64, BTreeSet<u64>>, BTreeMap<u64, BTreeSet<u64>>) {
    let mut items = BTreeMap::<u64, BTreeSet<u64>>::new();
    let mut claims = BTreeMap::<u64, BTreeSet<u64>>::new();
    for (sdr_id, record) in exchange.entities("SHAPE_DEFINITION_REPRESENTATION") {
        let Some(relation) = record
            .partial("PROPERTY_DEFINITION_REPRESENTATION")
            .or_else(|| record.partial("SHAPE_DEFINITION_REPRESENTATION"))
        else {
            continue;
        };
        let Some(property_id) = relation.parameters.first().and_then(ValueExt::reference) else {
            continue;
        };
        let Some(&aspect) = property_definitions.get(&property_id) else {
            continue;
        };
        let Some(representation) = relation
            .parameters
            .get(1)
            .and_then(ValueExt::reference)
            .and_then(|representation| representations.get(&representation))
        else {
            continue;
        };
        items
            .entry(aspect)
            .or_default()
            .extend(representation.iter().copied());
        claims
            .entry(aspect)
            .or_default()
            .extend([aspect, property_id, sdr_id]);
    }
    (items, claims)
}

fn is_placement_record(exchange: &Exchange, id: u64) -> bool {
    exchange.records().get(id).is_some_and(|record| {
        record.partial("AXIS2_PLACEMENT_3D").is_some()
            || record.partial("AXIS2_PLACEMENT_2D").is_some()
    })
}

#[derive(Clone, Copy)]
struct TargetSources<'a> {
    exchange: &'a Exchange,
    topology: &'a TopologyData,
    definitions_by_shape: &'a BTreeMap<u64, ProductDefinitionId>,
    sdr_items: &'a BTreeMap<u64, BTreeSet<u64>>,
}

fn resolve_target(
    definition: u64,
    sources: TargetSources<'_>,
    aspects: &mut super::pmi::Aspects<'_>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<(DeclaredTarget, HashSet<u64>), CodecError> {
    let TargetSources {
        exchange,
        topology,
        definitions_by_shape,
        sdr_items,
    } = sources;
    let Some(record) = exchange.records().get(definition) else {
        return Ok((DeclaredTarget::Unresolved, HashSet::new()));
    };
    if record.partial("PRODUCT_DEFINITION_SHAPE").is_some() {
        let target = definitions_by_shape.get(&definition).map_or(
            DeclaredTarget::Unresolved,
            |definition| DeclaredTarget::Definition {
                definition: definition.clone(),
            },
        );
        return Ok((target, HashSet::new()));
    }
    if !aspects.is_aspect(definition) {
        return Ok((DeclaredTarget::Unresolved, HashSet::new()));
    }
    let mut bodies = BTreeSet::new();
    if let Some(items) = sdr_items.get(&definition) {
        for &item in items {
            if is_placement_record(exchange, item) {
                continue;
            }
            let Some(item_bodies) = topology.body_by_root.get(&item) else {
                return Ok((DeclaredTarget::Unresolved, HashSet::new()));
            };
            bodies.extend(item_bodies.iter().cloned());
        }
    }
    let has_sdr = !bodies.is_empty();
    let members = aspects.members(definition, ctx)?;
    let (claims, aspect_losses) = aspects.take_outcome();
    losses.extend(aspect_losses);
    let only_own_aspect =
        has_sdr && members.targets.is_empty() && members.unresolved.as_slice() == [definition];
    if !only_own_aspect
        && members
            .unresolved
            .iter()
            .any(|&id| !is_placement_record(exchange, id))
    {
        return Ok((DeclaredTarget::Unresolved, HashSet::new()));
    }
    for target in members.targets {
        match target.entity {
            super::source_entities::SourceEntity::Body(body) => {
                bodies.insert(body);
            }
            _ => return Ok((DeclaredTarget::Unresolved, HashSet::new())),
        }
    }
    if bodies.is_empty() {
        return Ok((DeclaredTarget::Unresolved, HashSet::new()));
    }
    Ok((
        DeclaredTarget::Bodies {
            bodies: bodies.into_iter().collect(),
        },
        claims,
    ))
}

fn stated(
    id: u64,
    record: &RawRecord,
    exchange: &Exchange,
    losses: &mut Vec<LossNote>,
) -> Option<Stated> {
    let name = item_name(record)
        .and_then(|value| {
            decode_text(
                exchange,
                value,
                losses,
                id,
                "validation item name",
                StepLossCode::MetadataStringInvalid,
            )
        })?
        .to_ascii_lowercase();
    if let Some(point) = record.partial("CARTESIAN_POINT") {
        let coordinates = if record.simple_name() == Some("CARTESIAN_POINT") {
            point.parameters.get(1)
        } else {
            point.parameters.first()
        };
        let values = coordinates.and_then(ValueExt::list)?;
        let [x, y, z] = values else {
            return None;
        };
        let coordinates = [x.number()?, y.number()?, z.number()?];
        return match name.as_str() {
            "centre point" => Some(Stated::SolidCentroid(coordinates)),
            "surface centre point" => Some(Stated::SheetCentroid(coordinates)),
            _ => None,
        };
    }
    record.partial("MEASURE_REPRESENTATION_ITEM")?;
    let (kind, value) = record
        .partials
        .iter()
        .flat_map(|partial| partial.parameters.iter())
        .find_map(area_or_volume_measure)?;
    match (kind, name.as_str()) {
        ("VOLUME_MEASURE", "volume measure") => Some(Stated::Volume(value)),
        ("AREA_MEASURE", "surface area measure") => Some(Stated::SolidArea(value)),
        ("AREA_MEASURE", "wetted area measure") => Some(Stated::WettedArea(value)),
        ("AREA_MEASURE", "independent surface area measure") => Some(Stated::SheetArea(value)),
        _ => None,
    }
}

fn item_name(record: &RawRecord) -> Option<&Value> {
    [
        "REPRESENTATION_ITEM",
        "MEASURE_REPRESENTATION_ITEM",
        "CARTESIAN_POINT",
    ]
    .into_iter()
    .find_map(|name| record.partial(name))
    .and_then(|partial| partial.parameters.first())
}

/// Decimal place power (`exponent - fractional_digits`) of a Part 21 real
/// literal; half a unit in that last stored digit is `0.5 * 10^power`.
fn real_literal_power(literal: &str) -> Option<i32> {
    let literal = literal.trim();
    let unsigned = literal.strip_prefix(['+', '-']).unwrap_or(literal);
    let (mantissa, exponent) = match unsigned.split_once(['E', 'e']) {
        Some((mantissa, exponent)) => (mantissa, exponent.parse::<i32>().ok()?),
        None => (unsigned, 0),
    };
    let (whole, fraction) = mantissa.split_once('.')?;
    if (whole.is_empty() && fraction.is_empty())
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let digits = i32::try_from(fraction.len()).ok()?;
    exponent.checked_sub(digits)
}

fn power_to_precision(power: i32) -> Option<f64> {
    let precision = 0.5 * 10_f64.powi(power);
    (precision.is_finite() && precision > 0.0).then_some(precision)
}

fn item_literal_precision(
    input: &[u8],
    record: &RawRecord,
    stated: Stated,
    ctx: &DecodeContext<'_>,
) -> Option<f64> {
    use cadmpeg_ir::part21::lex::{Lexer, LiteralAdmission, Token, TokenKind};

    let raw = input.get(record.span.clone())?;
    let mut lexer = Lexer::new(raw, ctx);
    lexer.set_literal_admission(LiteralAdmission::Metadata);
    let mut tokens: Vec<Token> = Vec::new();
    while let Some(token) = lexer.next_token().ok()? {
        tokens.push(token);
    }
    let real_power = |token: &Token| -> Option<i32> {
        if !matches!(token.kind, TokenKind::Real(_)) {
            return None;
        }
        real_literal_power(std::str::from_utf8(raw.get(token.span.clone())?).ok()?)
    };
    match stated {
        Stated::Volume(_) | Stated::SolidArea(_) | Stated::WettedArea(_) | Stated::SheetArea(_) => {
            let tag = if matches!(stated, Stated::Volume(_)) {
                "VOLUME_MEASURE"
            } else {
                "AREA_MEASURE"
            };
            let power = tokens.windows(4).find_map(|window| {
                if matches!(&window[0].kind, TokenKind::Name(name) if name.eq_ignore_ascii_case(tag))
                    && matches!(window[1].kind, TokenKind::LParen)
                    && matches!(window[3].kind, TokenKind::RParen)
                {
                    real_power(&window[2])
                } else {
                    None
                }
            })?;
            power_to_precision(power)
        }
        Stated::SolidCentroid(_) | Stated::SheetCentroid(_) => {
            let start = tokens.iter().position(|token| {
                matches!(&token.kind, TokenKind::Name(name) if name.eq_ignore_ascii_case("CARTESIAN_POINT"))
            })?;
            if !matches!(
                tokens.get(start + 1).map(|token| &token.kind),
                Some(TokenKind::LParen)
            ) {
                return None;
            }
            let mut depth = 1usize;
            let mut common_power: Option<i32> = None;
            let mut count = 0usize;
            for token in &tokens[start + 2..] {
                match token.kind {
                    TokenKind::LParen => depth += 1,
                    TokenKind::RParen => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    TokenKind::Real(_) if depth == 2 => {
                        let power = real_power(token)?;
                        match common_power {
                            None => common_power = Some(power),
                            Some(expected) if expected == power => {}
                            Some(_) => return None,
                        }
                        count += 1;
                    }
                    _ => {}
                }
            }
            (count > 0)
                .then_some(common_power)
                .flatten()
                .and_then(power_to_precision)
        }
    }
}

fn scaled(
    input: &[u8],
    stated: Stated,
    id: u64,
    record: &RawRecord,
    exchange: &Exchange,
    length_scale: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(DeclaredQuantity, Option<f64>)>, CodecError> {
    let literal_precision = item_literal_precision(input, record, stated, ctx);
    let give_up_non_finite = |what: &str| {
        exchange.lost().give_up(
            id,
            Cause::Unreadable,
            format!("validation {what} #{id} is not finite after unit conversion"),
        );
    };
    let point = |[x, y, z]: [f64; 3]| {
        let value = FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            x * length_scale,
            y * length_scale,
            z * length_scale,
        ));
        if value.is_none() {
            give_up_non_finite("point");
        }
        value
    };
    let point_precision = literal_precision.map(|precision| precision * length_scale);
    let measure =
        |value: f64, kind: &str| -> Result<Option<(FiniteReal, Option<f64>)>, CodecError> {
            let Some(scale) = measure_scale(id, record, exchange, kind, ctx)? else {
                return Ok(None);
            };
            let Some(value) = FiniteReal::new(value * scale) else {
                give_up_non_finite("measure");
                return Ok(None);
            };
            Ok(Some((
                value,
                literal_precision.map(|precision| precision * scale),
            )))
        };
    Ok(match stated {
        Stated::Volume(value) => measure(value, "VOLUME_MEASURE")?
            .map(|(value, precision)| (DeclaredQuantity::Volume { value }, precision)),
        Stated::SolidArea(value) => measure(value, "AREA_MEASURE")?
            .map(|(value, precision)| (DeclaredQuantity::SolidArea { value }, precision)),
        Stated::WettedArea(value) => measure(value, "AREA_MEASURE")?
            .map(|(value, precision)| (DeclaredQuantity::WettedArea { value }, precision)),
        Stated::SheetArea(value) => measure(value, "AREA_MEASURE")?
            .map(|(value, precision)| (DeclaredQuantity::SheetArea { value }, precision)),
        Stated::SolidCentroid(value) => {
            point(value).map(|value| (DeclaredQuantity::SolidCentroid { value }, point_precision))
        }
        Stated::SheetCentroid(value) => {
            point(value).map(|value| (DeclaredQuantity::SheetCentroid { value }, point_precision))
        }
    })
}

fn measure_scale(
    id: u64,
    record: &RawRecord,
    exchange: &Exchange,
    kind: &str,
    ctx: &DecodeContext<'_>,
) -> Result<Option<f64>, CodecError> {
    let resolved = measure_unit(record)
        .and_then(|unit| exchange.records().get(unit))
        .and_then(derived_unit_elements)
        .and_then(ValueExt::list);
    let resolved = if let Some(elements) = resolved {
        let mut scale = Some(1.0);
        let mut dimension = 0.0;
        for element in elements {
            let fields = (|| {
                let element = exchange.records().get(element.reference()?)?;
                let element = element.partial("DERIVED_UNIT_ELEMENT")?;
                Some((
                    element.parameters.first()?.reference()?,
                    element.parameters.get(1)?.number()?,
                ))
            })();
            let Some((base, exponent)) = fields else {
                scale = None;
                break;
            };
            let Some(base) =
                super::geometry::unit_scale_mm(base, exchange, &mut BTreeSet::new(), ctx)?
            else {
                scale = None;
                break;
            };
            dimension += exponent;
            scale = scale.map(|scale| scale * base.get().powf(exponent));
        }
        scale.filter(|scale| {
            dimension == if kind == "AREA_MEASURE" { 2.0 } else { 3.0 }
                && scale.is_finite()
                && *scale > 0.0
        })
    } else {
        None
    };
    match resolved {
        Some(scale) => Ok(Some(scale)),
        None => {
            exchange.lost().give_up(
                id,
                Cause::Undecoded,
                format!(
                    "geometric validation {kind} measure #{id} unit scale did not resolve; the quantity is not compared",
                ),
            );
            Ok(None)
        }
    }
}

fn area_or_volume_measure(value: &Value) -> Option<(&str, f64)> {
    match value {
        Value::Typed(kind, value) if matches!(kind.as_str(), "AREA_MEASURE" | "VOLUME_MEASURE") => {
            Some((kind.as_str(), value.number()?))
        }
        Value::Typed(_, value) => area_or_volume_measure(value),
        Value::List(values) => values.iter().find_map(area_or_volume_measure),
        _ => None,
    }
}

fn measure_unit(record: &RawRecord) -> Option<u64> {
    record
        .partial("MEASURE_WITH_UNIT")
        .and_then(|partial| {
            partial
                .parameters
                .iter()
                .rev()
                .find_map(ValueExt::reference)
        })
        .or_else(|| {
            record
                .partial("MEASURE_REPRESENTATION_ITEM")
                .and_then(|partial| partial.parameters.get(2))
                .and_then(ValueExt::reference)
        })
}

fn derived_unit_elements(record: &RawRecord) -> Option<&Value> {
    super::first_partial(record, &["DERIVED_UNIT", "AREA_UNIT", "VOLUME_UNIT"])
        .and_then(|partial| partial.parameters.first())
}

fn collect_unit_records(id: u64, exchange: &Exchange, typed: &mut HashSet<u64>) {
    typed.insert(id);
    let Some(record) = exchange.records().get(id) else {
        return;
    };
    let Some(elements) = derived_unit_elements(record).and_then(ValueExt::list) else {
        return;
    };
    for element in elements.iter().filter_map(ValueExt::reference) {
        typed.insert(element);
        if let Some(base) = exchange
            .records()
            .get(element)
            .and_then(|record| record.partial("DERIVED_UNIT_ELEMENT"))
            .and_then(|record| record.parameters.first())
            .and_then(ValueExt::reference)
        {
            typed.insert(base);
        }
    }
}

mod materials;

#[cfg(test)]
mod ap242_rules;
#[cfg(test)]
mod ap242_rules_tests;
mod quality_reports;
#[cfg(test)]
mod quality_reports_tests;
#[cfg(test)]
mod tests;
