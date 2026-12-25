// SPDX-License-Identifier: Apache-2.0
//! Management data of products: categories, contexts, security
//! classifications, approvals, and the persons, organizations and dates
//! assigned to them, by the ISO 10303-41 management resources.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, IdentityKey, ProductDefinitionId};

use crate::ids::{self, key_word, kind};
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::product::{
    product_definition_parameters, ProductData, PRODUCT_DEFINITION_FORMATION_TYPES,
    PRODUCT_DEFINITION_TYPES,
};
use super::{string_text, RecordExt, ValueExt};

/// The assignment entities of the AP203 configuration-control schema and of
/// the later application protocols. Each states the assigned record first and
/// the assigned items last.
const SECURITY_ASSIGNMENTS: [&str; 2] = [
    "CC_DESIGN_SECURITY_CLASSIFICATION",
    "APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT",
];
const APPROVAL_ASSIGNMENTS: [&str; 2] = ["CC_DESIGN_APPROVAL", "APPLIED_APPROVAL_ASSIGNMENT"];
const DATE_ASSIGNMENTS: [&str; 2] = [
    "CC_DESIGN_DATE_AND_TIME_ASSIGNMENT",
    "APPLIED_DATE_AND_TIME_ASSIGNMENT",
];
const PERSON_ASSIGNMENTS: [&str; 2] = [
    "CC_DESIGN_PERSON_AND_ORGANIZATION_ASSIGNMENT",
    "APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT",
];
const PRODUCT_CATEGORIES: [&str; 2] = ["PRODUCT_RELATED_PRODUCT_CATEGORY", "PRODUCT_TYPE"];

/// A product definition that a management record applies to, and the security
/// classification through which it applies, if any.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Target {
    /// The record that the product definition stands for.
    step: u64,
    definition: ProductDefinitionId,
    classification: Option<u64>,
}

type Targets = BTreeSet<Target>;

/// What a management record states: the values of one attribute, the list
/// attributes that hold each more than one value, and the records read.
#[derive(Default)]
struct Statement {
    values: Vec<Option<AttributeValue>>,
    lists: Vec<(&'static str, IdentityKey, Vec<Option<AttributeValue>>)>,
    records: Vec<u64>,
}

impl Statement {
    fn then(mut self, other: Self) -> Self {
        self.values.extend(other.values);
        self.lists.extend(other.lists);
        self.records.extend(other.records);
        self
    }
}

/// An attribute whose value the reader does not hold.
struct Unread;

struct Reader<'a, 'ctx> {
    exchange: &'a Exchange,
    ctx: &'a DecodeContext<'ctx>,
    admitted_ir_entities: &'a mut u64,
    attributes: Vec<SourceAttribute>,
    claims: Claims,
}

/// Reads the management data of the product definitions in `product` into
/// source attributes of them. A record with an attribute that does not read,
/// or with an item that is no such product definition, is not claimed.
pub(super) fn decode(
    exchange: &Exchange,
    product: &ProductData,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
    admitted_ir_entities: &mut u64,
) -> Result<Claims, CodecError> {
    let mut reader = Reader {
        exchange,
        ctx,
        admitted_ir_entities,
        attributes: Vec::new(),
        claims: Claims::default(),
    };
    let mut targets = product_targets(exchange, product);
    reader.contexts(&targets)?;
    reader.categories(&targets)?;

    let classified = reader.assigned(&SECURITY_ASSIGNMENTS, &targets);
    for (classification, (assignments, items)) in classified {
        let Some(statement) = reader.security_classification(classification) else {
            continue;
        };
        reader.state("security_classification", classification, &items, statement)?;
        reader.claims.extend(assignments);
        let items = items.into_iter().map(|target| Target {
            classification: Some(classification),
            ..target
        });
        targets.insert(classification, items.collect());
    }

    let approved = reader.assigned(&APPROVAL_ASSIGNMENTS, &targets);
    let mut approvals = BTreeMap::new();
    for (approval, (assignments, items)) in approved {
        let Some(statement) = reader.approval(approval) else {
            continue;
        };
        reader.state("approval", approval, &items, statement)?;
        reader.claims.extend(assignments);
        approvals.insert(approval, items);
    }
    for (id, record) in exchange.entities("APPROVAL_DATE_TIME") {
        let Some([date, approval]) = simple(record, "APPROVAL_DATE_TIME") else {
            continue;
        };
        let items = approval.reference().and_then(|id| approvals.get(&id));
        let statement = date.reference().and_then(|date| reader.date(date));
        if let (Some(items), Some(statement)) = (items, statement) {
            reader.state("approval_date_time", id, items, statement)?;
        }
    }
    for (id, record) in exchange.entities("APPROVAL_PERSON_ORGANIZATION") {
        let Some([person, approval, role]) = simple(record, "APPROVAL_PERSON_ORGANIZATION") else {
            continue;
        };
        let items = approval.reference().and_then(|id| approvals.get(&id));
        let statement = reader
            .role(role, "APPROVAL_ROLE")
            .and_then(|role| Some(role.then(reader.person_and_organization(person.reference()?)?)));
        if let (Some(items), Some(statement)) = (items, statement) {
            reader.state("approval_person_organization", id, items, statement)?;
        }
    }

    for (id, record) in exchange.entities_any(&DATE_ASSIGNMENTS) {
        let Some([date, role, items]) = simple_any(record, &DATE_ASSIGNMENTS) else {
            continue;
        };
        let statement = reader
            .role(role, "DATE_TIME_ROLE")
            .and_then(|role| Some(role.then(reader.date(date.reference()?)?)));
        if let (Some(items), Some(statement)) = (listed_targets(items, &targets), statement) {
            reader.state("date_and_time_assignment", id, &items, statement)?;
        }
    }
    for (id, record) in exchange.entities_any(&PERSON_ASSIGNMENTS) {
        let Some([person, role, items]) = simple_any(record, &PERSON_ASSIGNMENTS) else {
            continue;
        };
        let statement = reader
            .role(role, "PERSON_AND_ORGANIZATION_ROLE")
            .and_then(|role| Some(role.then(reader.person_and_organization(person.reference()?)?)));
        if let (Some(items), Some(statement)) = (listed_targets(items, &targets), statement) {
            reader.state("person_and_organization_assignment", id, &items, statement)?;
        }
    }
    let Reader {
        attributes, claims, ..
    } = reader;
    ir.model.attributes.extend(attributes);
    Ok(claims)
}

/// The parameters of `record` when it is a simple instance of `name` with `N`
/// parameters.
fn simple<'a, const N: usize>(record: &'a RawRecord, name: &str) -> Option<&'a [Value; N]> {
    simple_any(record, &[name])
}

fn simple_any<'a, const N: usize>(record: &'a RawRecord, names: &[&str]) -> Option<&'a [Value; N]> {
    record
        .simple_name()
        .filter(|name| names.contains(name))
        .and_then(|_| record.parameters().try_into().ok())
}

/// The product definitions that each `PRODUCT`, formation and
/// `PRODUCT_DEFINITION` record stands for.
fn product_targets(exchange: &Exchange, product: &ProductData) -> BTreeMap<u64, Targets> {
    let mut targets = BTreeMap::<u64, Targets>::new();
    let mut products = BTreeMap::new();
    for (formation, record) in exchange.entities_any(PRODUCT_DEFINITION_FORMATION_TYPES) {
        if let Some(of_product) = record
            .partial("PRODUCT_DEFINITION_FORMATION")
            .map_or(record.parameters(), |partial| &partial.parameters)
            .get(2)
            .and_then(ValueExt::reference)
        {
            products.insert(formation, of_product);
        }
    }
    for (step, record) in exchange.entities_any(PRODUCT_DEFINITION_TYPES) {
        let Some(definition) = product.prototypes_by_definition.get(&step) else {
            continue;
        };
        let target = Target {
            step,
            definition: definition.clone(),
            classification: None,
        };
        let formation = product_definition_parameters(record)
            .and_then(|parameters| parameters.get(2))
            .and_then(ValueExt::reference);
        let of_product = formation.and_then(|formation| products.get(&formation).copied());
        for item in [Some(step), formation, of_product].into_iter().flatten() {
            targets.entry(item).or_default().insert(target.clone());
        }
    }
    // A product with no definition record is a product definition of its own.
    for (&step, definitions) in &product.product_definition_ids_by_source {
        targets.entry(step).or_insert_with(|| {
            definitions
                .iter()
                .map(|definition| Target {
                    step,
                    definition: definition.clone(),
                    classification: None,
                })
                .collect()
        });
    }
    for (&formation, of_product) in &products {
        if !targets.contains_key(&formation) {
            if let Some(of_product) = targets.get(of_product).cloned() {
                targets.insert(formation, of_product);
            }
        }
    }
    targets
}

/// The targets of the items in set `items`, or `None` when an item has none.
fn listed_targets(items: &Value, targets: &BTreeMap<u64, Targets>) -> Option<Targets> {
    let mut found = Targets::new();
    for item in items.list()? {
        found.extend(targets.get(&item.reference()?)?.iter().cloned());
    }
    (!found.is_empty()).then_some(found)
}

impl Reader<'_, '_> {
    /// States attribute `name` of record `source` on each target.
    fn state(
        &mut self,
        name: &str,
        source: u64,
        targets: &Targets,
        statement: Statement,
    ) -> Result<(), CodecError> {
        let attributes = u64_from_index(1 + statement.lists.len());
        for target in targets {
            self.ctx
                .charge_entities(attributes, "step_management_decode")?;
            *self.admitted_ir_entities += attributes;
            let mut key = IdentityKey::from(source);
            let mut path = String::new();
            if let Some(classification) = target.classification {
                key = key.dash(classification);
                path.push_str("security_classification.");
            }
            path.push_str(name);
            let key = key.dash(key_word!("definition")).dash(target.step);
            let mut push = |key: IdentityKey, name: String, values: &[Option<AttributeValue>]| {
                self.attributes.push(SourceAttribute {
                    id: AttributeId::from(ids::data(kind!("management_attribute"), key)),
                    target: AttributeTarget::ProductDefinition(target.definition.clone()).into(),
                    name,
                    values: values.to_vec(),
                });
            };
            for (list, word, values) in &statement.lists {
                push(
                    key.clone().dash(word.clone()),
                    format!("{path}.{list}"),
                    values,
                );
            }
            push(key, path, &statement.values);
        }
        self.claims.insert(source);
        self.claims.extend(statement.records);
        Ok(())
    }

    /// The assigned records of the assignments `names`, each with its
    /// assignments and their targets. An assignment with an item that has no
    /// target is left out.
    fn assigned(
        &self,
        names: &[&str],
        targets: &BTreeMap<u64, Targets>,
    ) -> BTreeMap<u64, (Vec<u64>, Targets)> {
        let mut assigned = BTreeMap::<u64, (Vec<u64>, Targets)>::new();
        for (id, record) in self.exchange.entities_any(names) {
            let Some([record, items]) = simple_any(record, names) else {
                continue;
            };
            if let (Some(record), Some(items)) =
                (record.reference(), listed_targets(items, targets))
            {
                let (assignments, found) = assigned.entry(record).or_default();
                assignments.push(id);
                found.extend(items);
            }
        }
        assigned
    }

    /// The parameters of record `id`, a simple instance of `name`.
    fn parameters<const N: usize>(&self, id: u64, name: &str) -> Option<&[Value; N]> {
        simple(self.exchange.records().get(id)?, name)
    }

    /// A label or text attribute, `None` where the record omits it.
    fn text(&self, id: u64, value: &Value) -> Result<Option<AttributeValue>, Unread> {
        match value {
            Value::Omitted => Ok(None),
            value => match string_text(self.exchange, value, id, "management") {
                Ok(Some(text)) => Ok(Some(AttributeValue::String(text))),
                Ok(None) | Err(_) => Err(Unread),
            },
        }
    }

    fn texts(&self, id: u64, values: &[Value]) -> Option<Vec<Option<AttributeValue>>> {
        let texts: Result<_, Unread> = values.iter().map(|value| self.text(id, value)).collect();
        texts.ok()
    }

    fn statement(&self, id: u64, values: &[Value]) -> Option<Statement> {
        Some(Statement {
            values: self.texts(id, values)?,
            lists: Vec::new(),
            records: vec![id],
        })
    }

    fn field(&self, id: u64, value: &Value) -> Option<Statement> {
        self.statement(id, std::slice::from_ref(value))
    }

    /// The one text of the `name` record that `value` references.
    fn role(&self, value: &Value, name: &str) -> Option<Statement> {
        let id = value.reference()?;
        self.statement(id, self.parameters::<1>(id, name)?)
    }

    /// The contexts that a subtype restricts to a discipline: a
    /// `MECHANICAL_CONTEXT` of products and a `DESIGN_CONTEXT` of product
    /// definitions.
    fn contexts(&mut self, targets: &BTreeMap<u64, Targets>) -> Result<(), CodecError> {
        let products = self.exchange.entities("PRODUCT").map(|(step, record)| {
            let contexts = super::named_parameter(record, "PRODUCT", 3).and_then(ValueExt::list);
            ("MECHANICAL_CONTEXT", step, contexts)
        });
        let definitions =
            self.exchange
                .entities_any(PRODUCT_DEFINITION_TYPES)
                .map(|(step, record)| {
                    let context = product_definition_parameters(record)
                        .and_then(|parameters| parameters.get(3));
                    ("DESIGN_CONTEXT", step, context.map(std::slice::from_ref))
                });
        let mut users = BTreeMap::<u64, Targets>::new();
        for (name, step, contexts) in products.chain(definitions) {
            for context in contexts
                .into_iter()
                .flatten()
                .filter_map(ValueExt::reference)
            {
                let restricted = self.parameters::<3>(context, name).is_some();
                if let Some(found) = targets.get(&step).filter(|_| restricted) {
                    users
                        .entry(context)
                        .or_default()
                        .extend(found.iter().cloned());
                }
            }
        }
        for (id, items) in users {
            let (attribute, parameters) = match self.parameters::<3>(id, "MECHANICAL_CONTEXT") {
                Some(parameters) => ("mechanical_context", Some(parameters)),
                None => ("design_context", self.parameters::<3>(id, "DESIGN_CONTEXT")),
            };
            let statement = parameters.and_then(|[name, _, restriction]| {
                Some(self.field(id, name)?.then(self.field(id, restriction)?))
            });
            if let Some(statement) = statement {
                self.state(attribute, id, &items, statement)?;
            }
        }
        Ok(())
    }

    fn categories(&mut self, targets: &BTreeMap<u64, Targets>) -> Result<(), CodecError> {
        let mut categorized = BTreeMap::new();
        for (id, record) in self.exchange.entities_any(&PRODUCT_CATEGORIES) {
            let Some([name, description, products]) = simple_any(record, &PRODUCT_CATEGORIES)
            else {
                continue;
            };
            let statement = self
                .field(id, name)
                .and_then(|label| Some(label.then(self.field(id, description)?)));
            if let (Some(products), Some(statement)) =
                (listed_targets(products, targets), statement)
            {
                self.state("product_category", id, &products, statement)?;
                categorized.insert(id, products);
            }
        }
        for (id, record) in self.exchange.entities("PRODUCT_CATEGORY_RELATIONSHIP") {
            let Some([name, description, category, sub_category]) =
                simple(record, "PRODUCT_CATEGORY_RELATIONSHIP")
            else {
                continue;
            };
            let products = sub_category
                .reference()
                .and_then(|sub_category| categorized.get(&sub_category));
            let statement = category.reference().and_then(|category| {
                let parent = self.parameters::<2>(category, "PRODUCT_CATEGORY")?;
                Some(
                    self.statement(category, parent)?
                        .then(self.field(id, name)?)
                        .then(self.field(id, description)?),
                )
            });
            if let (Some(products), Some(statement)) = (products, statement) {
                self.state("product_category_relationship", id, products, statement)?;
            }
        }
        Ok(())
    }

    /// The level, name and purpose of a `SECURITY_CLASSIFICATION`.
    fn security_classification(&self, id: u64) -> Option<Statement> {
        let [name, purpose, level] = self.parameters::<3>(id, "SECURITY_CLASSIFICATION")?;
        Some(
            self.role(level, "SECURITY_CLASSIFICATION_LEVEL")?
                .then(self.field(id, name)?)
                .then(self.field(id, purpose)?),
        )
    }

    /// The status and level of an `APPROVAL`.
    fn approval(&self, id: u64) -> Option<Statement> {
        let [status, level] = self.parameters::<2>(id, "APPROVAL")?;
        Some(
            self.role(status, "APPROVAL_STATUS")?
                .then(self.field(id, level)?),
        )
    }

    /// The identifier, last name and first name of the person, and the
    /// identifier, name and description of the organization, of a
    /// `PERSON_AND_ORGANIZATION`.
    fn person_and_organization(&self, id: u64) -> Option<Statement> {
        let [person, organization] = self.parameters::<2>(id, "PERSON_AND_ORGANIZATION")?;
        let person = person.reference()?;
        let organization = organization.reference()?;
        let [identity @ .., middle, prefix, suffix] = self.parameters::<6>(person, "PERSON")?;
        let mut stated = self.statement(person, identity)?.then(self.statement(
            organization,
            self.parameters::<3>(organization, "ORGANIZATION")?,
        )?);
        stated.records.push(id);
        for (name, word, list) in [
            ("middle_names", key_word!("middle_names"), middle),
            ("prefix_titles", key_word!("prefix_titles"), prefix),
            ("suffix_titles", key_word!("suffix_titles"), suffix),
        ] {
            match list {
                Value::Omitted => {}
                list => stated
                    .lists
                    .push((name, word, self.texts(person, list.list()?)?)),
            }
        }
        Some(stated)
    }

    /// The date of a `CALENDAR_DATE` or `DATE_AND_TIME`, in the extended
    /// format of ISO 8601.
    fn date(&self, id: u64) -> Option<Statement> {
        let mut records = vec![id];
        let text = if let Some([date, time]) = self.parameters::<2>(id, "DATE_AND_TIME") {
            let (date, time) = (date.reference()?, time.reference()?);
            let [_, _, _, zone] = self.parameters::<4>(time, "LOCAL_TIME")?;
            records.extend([date, time, zone.reference()?]);
            format!("{}T{}", self.calendar_date(date)?, self.local_time(time)?)
        } else {
            self.calendar_date(id)?
        };
        Some(Statement {
            values: vec![Some(AttributeValue::String(text))],
            lists: Vec::new(),
            records,
        })
    }

    /// `DATE` gives a `CALENDAR_DATE` its year; its own attributes are the day
    /// and then the month.
    fn calendar_date(&self, id: u64) -> Option<String> {
        let [year, day, month] = self.parameters::<3>(id, "CALENDAR_DATE")?;
        let year = year.integer().filter(|year| (0..=9999).contains(year))?;
        let month = month.integer().filter(|month| (1..=12).contains(month))?;
        let last = match month {
            2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        let day = day.integer().filter(|day| (1..=last).contains(day))?;
        Some(format!("{year:04}-{month:02}-{day:02}"))
    }

    /// An omitted minute or second is absent from the text. A zone ahead of
    /// coordinated universal time has a positive offset.
    fn local_time(&self, id: u64) -> Option<String> {
        let [hour, minute, second, zone] = self.parameters::<4>(id, "LOCAL_TIME")?;
        let hour = hour.integer().filter(|hour| (0..24).contains(hour))?;
        let minute = optional_minute(minute).ok()?;
        let mut text = format!("{hour:02}");
        if let Some(minute) = minute {
            text = format!("{text}:{minute:02}");
        }
        match (second, minute) {
            (Value::Omitted, _) => {}
            (second, Some(_)) => {
                let second = second
                    .number()
                    .filter(|second| (0.0..=60.0).contains(second))?;
                let lead = if second < 10.0 { "0" } else { "" };
                text = format!("{text}:{lead}{second}");
            }
            (_, None) => return None,
        }
        let [hour, minute, sense] =
            self.parameters::<3>(zone.reference()?, "COORDINATED_UNIVERSAL_TIME_OFFSET")?;
        let hour = hour.integer().filter(|hour| (0..24).contains(hour))?;
        let minute = optional_minute(minute).ok()?.unwrap_or(0);
        let sign = match sense.enumeration()? {
            "AHEAD" => '+',
            "BEHIND" => '-',
            "EXACT" if (hour, minute) == (0, 0) => '+',
            _ => return None,
        };
        Some(format!("{text}{sign}{hour:02}:{minute:02}"))
    }
}

/// A minute component, `None` where it is omitted.
fn optional_minute(value: &Value) -> Result<Option<i64>, Unread> {
    match value {
        Value::Omitted => Ok(None),
        value => value
            .integer()
            .filter(|minute| (0..60).contains(minute))
            .map(Some)
            .ok_or(Unread),
    }
}

#[cfg(test)]
mod tests;
