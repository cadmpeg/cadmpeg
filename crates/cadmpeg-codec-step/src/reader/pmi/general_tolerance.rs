// SPDX-License-Identifier: Apache-2.0
//! Product-scoped general tolerance rules and dimension inheritance.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_check::validate::PmiContexts;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::pmi::{PmiDefinition, PmiQuantity};
use cadmpeg_ir::products::{AngularGeneral, GeneralTolerance, LinearGeneral};
use cadmpeg_ir::report::loss::LossNote;

use super::annotations::Annotations;
use super::{measure, measure_context, MeasureContext};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};
use crate::pmi_words;
use crate::reader::geometry::GeometryData;
use crate::reader::{named_parameter, representation, string_text, RecordExt, ValueExt};

/// Product definitions whose general tolerance definitions were ambiguous or
/// conflicting and therefore refused (fail-closed).
pub(super) struct DecodedGeneralTolerances {
    ambiguous: BTreeSet<ProductDefinitionId>,
    decimals_by_dimension: BTreeMap<u64, u8>,
}

/// Whether `exchange` contains any `PROPERTY_DEFINITION` named
/// `general tolerance` or `general tolerance decimals`.
pub(super) fn has_properties(exchange: &Exchange) -> bool {
    exchange
        .entities("PROPERTY_DEFINITION")
        .any(|(id, record)| {
            property_name(exchange, id, record)
                .is_some_and(|name| pmi_words::is_general_tolerance_property(&name))
        })
}

fn property_name(exchange: &Exchange, id: u64, record: &RawRecord) -> Option<String> {
    let name = named_parameter(record, "PROPERTY_DEFINITION", 0)?;
    string_text(exchange, name, id, "property").ok().flatten()
}

fn item_name(exchange: &Exchange, id: u64, record: &RawRecord) -> Option<String> {
    let value = named_parameter(record, "REPRESENTATION_ITEM", 0).or_else(|| {
        record
            .simple_name()
            .and_then(|_| record.parameters().first())
    })?;
    string_text(exchange, value, id, "representation item")
        .ok()
        .flatten()
}

fn compound_items(record: &RawRecord) -> Option<&[Value]> {
    let value = named_parameter(record, "COMPOUND_REPRESENTATION_ITEM", 1).or_else(|| {
        record
            .simple_name()
            .filter(|name| *name == "COMPOUND_REPRESENTATION_ITEM")
            .and_then(|_| record.parameter(1))
    })?;
    match value {
        Value::Typed(_, inner) => inner.list(),
        Value::List(items) => Some(items),
        _ => None,
    }
}

fn integer_item_value(record: &RawRecord) -> Option<i64> {
    let value = named_parameter(record, "INTEGER_REPRESENTATION_ITEM", 1).or_else(|| {
        record
            .simple_name()
            .filter(|name| *name == "INTEGER_REPRESENTATION_ITEM")
            .and_then(|_| record.parameter(1))
    })?;
    match value {
        Value::Integer(n) => Some(*n),
        _ => None,
    }
}

fn descriptive_item_value(exchange: &Exchange, id: u64, record: &RawRecord) -> Option<String> {
    let value = named_parameter(record, "DESCRIPTIVE_REPRESENTATION_ITEM", 1).or_else(|| {
        record
            .simple_name()
            .filter(|name| *name == "DESCRIPTIVE_REPRESENTATION_ITEM")
            .and_then(|_| record.parameter(1))
    })?;
    string_text(exchange, value, id, "descriptive item")
        .ok()
        .flatten()
}

type PropertyEntry = (u64, Vec<(u64, Option<u64>)>);

pub(super) struct Reader<'a> {
    pub(super) exchange: &'a Exchange,
    pub(super) geometry: &'a GeometryData,
    pub(super) by_shape: &'a BTreeMap<u64, ProductDefinitionId>,
    pub(super) by_definition: &'a BTreeMap<u64, ProductDefinitionId>,
    pub(super) typed: &'a mut HashSet<u64>,
    pub(super) losses: &'a mut Vec<LossNote>,
}

impl Reader<'_> {
    /// Decodes product-scoped `'general tolerance'` properties onto their owning
    /// `ProductDefinition` records and collects per-dimension `'general tolerance
    /// decimals'` lookup keys. Conflicting or duplicate rules on one definition
    /// fail closed with a warning naming the affected definition.
    pub(super) fn read(
        self,
        ir: &mut CadIr,
        ctx: &DecodeContext<'_>,
    ) -> Result<DecodedGeneralTolerances, CodecError> {
        let Self {
            exchange,
            geometry,
            by_shape,
            by_definition,
            typed,
            losses,
        } = self;
        let mut ambiguous = BTreeSet::new();
        let mut decimals_by_dimension = BTreeMap::new();
        if !exchange.has_entity("PROPERTY_DEFINITION") {
            return Ok(DecodedGeneralTolerances {
                ambiguous,
                decimals_by_dimension,
            });
        }
        let relations = representation::of_properties(exchange);
        let mut by_product: BTreeMap<ProductDefinitionId, Vec<PropertyEntry>> = BTreeMap::new();
        let mut read_property_ids = BTreeMap::<u64, String>::new();

        for (prop_id, record) in exchange.entities("PROPERTY_DEFINITION") {
            let Some(name) = property_name(exchange, prop_id, record) else {
                continue;
            };
            let owner =
                named_parameter(record, "PROPERTY_DEFINITION", 2).and_then(ValueExt::reference);
            if name
                .trim()
                .eq_ignore_ascii_case(pmi_words::GENERAL_TOLERANCE_DECIMALS)
            {
                let Some(dim_id) = owner else {
                    continue;
                };
                let listed = relations.get(&prop_id).map_or(&[][..], Vec::as_slice);
                let reps: BTreeSet<_> = listed.iter().map(|(_, rep)| *rep).collect();
                let [Some(rep_id)] = reps.into_iter().collect::<Vec<_>>()[..] else {
                    continue;
                };
                let Some((item_id, item_rec)) = representation::single_item(exchange, rep_id)
                else {
                    continue;
                };
                if let Some(value) = integer_item_value(item_rec).and_then(|v| u8::try_from(v).ok())
                {
                    decimals_by_dimension.insert(dim_id, value);
                    typed.extend([prop_id, rep_id, item_id]);
                    typed.extend(listed.iter().map(|(rel, _)| *rel));
                }
                continue;
            }
            if !name
                .trim()
                .eq_ignore_ascii_case(pmi_words::GENERAL_TOLERANCE)
            {
                continue;
            }
            let Some(product_id) =
                owner.and_then(|o| by_shape.get(&o).or_else(|| by_definition.get(&o)).cloned())
            else {
                continue;
            };
            let listed = relations
                .get(&prop_id)
                .map_or(&[][..], Vec::as_slice)
                .to_vec();
            by_product
                .entry(product_id)
                .or_default()
                .push((prop_id, listed));
        }

        for (product_id, props) in by_product {
            if props.len() > 1 {
                let ids = props
                    .iter()
                    .map(|(id, _)| format!("#{id}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                losses.push(StepLossCode::DecodeWarning.note(format!(
                "product definition {product_id} has multiple conflicting general tolerance properties ({ids}); no general tolerance is applied"
            )));
                ambiguous.insert(product_id);
                continue;
            }
            let (prop_id, listed) = &props[0];
            let reps: BTreeSet<_> = listed.iter().map(|(_, rep)| *rep).collect();
            let [Some(rep_id)] = reps.into_iter().collect::<Vec<_>>()[..] else {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                "general tolerance property #{prop_id} for {product_id} has no single representation; no general tolerance is applied"
            )));
                ambiguous.insert(product_id);
                continue;
            };
            let Some(rep_record) = exchange.records().get(rep_id) else {
                continue;
            };
            let items: Vec<u64> = representation::items(rep_record)
                .map(Iterator::collect)
                .unwrap_or_default();
            let mut measurements = measure_context(geometry, rep_id, losses);
            let mut linear = None;
            let mut angular = None;
            let mut local_typed = vec![*prop_id, rep_id];
            local_typed.extend(listed.iter().map(|(rel, _)| *rel));
            let mut conflict = false;

            for item_id in items {
                let Some(item_rec) = exchange.records().get(item_id) else {
                    conflict = true;
                    break;
                };
                let Some(rule_name) = item_name(exchange, item_id, item_rec) else {
                    conflict = true;
                    break;
                };
                let Some(rule_items) = compound_items(item_rec) else {
                    conflict = true;
                    break;
                };
                match rule_name.trim().to_ascii_lowercase().as_str() {
                    pmi_words::LINEAR_UNIFORM => {
                        if linear.is_some() {
                            conflict = true;
                            break;
                        }
                        let Some((dev, used)) = parse_deviations_pair(
                            exchange,
                            rule_items,
                            PmiQuantity::Length,
                            &mut measurements,
                            ctx,
                        )?
                        else {
                            conflict = true;
                            break;
                        };
                        linear = Some(LinearGeneral::Uniform(dev));
                        local_typed.push(item_id);
                        local_typed.extend(used);
                    }
                    pmi_words::LINEAR_ISO_2768 => {
                        if linear.is_some() {
                            conflict = true;
                            break;
                        }
                        let Some((class, used)) = parse_iso2768(exchange, rule_items) else {
                            conflict = true;
                            break;
                        };
                        linear = Some(LinearGeneral::Iso2768(class));
                        local_typed.push(item_id);
                        local_typed.push(used);
                    }
                    pmi_words::LINEAR_BY_DECIMALS => {
                        if linear.is_some() {
                            conflict = true;
                            break;
                        }
                        let Some((map, used)) = parse_by_decimals(
                            exchange,
                            rule_items,
                            PmiQuantity::Length,
                            &mut measurements,
                            ctx,
                        )?
                        else {
                            conflict = true;
                            break;
                        };
                        linear = Some(LinearGeneral::ByDecimals(map));
                        local_typed.push(item_id);
                        local_typed.extend(used);
                    }
                    pmi_words::ANGULAR_UNIFORM => {
                        if angular.is_some() {
                            conflict = true;
                            break;
                        }
                        let Some((dev, used)) = parse_deviations_pair(
                            exchange,
                            rule_items,
                            PmiQuantity::Angle,
                            &mut measurements,
                            ctx,
                        )?
                        else {
                            conflict = true;
                            break;
                        };
                        angular = Some(AngularGeneral::Uniform(dev));
                        local_typed.push(item_id);
                        local_typed.extend(used);
                    }
                    pmi_words::ANGULAR_BY_DECIMALS => {
                        if angular.is_some() {
                            conflict = true;
                            break;
                        }
                        let Some((map, used)) = parse_by_decimals(
                            exchange,
                            rule_items,
                            PmiQuantity::Angle,
                            &mut measurements,
                            ctx,
                        )?
                        else {
                            conflict = true;
                            break;
                        };
                        angular = Some(AngularGeneral::ByDecimals(map));
                        local_typed.push(item_id);
                        local_typed.extend(used);
                    }
                    _ => {
                        conflict = true;
                        break;
                    }
                }
            }

            if conflict || (linear.is_none() && angular.is_none()) {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                "general tolerance property #{prop_id} for {product_id} has invalid or conflicting rules; no general tolerance is applied"
            )));
                ambiguous.insert(product_id);
                continue;
            }
            if let Some(def) = ir
                .model
                .product_definitions
                .iter_mut()
                .find(|def| def.id == product_id)
            {
                def.general_tolerance = Some(GeneralTolerance {
                    linear,
                    angular,
                    ..GeneralTolerance::new()
                });
                typed.extend(local_typed);
                read_property_ids.insert(*prop_id, pmi_words::GENERAL_TOLERANCE.to_owned());
            }
        }

        if !read_property_ids.is_empty() {
            for (assoc_id, record) in exchange.entities("GENERAL_PROPERTY_ASSOCIATION") {
                let general = named_parameter(record, "GENERAL_PROPERTY_ASSOCIATION", 2)
                    .and_then(ValueExt::reference);
                let prop = named_parameter(record, "GENERAL_PROPERTY_ASSOCIATION", 3)
                    .and_then(ValueExt::reference);
                let (Some(general_id), Some(expected)) =
                    (general, prop.and_then(|p| read_property_ids.get(&p)))
                else {
                    continue;
                };
                let stated = exchange
                    .records()
                    .get(general_id)
                    .and_then(|rec| named_parameter(rec, "GENERAL_PROPERTY", 1))
                    .and_then(|val| string_text(exchange, val, general_id, "general property").ok())
                    .flatten();
                if stated
                    .as_deref()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case(expected))
                {
                    typed.extend([assoc_id, general_id]);
                }
            }
        }

        Ok(DecodedGeneralTolerances {
            ambiguous,
            decimals_by_dimension,
        })
    }
}

fn parse_iso2768(
    exchange: &Exchange,
    items: &[Value],
) -> Option<(cadmpeg_ir::products::LinearGeneralClass, u64)> {
    let [item] = items else {
        return None;
    };
    let id = item.reference()?;
    let rec = exchange.records().get(id)?;
    let name = item_name(exchange, id, rec)?;
    if !name.trim().eq_ignore_ascii_case(pmi_words::ISO_2768_CLASS) {
        return None;
    }
    let code = descriptive_item_value(exchange, id, rec)?;
    let class = pmi_words::iso2768_class_from_code(&code)?;
    Some((class, id))
}

fn parse_deviations_pair(
    exchange: &Exchange,
    items: &[Value],
    expected_quantity: PmiQuantity,
    measurements: &mut MeasureContext<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(Deviations, Vec<u64>)>, CodecError> {
    let mut lower = None;
    let mut upper = None;
    let mut used = Vec::new();
    for item in items {
        let Some(id) = item.reference() else {
            return Ok(None);
        };
        let Some(rec) = exchange.records().get(id) else {
            return Ok(None);
        };
        let Some(name) = item_name(exchange, id, rec) else {
            return Ok(None);
        };
        let Some(measured) = measure(item, exchange, measurements, ctx)? else {
            return Ok(None);
        };
        if measured.quantity != expected_quantity {
            return Ok(None);
        }
        match name.trim().to_ascii_lowercase().as_str() {
            pmi_words::GENERAL_TOLERANCE_LOWER if lower.is_none() => lower = Some(measured.value),
            pmi_words::GENERAL_TOLERANCE_UPPER if upper.is_none() => upper = Some(measured.value),
            _ => return Ok(None),
        }
        used.push(id);
    }
    let (Some(lower), Some(upper)) = (lower, upper) else {
        return Ok(None);
    };
    if lower.get() >= upper.get() {
        return Ok(None);
    }
    Ok(Some((Deviations { lower, upper }, used)))
}

type ByDecimalsRule = (BTreeMap<u8, Deviations>, Vec<u64>);

fn parse_by_decimals(
    exchange: &Exchange,
    items: &[Value],
    expected_quantity: PmiQuantity,
    measurements: &mut MeasureContext<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<ByDecimalsRule>, CodecError> {
    if items.is_empty() {
        return Ok(None);
    }
    let mut map = BTreeMap::new();
    let mut used = Vec::new();
    for item in items {
        let Some(row_id) = item.reference() else {
            return Ok(None);
        };
        let Some(row_rec) = exchange.records().get(row_id) else {
            return Ok(None);
        };
        let Some(row_items) = compound_items(row_rec) else {
            return Ok(None);
        };
        let mut decimals = None;
        let mut lower = None;
        let mut upper = None;
        let mut row_used = vec![row_id];
        for cell in row_items {
            let Some(cell_id) = cell.reference() else {
                return Ok(None);
            };
            let Some(cell_rec) = exchange.records().get(cell_id) else {
                return Ok(None);
            };
            let Some(cell_name) = item_name(exchange, cell_id, cell_rec) else {
                return Ok(None);
            };
            match cell_name.trim().to_ascii_lowercase().as_str() {
                pmi_words::GENERAL_TOLERANCE_DECIMALS_ITEM if decimals.is_none() => {
                    let Some(d) = integer_item_value(cell_rec).and_then(|v| u8::try_from(v).ok())
                    else {
                        return Ok(None);
                    };
                    decimals = Some(d);
                }
                pmi_words::GENERAL_TOLERANCE_LOWER if lower.is_none() => {
                    let Some(m) = measure(cell, exchange, measurements, ctx)? else {
                        return Ok(None);
                    };
                    if m.quantity != expected_quantity {
                        return Ok(None);
                    }
                    lower = Some(m.value);
                }
                pmi_words::GENERAL_TOLERANCE_UPPER if upper.is_none() => {
                    let Some(m) = measure(cell, exchange, measurements, ctx)? else {
                        return Ok(None);
                    };
                    if m.quantity != expected_quantity {
                        return Ok(None);
                    }
                    upper = Some(m.value);
                }
                _ => return Ok(None),
            }
            row_used.push(cell_id);
        }
        let (Some(decimals), Some(lower), Some(upper)) = (decimals, lower, upper) else {
            return Ok(None);
        };
        if lower.get() >= upper.get() || map.contains_key(&decimals) {
            return Ok(None);
        }
        map.insert(decimals, Deviations { lower, upper });
        used.extend(row_used);
    }
    Ok(Some((map, used)))
}

/// Applies `Tolerance::General` (and any `decimals` lookup key) to dimensions
/// carrying the `'general tolerance'` note marker, failing closed with a
/// warning naming the affected dimension and definition whenever the owning
/// scope is missing, ambiguous, lacks a general rule, or has no entry for the
/// dimension.
pub(super) fn apply_to_dimensions(
    decoded: &DecodedGeneralTolerances,
    general_marked: &BTreeSet<u64>,
    stated_explicit: &BTreeSet<u64>,
    annotations: &Annotations,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    if general_marked.is_empty() {
        return;
    }
    let contexts = PmiContexts::new(ir);
    let mut updates = Vec::new();
    for &step_id in general_marked {
        let Some(index) = annotations.get(step_id) else {
            continue;
        };
        let annotation = &ir.model.pmi[index.get()];
        let PmiDefinition::Dimension(dimension) = &annotation.definition else {
            continue;
        };
        if dimension.tolerance.is_some() || stated_explicit.contains(&step_id) {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "dimension {} carries a general tolerance marker alongside an explicit tolerance; keeping the explicit tolerance",
                annotation.id
            )));
            continue;
        }
        let Some(def_id) = contexts.of_dimension(annotation, dimension) else {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "dimension {} carries a general tolerance marker, but its targets name no single product definition; no general tolerance is applied",
                annotation.id
            )));
            continue;
        };
        let Some(definition) = ir
            .model
            .product_definitions
            .iter()
            .find(|def| def.id.as_str() == def_id)
        else {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "dimension {} references unknown product definition {def_id}; no general tolerance is applied",
                annotation.id
            )));
            continue;
        };
        if decoded.ambiguous.contains(&definition.id) {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "dimension {} cannot inherit from {def_id} because its general tolerance is ambiguous or invalid; no general tolerance is applied",
                annotation.id
            )));
            continue;
        }
        let Some(general) = definition.general_tolerance.as_ref() else {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "dimension {} references general tolerance of {def_id}, which defines none; no general tolerance is applied",
                annotation.id
            )));
            continue;
        };
        let decimals = decoded
            .decimals_by_dimension
            .get(&step_id)
            .copied()
            .or(dimension.decimals);
        let nominal = dimension.literal_nominal().map(|v| v.value.get());
        let quantity = dimension.quantity();
        let entry = quantity.and_then(|q| general.has_entry(q, decimals, nominal));
        match entry {
            Some(true) => updates.push((index, decimals)),
            Some(false) => losses.push(StepLossCode::DecodeWarning.note(format!(
                "dimension {} has no matching entry in the general tolerance of {def_id}; no general tolerance is applied",
                annotation.id
            ))),
            None => losses.push(StepLossCode::DecodeWarning.note(format!(
                "dimension {} has no applicable general tolerance rule in {def_id}; no general tolerance is applied",
                annotation.id
            ))),
        }
    }
    for (index, decimals) in updates {
        if let PmiDefinition::Dimension(dimension) = &mut ir.model.pmi[index.get()].definition {
            dimension.tolerance = Some(Tolerance::General);
            if decimals.is_some() {
                dimension.decimals = decimals;
            }
        }
    }
}
