// SPDX-License-Identifier: Apache-2.0
//! Source control counts compared with decoded products and PMI.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::declared_measures::{
    CountSubject, DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{DeclaredMeasureId, IdentityKey, ProductDefinitionId};
use cadmpeg_ir::pmi::PmiDefinition;

use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};
use crate::reader::claims::Claims;
use crate::reader::product::ProductData;
use crate::reader::{
    named_parameter, representation, string_text, RecordExt, StageOutcome, ValueExt,
};

use super::{is_dimension_name, is_shape_aspect_name, shape_aspect_parameter};

type Owners = BTreeMap<u64, BTreeSet<ProductDefinitionId>>;

#[derive(Clone, Copy)]
enum Count {
    Children,
    Annotations,
    Locations,
    Sizes,
    Tolerances,
    CompositeTolerances,
    Datums,
    DatumTargets,
}

impl Count {
    fn subject(self) -> CountSubject {
        match self {
            Self::Children => CountSubject::Children,
            Self::Annotations => CountSubject::Annotations,
            Self::Locations => CountSubject::DimensionalLocations,
            Self::Sizes => CountSubject::DimensionalSizes,
            Self::Tolerances => CountSubject::GeometricTolerances,
            Self::CompositeTolerances => CountSubject::CompositeTolerances,
            Self::Datums => CountSubject::Datums,
            Self::DatumTargets => CountSubject::DatumTargets,
        }
    }

    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "number of children" => Self::Children,
            "number of annotations" => Self::Annotations,
            "number of dimensional locations" => Self::Locations,
            "number of dimensional sizes" => Self::Sizes,
            "number of geometric tolerances" => Self::Tolerances,
            "number of composite tolerances" => Self::CompositeTolerances,
            "number of datums" | "number of datum features" => Self::Datums,
            "number of datum targets" => Self::DatumTargets,
            _ => return None,
        })
    }
}

#[derive(Default)]
struct Counts {
    annotations: usize,
    locations: usize,
    sizes: usize,
    tolerances: usize,
    composites: BTreeSet<u64>,
    datums: usize,
    targets: usize,
}

impl Counts {
    fn get(&self, count: Count) -> usize {
        match count {
            Count::Children => 0,
            Count::Annotations => self.annotations,
            Count::Locations => self.locations,
            Count::Sizes => self.sizes,
            Count::Tolerances => self.tolerances,
            Count::CompositeTolerances => self.composites.len(),
            Count::Datums => self.datums,
            Count::DatumTargets => self.targets,
        }
    }
}

pub(in crate::reader) fn decode(
    exchange: &Exchange,
    products: &ProductData,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
) -> Result<StageOutcome<()>, CodecError> {
    let mut outcome = StageOutcome {
        value: (),
        claims: Claims::default(),
        notes: Vec::new(),
        losses: Vec::new(),
    };
    if !exchange.has_entity("INTEGER_REPRESENTATION_ITEM") {
        return Ok(outcome);
    }
    let owners = owners(exchange, products, ctx)?;
    let counts = decoded_counts(exchange, ir, &owners);
    let relations = representation::of_properties(exchange);
    let occurrences = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.id)
        .collect::<BTreeSet<_>>();
    let mut declared = BTreeMap::<DeclaredMeasureId, DeclaredMeasure>::new();
    for (property_id, record) in exchange.entities("PROPERTY_DEFINITION") {
        let Some(property) = record.partial("PROPERTY_DEFINITION") else {
            continue;
        };
        let Some(name) = property.parameters.first().and_then(|value| {
            string_text(exchange, value, property_id, "count property name")
                .ok()
                .flatten()
        }) else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let children =
            name == "geometric validation property" || name == "assembly validation property";
        let pmi = name == "pmi validation property";
        if !children && !pmi {
            continue;
        }
        let Some(target) = property.parameters.get(2).and_then(ValueExt::reference) else {
            continue;
        };
        let Some(definition) = products
            .prototypes_by_definition
            .get(&target)
            .or_else(|| products.product_definition_ids_by_shape.get(&target))
        else {
            continue;
        };
        for &(relation, representation) in relations.get(&property_id).into_iter().flatten() {
            let Some((representation_id, representation)) =
                representation.and_then(|id| exchange.records().get(id).map(|record| (id, record)))
            else {
                continue;
            };
            for item_id in representation::items(representation)
                .into_iter()
                .flatten()
                .collect::<BTreeSet<_>>()
            {
                let Some(item) = exchange.records().get(item_id) else {
                    continue;
                };
                let Some(name) = item_name(item).and_then(|value| {
                    string_text(exchange, value, item_id, "count item name")
                        .ok()
                        .flatten()
                }) else {
                    continue;
                };
                let name = name.trim().to_ascii_lowercase();
                let Some(count) = Count::named(&name) else {
                    continue;
                };
                if matches!(count, Count::Children) != children {
                    continue;
                }
                let Some(stated) = representation::item_value(
                    item,
                    "INTEGER_REPRESENTATION_ITEM",
                    &["LITERAL_NUMBER", "INT_LITERAL"],
                )
                .and_then(whole) else {
                    continue;
                };
                let actual = if matches!(count, Count::Children) {
                    let Some(product) = ir
                        .model
                        .product_definitions
                        .iter()
                        .find(|product| product.id == *definition)
                    else {
                        continue;
                    };
                    product
                        .occurrences
                        .iter()
                        .filter(|id| occurrences.contains(id))
                        .count()
                } else {
                    counts.get(definition).map_or(0, |counts| counts.get(count))
                };
                if matches!(count, Count::Children) {
                    if let Some(value) = stated.as_u64() {
                        let id = DeclaredMeasureId::from(ids::data(
                            kind!("declared_measure"),
                            IdentityKey::from(property_id).dash(item_id),
                        ));
                        let measure = DeclaredMeasure::new(
                            id.clone(),
                            DeclaredTarget::Definition {
                                definition: definition.clone(),
                            },
                            DeclaredQuantity::Count {
                                subject: count.subject(),
                                value,
                            },
                        )
                        .with_basis(MeasureBasis::Validation)
                        .with_label(name.clone());
                        declared.insert(id, measure);
                    }
                }
                if !stated.agrees(actual) {
                    let code = if matches!(count, Count::Children) {
                        StepLossCode::AssemblyChildCountDiffers
                    } else {
                        StepLossCode::PmiCountDiffers
                    };
                    outcome.losses.push(code.note(format!(
                        "definition '{definition}' (#{target}) {name}: stated {stated}, decoded {actual} (item #{item_id})"
                    )));
                }
                for id in [property_id, relation, representation_id, item_id] {
                    outcome.claims.insert(id);
                }
            }
        }
    }
    if !declared.is_empty() {
        ir.model.declared_measures.extend(declared.into_values());
        ir.model
            .declared_measures
            .sort_by(|left, right| left.id.cmp(&right.id));
    }
    Ok(outcome)
}

fn item_name(record: &RawRecord) -> Option<&Value> {
    super::super::item_name_value(record, &["INTEGER_REPRESENTATION_ITEM"])
}

enum Whole {
    Integer(u64),
    Real(f64),
}

impl Whole {
    fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::Integer(value) => Some(value),
            Self::Real(value) => cadmpeg_core::convert::truncate_f64_to_i64(value)
                .filter(|_| value.fract() == 0.0 && value >= 0.0)
                .and_then(|v| u64::try_from(v).ok()),
        }
    }

    fn agrees(&self, actual: usize) -> bool {
        match *self {
            Self::Integer(value) => u64::try_from(actual).ok() == Some(value),
            Self::Real(value) => {
                cadmpeg_core::convert::truncate_f64_to_usize(value) == Some(actual)
            }
        }
    }
}

impl std::fmt::Display for Whole {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Integer(value) => write!(formatter, "{value}"),
            Self::Real(value) => write!(formatter, "{value}"),
        }
    }
}

fn whole(mut value: &Value) -> Option<Whole> {
    while let Value::Typed(_, inner) = value {
        value = inner;
    }
    if let Some(value) = value.integer() {
        return u64::try_from(value).ok().map(Whole::Integer);
    }
    let value = value.typed_number()?;
    (value >= 0.0 && value.fract() == 0.0).then_some(Whole::Real(value))
}

fn model_items(record: &RawRecord) -> impl Iterator<Item = u64> + '_ {
    representation::item_values(record)
        .or_else(|| {
            record
                .partial("DRAUGHTING_MODEL")?
                .parameters
                .get(1)?
                .list()
        })
        .into_iter()
        .flatten()
        .filter_map(ValueExt::reference)
}

fn owners(
    exchange: &Exchange,
    products: &ProductData,
    ctx: &DecodeContext<'_>,
) -> Result<Owners, CodecError> {
    let mut owners = Owners::new();
    for (&source, definition) in products
        .prototypes_by_definition
        .iter()
        .chain(&products.product_definition_ids_by_shape)
    {
        owners.entry(source).or_default().insert(definition.clone());
    }
    let mut dependents = BTreeMap::<u64, BTreeSet<u64>>::new();
    let mut edge = |owner, member| {
        dependents.entry(owner).or_default().insert(member);
    };
    for (&id, record) in exchange.records() {
        if record
            .partials
            .iter()
            .any(|partial| is_shape_aspect_name(&partial.name))
        {
            if let Some(shape) = shape_aspect_parameter(record, 2).and_then(ValueExt::reference) {
                edge(shape, id);
            }
        }
        if let Some(target) =
            named_parameter(record, "PROPERTY_DEFINITION", 2).and_then(ValueExt::reference)
        {
            edge(target, id);
        }
        if record
            .partials
            .iter()
            .any(|partial| is_dimension_name(&partial.name))
        {
            for value in record
                .partials
                .iter()
                .flat_map(|partial| &partial.parameters)
            {
                for owner in super::references(value, ctx) {
                    edge(owner?, id);
                }
            }
        }
        if record
            .partials
            .iter()
            .any(|part| super::tolerance_kind(Some(&part.name)).is_some())
        {
            if let Some(target) = super::tolerance_target(record) {
                edge(target, id);
            }
        }
        if record.partial("SHAPE_DEFINITION_REPRESENTATION").is_some() {
            if let Some(partial) = record
                .partial("PROPERTY_DEFINITION_REPRESENTATION")
                .or_else(|| record.partial("SHAPE_DEFINITION_REPRESENTATION"))
            {
                if let Some((shape, representation)) = partial
                    .parameters
                    .first()
                    .and_then(ValueExt::reference)
                    .zip(partial.parameters.get(1).and_then(ValueExt::reference))
                {
                    edge(shape, representation);
                }
            }
        }
        for entity in ["REPRESENTATION_MAP", "MAPPED_ITEM"] {
            if let Some(target) = named_parameter(record, entity, 1).and_then(ValueExt::reference) {
                edge(target, id);
            }
        }
        let elements = record
            .partial("ANNOTATION_PLANE")
            .and_then(|plane| plane.parameters.last()?.list())
            .into_iter()
            .flatten()
            .filter_map(ValueExt::reference);
        for item in model_items(record).chain(elements) {
            edge(id, item);
            if exchange
                .records()
                .get(item)
                .is_some_and(|record| record.partial("MAPPED_ITEM").is_some())
            {
                edge(item, id);
            }
        }
        if record
            .partial("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")
            .is_none()
        {
            for entity in [
                "SHAPE_REPRESENTATION_RELATIONSHIP",
                "MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP",
            ] {
                let base = record
                    .partial("REPRESENTATION_RELATIONSHIP")
                    .or_else(|| record.partial(entity));
                if record.partial(entity).is_some() {
                    if let Some((left, right)) = base.and_then(|part| {
                        Some((
                            part.parameters.get(2)?.reference()?,
                            part.parameters.get(3)?.reference()?,
                        ))
                    }) {
                        edge(left, right);
                        edge(right, left);
                    }
                }
            }
        }
    }
    let mut pending = owners
        .iter()
        .flat_map(|(&source, definitions)| {
            definitions
                .iter()
                .cloned()
                .map(move |definition| (source, definition))
        })
        .collect::<VecDeque<_>>();
    while let Some((source, definition)) = pending.pop_front() {
        for &member in dependents.get(&source).into_iter().flatten() {
            if owners.entry(member).or_default().insert(definition.clone()) {
                pending.push_back((member, definition.clone()));
            }
        }
    }
    Ok(owners)
}

fn decoded_counts(
    exchange: &Exchange,
    ir: &CadIr,
    owners: &Owners,
) -> BTreeMap<ProductDefinitionId, Counts> {
    let mut feature_datums = BTreeSet::new();
    for (_, relation) in exchange.entities("SHAPE_ASPECT_RELATIONSHIP") {
        let Some(partial) = relation.partial("SHAPE_ASPECT_RELATIONSHIP") else {
            continue;
        };
        let ends = partial
            .parameters
            .iter()
            .skip(2)
            .filter_map(ValueExt::reference)
            .collect::<Vec<_>>();
        if let [left, right] = ends[..] {
            for (feature, datum) in [(left, right), (right, left)] {
                let feature = exchange.records().get(feature).is_some_and(|record| {
                    record
                        .partials
                        .iter()
                        .any(|part| super::is_datum_feature_name(&part.name))
                });
                if feature
                    && exchange
                        .records()
                        .get(datum)
                        .is_some_and(|record| record.partial("DATUM").is_some())
                {
                    feature_datums.insert(datum);
                }
            }
        }
    }
    let mut counts = BTreeMap::<ProductDefinitionId, Counts>::new();
    for annotation in &ir.model.pmi {
        let Some(source) = annotation
            .id
            .as_str()
            .strip_prefix("step:presentation:pmi#")
            .and_then(|id| id.parse::<u64>().ok())
        else {
            continue;
        };
        let Some(record) = exchange.records().get(source) else {
            continue;
        };
        for owner in owners.get(&source).into_iter().flatten() {
            let count = counts.entry(owner.clone()).or_default();
            match &annotation.definition {
                PmiDefinition::Presentation(_) => {
                    count.annotations = count
                        .annotations
                        .checked_add(1)
                        .unwrap_or(count.annotations);
                }
                PmiDefinition::Datum { .. } if feature_datums.contains(&source) => {
                    count.datums = count.datums.checked_add(1).unwrap_or(count.datums);
                }
                PmiDefinition::DatumTarget { .. } => {
                    count.targets = count.targets.checked_add(1).unwrap_or(count.targets);
                }
                PmiDefinition::Dimension(_) => {
                    let location = record
                        .partials
                        .iter()
                        .any(|part| part.name.contains("LOCATION"));
                    if location {
                        count.locations = count.locations.checked_add(1).unwrap_or(count.locations);
                    } else {
                        count.sizes = count.sizes.checked_add(1).unwrap_or(count.sizes);
                    }
                }
                PmiDefinition::GeometricTolerance { composite_of, .. } => {
                    count.tolerances = count.tolerances.checked_add(1).unwrap_or(count.tolerances);
                    if let Some(upper) = composite_of {
                        if let Some(upper) = upper
                            .as_str()
                            .strip_prefix("step:presentation:pmi#")
                            .and_then(|id| id.parse().ok())
                        {
                            count.composites.insert(upper);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    counts
}
