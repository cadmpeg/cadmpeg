// SPDX-License-Identifier: Apache-2.0
//! Transfer of CATIA named values and their relations to parameters.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::graph::keyed_cycles;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, Neutral};
use cadmpeg_ir::design::expr_eval::{cache_value, evaluate, EvalError, Value};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::Tolerances;

use crate::legacy_entity::design_records;
use crate::native::display::stated_text;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::member_feature_id;
use crate::native::named_records::{graph_catalogs, NamedRecords};
use crate::native::named_value::{named_value, NamedValue, StoredValue};
use crate::native::properties::Properties;
use crate::native::{
    formula_input_index, CatiaCatalog, CatiaEntityReference, CatiaFormulaRelation,
    CatiaLegacyEntityRun, CatiaLegacyTypedValue, CatiaLegacyValue, CatiaNative,
    CatiaRelationExpression, CatiaRelationParameterDependency, CatiaRelationTypeSignature,
};
use crate::product::structure::Structure;
use expression::{Operand, Reading};
use knowledge::{Drivers, Knowledge};
use record::{Parameter, Program, Table};
use value::ValueType;

pub(crate) mod domain;
mod expression;
mod knowledge;
mod parameter_names;
mod program;
pub(crate) mod record;
mod table;
mod value;

const OWN_NAME: &str = "name";

const FORMULA_TEXT_OPERATION: &str = "retain CATIA formula output expression";

pub(super) fn add_count(
    count: &mut usize,
    delta: usize,
    label: &'static str,
) -> Result<(), CodecError> {
    *count = count
        .checked_add(delta)
        .ok_or_else(|| CodecError::malformed(label))?;
    Ok(())
}

pub(super) fn sub_count(
    count: &mut usize,
    delta: usize,
    label: &'static str,
) -> Result<(), CodecError> {
    *count = count
        .checked_sub(delta)
        .ok_or_else(|| CodecError::malformed(label))?;
    Ok(())
}

pub(crate) fn transfer_parameters<'a>(
    ctx: &DecodeContext<'_>,
    named: &NamedRecords<'a>,
    native: &'a CatiaNative,
    graph_scope: &crate::object_graph::ModelingGraphScope,
    product: Option<&Structure>,
) -> Result<FormulaTransfer, CodecError> {
    let mut candidates = Candidates::default();
    let legacy = collect_legacy_parameters(ctx, native, &mut candidates, graph_scope)?;
    let entities = native
        .entity_records
        .iter()
        .map(|entity| (entity.id.as_str(), entity))
        .collect::<HashMap<_, _>>();
    let catalogs = graph_catalogs(&native.catalogs, &native.object_graphs);
    let entity_of = |reference: &CatiaEntityReference| {
        reference
            .entity()
            .and_then(|entity| entities.get(entity).copied())
    };
    let catalog_of =
        |entity: &CatiaEntityRecord| catalogs.get(entity.object_graph.as_str()).copied();
    let product_graph = product.and_then(Structure::graph);
    let in_scope = |graph: &str| graph_scope.contains(graph) || product_graph == Some(graph);
    let knowledge = Knowledge {
        ctx,
        named,
        scope: graph_scope,
        product_graph,
    };
    let unread_set_member_count = knowledge.admit_sets(&mut candidates)?;
    let mut transfer = FormulaTransfer {
        unread_set_member_count,
        knowledge_expressions: knowledge.expressions(),
        ..FormulaTransfer::default()
    };
    if let Some(product) = product {
        admit_user_values(ctx, native, &catalogs, product, &mut candidates)?;
        transfer.external_parameter_count = product.external_instance_values();
    }
    admit_restated_values(ctx, native, &catalogs, graph_scope, &mut candidates)?;
    let mut readings = Readings::default();
    let mut drivers = Drivers {
        definitions: BTreeMap::new(),
        outputs: HashMap::new(),
        relations: HashSet::new(),
    };
    for (relation_entity, relation) in native
        .entity_records
        .iter()
        .filter(|entity| in_scope(entity.object_graph.as_str()))
        .filter_map(|entity| Some((entity, entity.formula_relation()?)))
    {
        add_count(
            &mut transfer.untransferred_formula_count,
            1,
            "CATIA untransferred formula count overflow",
        )?;
        let expression_entity = entity_of(&relation.expression_entity.reference);
        let text = expression_entity.and_then(|entity| entity.relation_expression.as_ref());
        if let Some(text) = text {
            charge_text(ctx, text, FORMULA_TEXT_OPERATION)?;
        }
        let signature = text
            .and_then(CatiaRelationExpression::signature)
            .filter(|signature| signature.outputs.is_empty());
        let declared = signature
            .iter()
            .flat_map(|signature| &signature.inputs)
            .filter_map(|input| {
                let index = formula_input_index(
                    &input.parameter,
                    signature.as_ref(),
                    relation.inputs.len(),
                )?;
                Some((index, input.input_type.as_str()))
            })
            .collect::<HashMap<_, _>>();
        let mut inputs = Vec::with_capacity(relation.inputs.len());
        for (index, input) in relation.inputs.iter().enumerate() {
            let entity = entity_of(&input.reference);
            inputs.push(match entity.and_then(|it| Some((it, catalog_of(it)?))) {
                Some((entity, catalog)) => {
                    candidates.operand(ctx, entity, catalog, declared.get(&index).copied())?
                }
                None => entity.map(|_| Operand::Unread),
            });
        }
        let result_type = signature
            .as_ref()
            .map(|signature| signature.result_type.as_str());
        let output_entity = entity_of(&relation.output_entity.reference);
        let output = match output_entity.and_then(|it| Some((it, catalog_of(it)?))) {
            Some((entity, catalog)) => candidates.operand(ctx, entity, catalog, result_type)?,
            None => None,
        };
        let active_entity = relation
            .active
            .as_ref()
            .and_then(|active| entity_of(&active.reference));
        if active_entity
            .is_some_and(|entity| catalog_of(entity).is_some_and(|it| is_false(entity, it)))
        {
            sub_count(
                &mut transfer.untransferred_formula_count,
                1,
                "CATIA untransferred formula count underflow",
            )?;
            add_count(
                &mut transfer.inactive_formula_count,
                1,
                "CATIA inactive formula count overflow",
            )?;
            continue;
        }
        if let Some(entity) = output_entity {
            drivers.drive(entity);
        }
        let mut operands = relation.inputs.iter().chain([&relation.output_entity]);
        if operands.any(|operand| operand.reference.is_null()) {
            sub_count(
                &mut transfer.untransferred_formula_count,
                1,
                "CATIA untransferred formula count underflow",
            )?;
            add_count(
                &mut transfer.external_formula_count,
                1,
                "CATIA external formula count overflow",
            )?;
            continue;
        }
        let (Some(expression_entity), Some(text), Some(sig)) =
            (expression_entity, text, signature.as_ref())
        else {
            continue;
        };
        let Some(Operand::Parameter(output, kind)) = output else {
            continue;
        };
        let Some(output) = parameter_target(&output) else {
            continue;
        };
        let reading = readings.of(expression_entity, relation, || {
            read_relation(text, Some(sig), relation, &inputs, &kind, &candidates)
        });
        let Some(reading) = reading else {
            continue;
        };
        let Some(checked) = candidates.confirmed(output, reading.result.as_ref()) else {
            continue;
        };
        drivers.relations.insert(relation_entity.id.as_str());
        drivers.definitions.insert(
            output.clone(),
            Definition {
                expression: reading.expression.clone(),
                inputs: reading.inputs.clone(),
                checked,
                is_check: false,
                records: [
                    Some(relation_entity),
                    Some(expression_entity),
                    active_entity,
                ],
            },
        );
    }
    let rules = knowledge.relations(&mut candidates, &mut drivers, &mut transfer)?;
    drivers.definitions.retain(|output, _| {
        candidates
            .0
            .get(output)
            .and_then(|candidate| candidate.parameter.native_ref.as_deref())
            .and_then(|entity| drivers.outputs.get(entity))
            == Some(&Some(()))
    });
    let cycles = keyed_cycles(
        drivers
            .definitions
            .iter()
            .map(|(output, definition)| (output, definition.inputs.iter())),
    );
    let cyclic = cycles.members().cloned().collect::<Vec<_>>();
    for output in cyclic {
        drivers.definitions.remove(&output);
    }

    let mut consumed = candidates
        .0
        .values()
        .filter_map(|candidate| {
            entities
                .get(candidate.parameter.native_ref.as_deref()?)
                .copied()
        })
        .map(|entity| (entity.id.as_str(), entity))
        .collect::<HashMap<_, _>>();
    sub_count(
        &mut transfer.untransferred_formula_count,
        drivers.definitions.len(),
        "CATIA transferred formula count exceeds candidates",
    )?;
    for (output, definition) in std::mem::take(&mut drivers.definitions) {
        add_count(
            &mut transfer.check_count,
            usize::from(definition.is_check),
            "CATIA check count overflow",
        )?;
        add_count(
            &mut transfer.unchecked_formula_count,
            usize::from(!definition.checked),
            "CATIA unchecked formula count overflow",
        )?;
        consumed.extend(
            definition
                .records
                .into_iter()
                .flatten()
                .map(|entity| (entity.id.as_str(), entity)),
        );
        if let Some(candidate) = candidates.0.get_mut(&output) {
            candidate.parameter.definition = ParameterDefinition::Expression(definition.expression);
        }
    }
    for rule in rules {
        consumed.extend(rule.records.map(|entity| (entity.id.as_str(), entity)));
        rule.assign(&drivers.outputs, &mut candidates, &mut transfer)?;
    }
    knowledge.tables(&mut candidates, &drivers, &mut transfer)?;
    let object_records = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .map(|record| (record.id.as_str(), record))
        .collect::<HashMap<_, _>>();
    transfer.consumed_object_records = consumed
        .into_values()
        .filter_map(|entity| {
            let object = object_records.get(entity.object_record.as_str())?;
            (drivers.relations.contains(entity.id.as_str())
                || object.subtype() == crate::object_graph::PayloadSubtype::Empty
                    && object.references.is_empty())
            .then(|| object.id.clone())
        })
        .collect();
    transfer.legacy = legacy;
    let mut admitted = candidates.0.into_values().collect::<Vec<_>>();
    admitted.sort_by_key(|candidate| candidate.source_order);
    for (ordinal, mut candidate) in admitted.into_iter().enumerate() {
        candidate.parameter.ordinal = u32::try_from(ordinal).map_err(|_| {
            CodecError::malformed("CATIA parameter ordinal exceeds its local bound")
        })?;
        add_count(
            &mut transfer.typed_parameter_count,
            usize::from(candidate.from_entity),
            "CATIA typed parameter count overflow",
        )?;
        add_count(
            &mut transfer.unread_value_count,
            usize::from(candidate.from_entity && candidate.parameter.value.is_none()),
            "CATIA unread value count overflow",
        )?;
        add_count(
            &mut transfer.assumed_unit_count,
            usize::from(candidate.value_type.assumes_unit()),
            "CATIA assumed unit count overflow",
        )?;
        add_count(
            &mut transfer.native_quantity_count,
            usize::from(matches!(candidate.parameter.kind, ValueKind::Native(_))),
            "CATIA native quantity count overflow",
        )?;
        add_count(
            &mut transfer.domain_count,
            usize::from(candidate.bounded),
            "CATIA parameter domain count overflow",
        )?;
        add_count(
            &mut transfer.external_parameter_count,
            usize::from(candidate.external),
            "CATIA external parameter count overflow",
        )?;
        transfer.parameters.push(candidate.parameter);
    }
    parameter_names::normalize(&mut transfer.parameters);
    Ok(transfer)
}

#[derive(Default)]
pub(crate) struct FormulaTransfer {
    pub(crate) typed_parameter_count: usize,
    pub(crate) untransferred_formula_count: usize,
    pub(crate) external_formula_count: usize,
    pub(crate) external_relation_count: usize,
    pub(crate) external_parameter_count: usize,
    pub(crate) inactive_formula_count: usize,
    pub(crate) unchecked_formula_count: usize,
    pub(crate) check_count: usize,
    pub(crate) untransferred_rule_count: usize,
    pub(crate) inactive_rule_count: usize,
    pub(crate) unchecked_rule_count: usize,
    pub(crate) law_count: usize,
    pub(crate) reaction_count: usize,
    pub(crate) rule_base_count: usize,
    pub(crate) optimization_count: usize,
    pub(crate) unstated_table_count: usize,
    pub(crate) domain_count: usize,
    pub(crate) native_quantity_count: usize,
    pub(crate) unread_value_count: usize,
    pub(crate) unread_set_member_count: usize,
    pub(crate) assumed_unit_count: usize,
    pub(crate) legacy: LegacyParameterTransfer,
    pub(crate) consumed_object_records: HashSet<String>,
    pub(crate) knowledge_expressions: HashSet<String>,
    pub(crate) parameters: Vec<Parameter>,
    pub(crate) programs: Vec<Program>,
    pub(crate) table: Option<Table>,
}

struct Definition<'a> {
    expression: Expression,
    inputs: Vec<ParameterId>,
    checked: bool,
    is_check: bool,
    records: [Option<&'a CatiaEntityRecord>; 3],
}

struct Candidate {
    parameter: Parameter,
    value_type: ValueType,
    source_order: u64,
    from_entity: bool,
    bounded: bool,
    external: bool,
}

impl Candidate {
    fn mark_external(&mut self) {
        self.external = true;
        self.parameter.options.extend(native_flag("external"));
    }
}

#[derive(Default)]
struct Candidates(BTreeMap<ParameterId, Candidate>);

impl Candidates {
    fn admit(
        &mut self,
        ctx: &DecodeContext<'_>,
        id: ParameterId,
        name: &str,
        (value_type, stored): (ValueType, StoredValue<'_>),
        (native_ref, source_order, from_entity): (&str, u64, bool),
    ) -> Result<(), CodecError> {
        ctx.charge_entities(1, "admit CATIA formula candidate")?;
        let (expression, value) = match value_type.literal(stored) {
            Some((literal, value)) => (Expression::Neutral(Neutral(literal)), Some(value)),
            None => (Expression::unread(ExpressionDialect::Catia), None),
        };
        self.0.insert(
            id.clone(),
            Candidate {
                parameter: Parameter {
                    id,
                    ordinal: 0,
                    name: name.to_owned(),
                    kind: value_type.kind(),
                    value,
                    definition: ParameterDefinition::Expression(expression),
                    user: false,
                    options: NativeOptions::new(),
                    tolerance: None,
                    native_ref: Some(native_ref.to_owned()),
                    feature: None,
                },
                value_type,
                source_order,
                from_entity,
                bounded: false,
                external: false,
            },
        );
        Ok(())
    }

    fn named(
        &mut self,
        ctx: &DecodeContext<'_>,
        id: &ParameterId,
        (entity, catalog): (&CatiaEntityRecord, &CatiaCatalog),
        (named, value_type): (NamedValue<'_>, ValueType),
    ) -> Result<(), CodecError> {
        if self.0.contains_key(id) {
            return Ok(());
        }
        let properties = Properties::read(entity, catalog);
        let name = stated_text(&properties, "name").unwrap_or(named.name);
        self.admit(
            ctx,
            id.clone(),
            name,
            (value_type, named.value),
            (&entity.id, entity.byte_offset, true),
        )?;
        if let Some(candidate) = self.0.get_mut(id) {
            let mut options = domain::options(&properties, value_type);
            candidate.bounded = !options.is_empty();
            let tol = domain::tolerance(&properties, value_type);
            candidate.parameter.tolerance = tol.tolerance;
            options.extend(tol.option);
            candidate.parameter.options = options;
        }
        Ok(())
    }

    fn user(
        &mut self,
        ctx: &DecodeContext<'_>,
        entity: &CatiaEntityRecord,
        catalog: &CatiaCatalog,
    ) -> Result<Option<&mut Candidate>, CodecError> {
        let Some(named) = named_value(entity, catalog) else {
            return Ok(None);
        };
        let id = neutral_parameter_id(&entity.id)?;
        if self.0.contains_key(&id) {
            return Ok(self.0.get_mut(&id));
        }
        let known = stated_type(&named);
        let value_type = known.unwrap_or(ValueType::Real);
        self.named(ctx, &id, (entity, catalog), (named, value_type))?;
        if known.is_none() {
            let kind = NonBlankString::new(format!("catia:{}", named.value_type));
            if let Some((candidate, kind)) = self.0.get_mut(&id).zip(kind) {
                let parameter = &mut candidate.parameter;
                parameter.kind = ValueKind::Native(kind);
                parameter.value = match named.value {
                    StoredValue::Real(value) => FiniteReal::new(value).map(ParameterValue::Number),
                    StoredValue::Integer(value) => Some(ParameterValue::Integer(value.into())),
                    _ => None,
                };
                parameter.definition =
                    ParameterDefinition::Expression(Expression::unread(ExpressionDialect::Catia));
                if let Some(tolerance) = parameter.tolerance.take() {
                    parameter
                        .options
                        .extend(domain::tolerance_native(tolerance));
                }
            }
        }
        Ok(self.0.get_mut(&id))
    }

    fn operand(
        &mut self,
        ctx: &DecodeContext<'_>,
        entity: &CatiaEntityRecord,
        catalog: &CatiaCatalog,
        declared: Option<&str>,
    ) -> Result<Option<Operand>, CodecError> {
        let declared = declared.and_then(ValueType::of_name);
        let id = neutral_parameter_id(&entity.id)?;
        let reference = ParameterRef::new(RefTarget::Parameter(id.clone()));
        if let Some(kind @ ValueKind::Native(_)) = self.0.get(&id).map(|it| &it.parameter.kind) {
            return Ok(Some(Operand::Parameter(reference, kind.clone())));
        }
        let Some((named, value_type)) = named_value(entity, catalog).and_then(|named| {
            let value_type = stated_type(&named).or(declared)?;
            Some((named, value_type))
        }) else {
            return Ok(Some(Operand::Unread));
        };
        self.named(ctx, &id, (entity, catalog), (named, value_type))?;
        if declared.is_some_and(|declared| declared != value_type) {
            return Ok(None);
        }
        Ok(Some(Operand::Parameter(reference, value_type.kind())))
    }

    fn stored(&self, id: &ParameterId) -> Option<Value> {
        let parameter = &self.0.get(id)?.parameter;
        cache_value(&parameter.kind, parameter.value.as_ref()?)
    }

    fn confirmed(&self, output: &ParameterId, result: Option<&Value>) -> Option<bool> {
        match (self.stored(output), result) {
            (Some(stored), Some(result)) => agree(&stored, result).then_some(true),
            (stored, _) => Some(stored.is_none()),
        }
    }
}

fn admit_restated_values(
    ctx: &DecodeContext<'_>,
    native: &CatiaNative,
    catalogs: &HashMap<&str, &CatiaCatalog>,
    graph_scope: &crate::object_graph::ModelingGraphScope,
    candidates: &mut Candidates,
) -> Result<(), CodecError> {
    let graphs = native
        .object_graphs
        .iter()
        .filter(|graph| graph.legacy_run.is_some() && graph_scope.contains(&graph.id))
        .map(|graph| graph.id.as_str())
        .collect::<HashSet<_>>();
    for entity in &native.entity_records {
        let graph = entity.object_graph.as_str();
        let Some(catalog) = catalogs.get(graph).filter(|_| graphs.contains(graph)) else {
            continue;
        };
        if Properties::read(entity, catalog).text(OWN_NAME).is_some() {
            candidates.operand(ctx, entity, catalog, None)?;
        }
    }
    Ok(())
}

fn stated_type(named: &NamedValue<'_>) -> Option<ValueType> {
    ValueType::of_name(named.value_type)
        .or_else(|| matches!(named.value, StoredValue::Text(_)).then_some(ValueType::Text))
}

fn admit_user_values(
    ctx: &DecodeContext<'_>,
    native: &CatiaNative,
    catalogs: &HashMap<&str, &CatiaCatalog>,
    product: &Structure,
    candidates: &mut Candidates,
) -> Result<(), CodecError> {
    let values = product
        .user_values()
        .map(|value| (value.entity_id, value))
        .collect::<HashMap<_, _>>();
    for entity in &native.entity_records {
        if product.graph() != Some(entity.object_graph.as_str()) {
            continue;
        }
        let stated = values
            .get(&entity.entity_id)
            .zip(catalogs.get(entity.object_graph.as_str()));
        let Some((value, catalog)) = stated else {
            continue;
        };
        if let Some(candidate) = candidates.user(ctx, entity, catalog)? {
            if value.external {
                candidate.mark_external();
            }
            candidate.parameter.name.clone_from(&value.name);
            candidate.parameter.user = true;
        }
    }
    Ok(())
}

fn charge_text(
    ctx: &DecodeContext<'_>,
    text: &CatiaRelationExpression,
    operation: &'static str,
) -> Result<(), CodecError> {
    let length = text
        .expression
        .value
        .len()
        .checked_add(text.type_signature.value.len())
        .ok_or_else(|| CodecError::malformed("CATIA formula text length overflow"))?;
    ctx.retain_bytes(u64_from_index(length), operation)
}

fn parameter_target(reference: &ParameterRef) -> Option<&ParameterId> {
    match &reference.target {
        RefTarget::Parameter(id) => Some(id),
        RefTarget::External { .. } => None,
    }
}

fn is_false(entity: &CatiaEntityRecord, catalog: &CatiaCatalog) -> bool {
    named_value(entity, catalog).is_some_and(|named| named.value == StoredValue::Boolean(false))
}

struct RelationReading {
    expression: Expression,
    inputs: Vec<ParameterId>,
    result: Option<Value>,
}

type KnownReading<'a> = (
    &'a [CatiaRelationParameterDependency],
    Option<RelationReading>,
);

#[derive(Default)]
struct Readings<'a>(HashMap<&'a str, Vec<KnownReading<'a>>>);

impl<'a> Readings<'a> {
    fn of(
        &mut self,
        expression: &'a CatiaEntityRecord,
        relation: &'a CatiaFormulaRelation,
        read: impl FnOnce() -> Option<RelationReading>,
    ) -> Option<&RelationReading> {
        let inputs = relation.parameter_dependencies.as_slice();
        let known = self.0.entry(expression.id.as_str()).or_default();
        let index = match known.iter().position(|(other, _)| *other == inputs) {
            Some(index) => index,
            None => {
                known.push((inputs, read()));
                known.len().checked_sub(1)?
            }
        };
        known.get(index)?.1.as_ref()
    }
}

fn read_relation(
    text: &CatiaRelationExpression,
    signature: Option<&CatiaRelationTypeSignature>,
    relation: &CatiaFormulaRelation,
    inputs: &[Option<Operand>],
    result: &ValueKind,
    candidates: &Candidates,
) -> Option<RelationReading> {
    let dependencies = &relation.parameter_dependencies;
    let symbols = dependencies
        .iter()
        .map(|dependency| {
            let index = formula_input_index(&dependency.symbol, signature, inputs.len())?;
            let operand = inputs.get(index)?.as_ref()?;
            Some((dependency.symbol.as_str(), operand))
        })
        .collect::<Option<HashMap<_, _>>>()?;
    let occurrences = dependencies
        .iter()
        .map(|dependency| (dependency.source_offset, dependency.symbol.clone()))
        .collect::<Vec<_>>();
    let text = text.expression.value.as_str();
    read_text(text, &occurrences, &symbols, result, candidates)
}

fn read_text(
    text: &str,
    occurrences: &[(u64, String)],
    symbols: &HashMap<&str, &Operand>,
    result: &ValueKind,
    candidates: &Candidates,
) -> Option<RelationReading> {
    let mut read = Vec::new();
    let mut known = HashSet::new();
    for (_, symbol) in occurrences {
        if let Some(Operand::Parameter(reference, _)) = symbols.get(symbol.as_str()) {
            let id = parameter_target(reference)?;
            if known.insert(id) {
                read.push(id.clone());
            }
        }
    }
    let (neutral, value) = match expression::read(text, symbols, result)? {
        Reading::Opaque => (None, None),
        Reading::Tree { tree, exact } => {
            let stored =
                &mut |reference: &ParameterRef| candidates.stored(parameter_target(reference)?);
            let value = match evaluate(&tree, stored) {
                Ok(value) => Some(value),
                Err(EvalError::Unbound(_)) => None,
                Err(_) => return None,
            };
            (exact.then_some(tree), value)
        }
    };
    let expression = neutral.map_or_else(
        || {
            let placed = placed_references(occurrences, symbols);
            Expression::source(ExpressionDialect::Catia, text, placed, [])
        },
        |tree| Expression::Neutral(Neutral(tree)),
    );
    Some(RelationReading {
        expression,
        inputs: read,
        result: value,
    })
}

fn placed_references<'a>(
    occurrences: &'a [(u64, String)],
    symbols: &'a HashMap<&'a str, &'a Operand>,
) -> impl Iterator<Item = (Range<usize>, ParameterRef)> + 'a {
    occurrences.iter().filter_map(|(offset, symbol)| {
        let Operand::Parameter(reference, _) = symbols.get(symbol.as_str())? else {
            return None;
        };
        let start = usize::try_from(*offset).ok()?;
        start
            .checked_add(symbol.len())
            .map(|end| (start..end, reference.clone()))
    })
}

fn native_option(name: &str, value: NativeOption) -> Option<(CodecName, NativeOption)> {
    Some((
        CodecName::new(&cadmpeg_ir::codec_id!("catia"), name)?,
        value,
    ))
}

fn native_text(name: &str, text: &str) -> Option<(CodecName, NativeOption)> {
    native_option(name, NativeOption::text(text))
}

fn native_integer(name: &str, value: i32) -> Option<(CodecName, NativeOption)> {
    native_option(
        name,
        NativeOption::Integer(Dimension::Literal(value.into())),
    )
}

fn native_flag(name: &str) -> Option<(CodecName, NativeOption)> {
    native_option(name, NativeOption::Bool(Dimension::Literal(true)))
}

fn agree(stored: &Value, result: &Value) -> bool {
    stored.agrees(result, &Tolerances::default(), false)
}

#[derive(Default)]
pub(crate) struct LegacyParameterTransfer {
    pub(crate) parameters: usize,
    pub(crate) unitless: usize,
    pub(crate) unnamed: usize,
    pub(crate) unread: usize,
}

#[derive(Clone, Copy)]
enum LegacyModelingScope<'a> {
    Unbounded,
    Unresolved,
    Container(&'a crate::native::CatiaOuterContainerBinding),
}

impl<'a> LegacyModelingScope<'a> {
    fn of(native: &'a CatiaNative, graph_scope: &crate::object_graph::ModelingGraphScope) -> Self {
        if graph_scope.is_unscoped() {
            return Self::Unbounded;
        }
        native
            .object_graphs
            .iter()
            .find(|graph| graph_scope.contains(graph.id.as_str()))
            .filter(|graph| graph.legacy_run.is_none())
            .and_then(|graph| graph.outer_container.as_ref())
            .map_or(Self::Unresolved, Self::Container)
    }
}

fn inline_value_type(name: &str) -> ValueType {
    match name.rsplit('_').next().unwrap_or(name) {
        "Diameter" | "CBDiameter" | "Radius" => ValueType::Length,
        _ => ValueType::Real,
    }
}

fn unresolved_document_run(
    run: &CatiaLegacyEntityRun,
    modeling_scope: LegacyModelingScope<'_>,
) -> bool {
    if !matches!(modeling_scope, LegacyModelingScope::Unresolved) {
        return false;
    }
    run.outer_container.as_ref().is_some_and(|container| {
        matches!(container.class_name.as_str(), "CATPrtCont" | "CATProdCont")
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LegacyReading {
    Stated,
    Unitless,
}

fn legacy_typed_value(
    typed: &CatiaLegacyTypedValue,
) -> Option<(ValueType, StoredValue<'_>, LegacyReading)> {
    let type_name = typed.type_name.as_deref();
    Some(match &typed.value {
        Some(CatiaLegacyValue::Real { bits }) => {
            let (value_type, reading) = match (typed.kind, type_name) {
                (design_records::QUANTITY, Some("LENGTH")) => {
                    (ValueType::Length, LegacyReading::Stated)
                }
                (design_records::QUANTITY, Some("ANGLE")) => {
                    (ValueType::Angle, LegacyReading::Stated)
                }
                (design_records::PLAIN_REAL, _) => (ValueType::Real, LegacyReading::Stated),
                _ => (ValueType::Real, LegacyReading::Unitless),
            };
            let stored = StoredValue::Real(f64::from_bits(*bits));
            (value_type, stored, reading)
        }
        Some(CatiaLegacyValue::Integer { value }) => {
            let stored = StoredValue::Integer(*value);
            match (typed.kind, type_name, value) {
                (design_records::PLAIN_INTEGER, ..) => {
                    (ValueType::Integer, stored, LegacyReading::Stated)
                }
                (_, Some("Boolean"), 1 | 2) => (
                    ValueType::Boolean,
                    StoredValue::Boolean(*value == 2),
                    LegacyReading::Stated,
                ),
                _ => (ValueType::Integer, stored, LegacyReading::Unitless),
            }
        }
        Some(CatiaLegacyValue::Text { value }) => (
            ValueType::Text,
            StoredValue::Text(value),
            LegacyReading::Stated,
        ),
        None if typed.kind == design_records::STRING => {
            (ValueType::Text, StoredValue::Unread, LegacyReading::Stated)
        }
        Some(CatiaLegacyValue::Entry { .. }) | None => return None,
    })
}

fn admit_legacy_run(
    ctx: &DecodeContext<'_>,
    candidates: &mut Candidates,
    transfer: &mut LegacyParameterTransfer,
    run: &CatiaLegacyEntityRun,
    restated: Option<u64>,
) -> Result<(), CodecError> {
    let mut admit = |key: String, name: &str, value: (ValueType, StoredValue<'_>), at: u64| {
        let id = ParameterId::mint(format!("catia:legacy:parameter#{key}"))
            .map_err(CodecError::malformed)?;
        candidates.admit(ctx, id.clone(), name, value, (&run.id, at, false))?;
        Ok::<_, CodecError>(id)
    };
    let typed_values = run.typed_values.iter().filter(|_| restated.is_none());
    for typed in typed_values {
        let Some(name) = &typed.name else {
            add_count(
                &mut transfer.unnamed,
                1,
                "CATIA unnamed legacy value count overflow",
            )?;
            continue;
        };
        let record = run
            .identities
            .binary_search_by_key(&typed.entity_id, |identity| identity.entity_id)
            .ok()
            .and_then(|index| run.identities.get(index));
        let Some(record) = record else {
            add_count(
                &mut transfer.unnamed,
                1,
                "CATIA unnamed legacy value count overflow",
            )?;
            continue;
        };
        let Some((value_type, stored, reading)) = legacy_typed_value(typed) else {
            add_count(
                &mut transfer.unnamed,
                1,
                "CATIA unnamed legacy value count overflow",
            )?;
            continue;
        };
        admit(
            format!("value-{:016}", record.byte_offset),
            name,
            (value_type, stored),
            typed.byte_offset,
        )?;
        add_count(
            &mut transfer.parameters,
            1,
            "CATIA legacy parameter count overflow",
        )?;
        add_count(
            &mut transfer.unitless,
            usize::from(reading == LegacyReading::Unitless),
            "CATIA unitless legacy parameter count overflow",
        )?;
    }
    let mut inline = Vec::new();
    for field in &run.fields {
        let Some(CatiaLegacyValue::Real { bits }) = field.value else {
            continue;
        };
        let Some(role) = &field.role else {
            add_count(
                &mut transfer.unnamed,
                1,
                "CATIA unnamed legacy value count overflow",
            )?;
            continue;
        };
        let value = f64::from_bits(bits);
        if !value.is_finite() {
            add_count(
                &mut transfer.unread,
                1,
                "CATIA unread legacy value count overflow",
            )?;
            continue;
        }
        let value_type = inline_value_type(role);
        let id = admit(
            format!("inline-{:016}", field.value_byte_offset),
            role,
            (value_type, StoredValue::Real(value)),
            field.value_byte_offset,
        )?;
        if let Some(graph) = restated {
            inline.push((id, member_feature_id(graph, field.entity_id)?));
        }
        add_count(
            &mut transfer.parameters,
            1,
            "CATIA legacy parameter count overflow",
        )?;
        add_count(
            &mut transfer.unitless,
            usize::from(value_type == ValueType::Real),
            "CATIA unitless legacy parameter count overflow",
        )?;
    }
    for (id, feature) in inline {
        if let Some(candidate) = candidates.0.get_mut(&id) {
            candidate.parameter.feature = Some(feature);
        }
    }
    Ok(())
}

fn collect_legacy_parameters(
    ctx: &DecodeContext<'_>,
    native: &CatiaNative,
    candidates: &mut Candidates,
    graph_scope: &crate::object_graph::ModelingGraphScope,
) -> Result<LegacyParameterTransfer, CodecError> {
    let modeling_scope = LegacyModelingScope::of(native, graph_scope);
    let mut transfer = LegacyParameterTransfer::default();
    for run in &native.legacy_entity_runs {
        let restated = native
            .object_graphs
            .iter()
            .find(|graph| graph.legacy_run == Some(run.catalog_offset))
            .filter(|graph| graph_scope.contains(&graph.id))
            .map(|graph| graph.byte_offset);
        if restated.is_some()
            || outer_container_in_scope(run.outer_container.as_ref(), modeling_scope)
            || unresolved_document_run(run, modeling_scope)
        {
            admit_legacy_run(ctx, candidates, &mut transfer, run, restated)?;
        }
    }
    Ok(transfer)
}

fn outer_container_in_scope(
    binding: Option<&crate::native::CatiaOuterContainerBinding>,
    modeling_scope: LegacyModelingScope<'_>,
) -> bool {
    match modeling_scope {
        LegacyModelingScope::Unbounded => true,
        LegacyModelingScope::Unresolved => false,
        LegacyModelingScope::Container(modeling_container) => binding == Some(modeling_container),
    }
}

fn neutral_parameter_id(native_id: &str) -> Result<ParameterId, CodecError> {
    crate::ids::neutral_history_id(native_id, &cadmpeg_ir::identity_component!("parameter"))
        .map(ParameterId::from)
}

#[cfg(test)]
mod tests;
