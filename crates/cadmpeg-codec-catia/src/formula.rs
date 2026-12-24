// SPDX-License-Identifier: Apache-2.0
//! Transfer of CATIA named values and their relations to parameters.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{cache_value, evaluate, EvalError, Value};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken, Neutral};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::scalar::FiniteReal;

use crate::design_v11::history::member_feature_id;
use crate::legacy_entity::design_records;
use crate::native::display::stated_text;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::named_records::{graph_catalogs, NamedRecords};
use crate::native::named_value::{named_value, NamedValue, StoredValue};
use crate::native::properties::Properties;
use crate::native::{
    relation_symbol_input, CatiaCatalog, CatiaEntityReference, CatiaFormulaRelation,
    CatiaLegacyEntityRun, CatiaLegacyTypedValue, CatiaLegacyValue, CatiaNative,
    CatiaRelationExpression, CatiaRelationParameterDependency,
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

/// The relative difference within which an evaluated result is the stored
/// one.
const RESULT_RELATIVE_TOLERANCE: f64 = 1e-9;

/// The difference, in canonical units, within which a result that cancels to
/// zero is the stored one.
const RESULT_ZERO_TOLERANCE: f64 = 1e-12;

/// The property that has the name of a value which its record stores.
const OWN_NAME: &str = "name";

const FORMULA_TEXT_OPERATION: &str = "retain CATIA formula output expression";

/// Admits the members of the parameter sets in scope and the named values that
/// the relations in scope read or drive, and gives each output its relation.
/// The relations of the graph of `product` are in scope, and the user's values
/// of its definitions are admitted.
pub(crate) fn transfer_parameters<'a>(
    ctx: &DecodeContext<'_>,
    named: &NamedRecords<'a>,
    native: &'a CatiaNative,
    graph_scope: &crate::decode::ModelingGraphScope,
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
        output_counts: HashMap::new(),
        relations: HashSet::new(),
    };
    for (relation_entity, relation) in native
        .entity_records
        .iter()
        .filter(|entity| in_scope(entity.object_graph.as_str()))
        .filter_map(|entity| Some((entity, entity.formula_relation()?)))
    {
        transfer.untransferred_formula_count += 1;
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
                let index = relation_symbol_input(&input.parameter)?;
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
            transfer.untransferred_formula_count -= 1;
            transfer.inactive_formula_count += 1;
            continue;
        }
        if let Some(entity) = output_entity {
            *drivers.output_counts.entry(entity.id.as_str()).or_default() += 1;
        }
        let mut operands = relation.inputs.iter().chain([&relation.output_entity]);
        if operands.any(|operand| operand.reference.is_null()) {
            transfer.untransferred_formula_count -= 1;
            transfer.external_formula_count += 1;
            continue;
        }
        let (Some(expression_entity), Some(text), Some(_)) = (expression_entity, text, signature)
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
            read_relation(text, relation, &inputs, &kind, &candidates)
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
                dropped_references: reading.dropped_references,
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
            .and_then(|entity| drivers.output_counts.get(entity))
            == Some(&1)
    });
    for output in cyclic(&drivers.definitions) {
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
    transfer.untransferred_formula_count -= drivers.definitions.len();
    for (output, definition) in std::mem::take(&mut drivers.definitions) {
        transfer.unchecked_formula_count += usize::from(!definition.checked);
        transfer.dropped_reference_count += definition.dropped_references;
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
        rule.assign(&drivers.output_counts, &mut candidates, &mut transfer);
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
        transfer.typed_parameter_count += usize::from(candidate.from_entity);
        transfer.unread_value_count +=
            usize::from(candidate.from_entity && candidate.parameter.value.is_none());
        transfer.assumed_unit_count += usize::from(candidate.value_type.assumes_unit());
        transfer.native_quantity_count +=
            usize::from(matches!(candidate.parameter.kind, ValueKind::Native(_)));
        transfer.domain_count += usize::from(candidate.bounded);
        transfer.external_parameter_count += usize::from(candidate.external);
        transfer.parameters.push(candidate.parameter);
    }
    parameter_names::normalize(&mut transfer.parameters)?;
    Ok(transfer)
}

#[derive(Default)]
pub(crate) struct FormulaTransfer {
    pub(crate) typed_parameter_count: usize,
    /// Active formula relations in scope whose output does not carry the
    /// expression.
    pub(crate) untransferred_formula_count: usize,
    /// Active formula relations in scope that read or drive a parameter of
    /// another document.
    pub(crate) external_formula_count: usize,
    /// Active relations in scope, other than formulas and equivalences, that
    /// name a parameter of another document.
    pub(crate) external_relation_count: usize,
    /// The user's values that repeat a parameter of another document.
    pub(crate) external_parameter_count: usize,
    /// Formula relations in scope that the document holds inactive.
    pub(crate) inactive_formula_count: usize,
    /// Transferred formulas whose stored result no evaluation confirms.
    pub(crate) unchecked_formula_count: usize,
    /// Checks in scope whose predicate defines their result.
    pub(crate) check_count: usize,
    /// Active rules and laws in scope that state no program.
    pub(crate) untransferred_rule_count: usize,
    /// Rules and laws in scope that the document holds inactive.
    pub(crate) inactive_rule_count: usize,
    /// Programs with a stored output that no evaluation confirms.
    pub(crate) unchecked_rule_count: usize,
    /// Programs that are laws.
    pub(crate) law_count: usize,
    pub(crate) reaction_count: usize,
    pub(crate) rule_base_count: usize,
    pub(crate) optimization_count: usize,
    /// Design tables that bind a parameter and state no configuration.
    pub(crate) unstated_table_count: usize,
    /// Parameters with a list or a range of permitted values.
    pub(crate) domain_count: usize,
    /// Parameters of a quantity without a neutral form.
    pub(crate) native_quantity_count: usize,
    /// Parameters of entity records whose stored value has no reading.
    pub(crate) unread_value_count: usize,
    /// Non-set members of parameter sets whose record holds no read named value.
    pub(crate) unread_set_member_count: usize,
    /// Parameters whose stored number has an assumed unit.
    pub(crate) assumed_unit_count: usize,
    /// Resolved parameter references in source expressions dropped because their
    /// byte offset did not slice cleanly.
    pub(crate) dropped_reference_count: usize,
    pub(crate) legacy: LegacyParameterTransfer,
    pub(crate) consumed_object_records: HashSet<String>,
    /// The expression entities that relations other than formulas select.
    pub(crate) knowledge_expressions: HashSet<String>,
    /// The admitted parameters, in source order, after their names are made unique.
    pub(crate) parameters: Vec<Parameter>,
    /// The rules and the laws, in source order.
    pub(crate) programs: Vec<Program>,
    /// The table whose rows configure the part.
    pub(crate) table: Option<Table>,
}

/// The formula of one output parameter.
struct Definition<'a> {
    expression: Expression,
    inputs: Vec<ParameterId>,
    /// Its evaluated result is the stored value, or no value is stored.
    checked: bool,
    /// Resolved parameter references omitted from source expression tokens.
    dropped_references: usize,
    /// The records that state the formula.
    records: [Option<&'a CatiaEntityRecord>; 3],
}

/// A parameter and the reading of its record.
struct Candidate {
    parameter: Parameter,
    value_type: ValueType,
    source_order: u64,
    /// Its record is an entity record, not a legacy run.
    from_entity: bool,
    /// The record states a list or a range of permitted values.
    bounded: bool,
    /// The value repeats a parameter of another document.
    external: bool,
}

impl Candidate {
    /// States that the value repeats a parameter of another document.
    fn mark_external(&mut self) {
        self.external = true;
        self.parameter.options.extend(native_flag("external"));
    }
}

/// The admitted parameters by identity.
#[derive(Default)]
struct Candidates(BTreeMap<ParameterId, Candidate>);

impl Candidates {
    /// Admits a parameter that holds `stored`.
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
            None => (source_expression(Vec::new(), Vec::new()), None),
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

    /// Admits the named value `named` of `entity`, with the name and the
    /// permitted values that the properties of its record state.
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

    /// The parameter that `entity` is as a member of a parameter set. A value
    /// type without a neutral quantity gives a parameter of a native kind,
    /// which holds the stored number. An admitted parameter keeps its kind,
    /// its value, and its definition. `None` where the entity holds no named
    /// value.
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
                    ParameterDefinition::Expression(source_expression(Vec::new(), Vec::new()));
                if let Some(tolerance) = parameter.tolerance.take() {
                    parameter
                        .options
                        .extend(domain::tolerance_native(tolerance));
                }
            }
        }
        Ok(self.0.get_mut(&id))
    }

    /// The operand that `entity` is in a relation that declares it as
    /// `declared`. A named value is admitted as a parameter. Its record
    /// states its type, or the declaration where the record names no known
    /// type. `None` where the record and the declaration state two types.
    fn operand(
        &mut self,
        ctx: &DecodeContext<'_>,
        entity: &CatiaEntityRecord,
        catalog: &CatiaCatalog,
        declared: Option<&str>,
    ) -> Result<Option<Operand>, CodecError> {
        let declared = declared.and_then(ValueType::of_name);
        let id = neutral_parameter_id(&entity.id)?;
        let reference = ParameterRef {
            target: RefTarget::Parameter(id.clone()),
            through: None,
        };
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

    /// The stored value of the parameter `id`.
    fn stored(&self, id: &ParameterId) -> Option<Value> {
        let parameter = &self.0.get(id)?.parameter;
        cache_value(&parameter.kind, parameter.value.as_ref()?)
    }

    /// Whether an evaluation confirms the stored value of an output, or `None`
    /// when it contradicts that value. An output without a stored value has
    /// nothing to confirm.
    fn confirmed(&self, output: &ParameterId, result: Option<&Value>) -> Option<bool> {
        match (self.stored(output), result) {
            (Some(stored), Some(result)) => agree(&stored, result).then_some(true),
            (stored, _) => Some(stored.is_none()),
        }
    }
}

/// Admits each value of a restated run in scope whose record stores a name of
/// its own.
fn admit_restated_values(
    ctx: &DecodeContext<'_>,
    native: &CatiaNative,
    catalogs: &HashMap<&str, &CatiaCatalog>,
    graph_scope: &crate::decode::ModelingGraphScope,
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

/// The type that the record of `named` states. A text needs no quantity, so it
/// is a text under each type name.
fn stated_type(named: &NamedValue<'_>) -> Option<ValueType> {
    ValueType::of_name(named.value_type)
        .or_else(|| matches!(named.value, StoredValue::Text(_)).then_some(ValueType::Text))
}

/// Admits the user's values of the definitions of `product` by the user's
/// names.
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

/// Charges the expression and the signature of a relation before they are
/// parsed. Many relations can select one text.
fn charge_text(
    ctx: &DecodeContext<'_>,
    text: &CatiaRelationExpression,
    operation: &'static str,
) -> Result<(), CodecError> {
    let length = text.expression.value.len() + text.type_signature.value.len();
    ctx.retain_bytes(u64_from_index(length), operation)
}

fn parameter_target(reference: &ParameterRef) -> Option<&ParameterId> {
    match &reference.target {
        RefTarget::Parameter(id) => Some(id),
        RefTarget::External { .. } => None,
    }
}

/// Whether `entity` is a `Boolean` value that is false.
fn is_false(entity: &CatiaEntityRecord, catalog: &CatiaCatalog) -> bool {
    named_value(entity, catalog).is_some_and(|named| named.value == StoredValue::Boolean(false))
}

/// The expression of a relation and its value at the stored inputs.
struct RelationReading {
    expression: Expression,
    /// Parameters that the expression names, without a repeated one.
    inputs: Vec<ParameterId>,
    /// `None` where an operand or a function has no value here.
    result: Option<Value>,
    /// Resolved parameter references omitted from source expression tokens.
    dropped_references: usize,
}

/// The inputs of a relation, and the reading of its expression with them.
type KnownReading<'a> = (
    &'a [CatiaRelationParameterDependency],
    Option<RelationReading>,
);

/// The readings of the expression entities. Relations that apply one
/// expression entity to equal inputs share its reading.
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
        let index = known
            .iter()
            .position(|(other, _)| *other == inputs)
            .unwrap_or_else(|| {
                known.push((inputs, read()));
                known.len() - 1
            });
        known.get(index)?.1.as_ref()
    }
}

/// Reads the text of `relation` with its `inputs` as operands, as a value of
/// the kind `result`. `None` where a symbol names no operand, or as
/// [`read_text`].
fn read_relation(
    text: &CatiaRelationExpression,
    relation: &CatiaFormulaRelation,
    inputs: &[Option<Operand>],
    result: &ValueKind,
    candidates: &Candidates,
) -> Option<RelationReading> {
    let dependencies = &relation.parameter_dependencies;
    let symbols = dependencies
        .iter()
        .map(|dependency| {
            let index = relation_symbol_input(&dependency.symbol)?;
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

/// Reads `text` as a value of the kind `result`. `occurrences` holds each
/// symbol of the text and its byte offset. `None` where the text has no
/// reading, or the evaluation fails at the stored inputs.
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
    let (expression, dropped_references) = match neutral {
        Some(tree) => (Expression::Neutral(Neutral(tree)), 0),
        None => source_text(text, occurrences, symbols),
    };
    Some(RelationReading {
        expression,
        inputs: read,
        result: value,
        dropped_references,
    })
}

fn source_expression(
    tokens: Vec<ExpressionToken<ParameterRef>>,
    unplaced: Vec<ParameterRef>,
) -> Expression {
    Expression::Source {
        dialect: ExpressionDialect::Catia,
        tokens,
        unplaced,
    }
}

/// The text with each symbol of a parameter as a reference. A `Source`
/// expression holds a text token, so a text that is one symbol stays text and
/// states its reference unplaced.
fn source_text(
    text: &str,
    occurrences: &[(u64, String)],
    symbols: &HashMap<&str, &Operand>,
) -> (Expression, usize) {
    let (tokens, dropped) = reference_tokens(text, occurrences, symbols);
    if let [ExpressionToken::Reference(reference)] = tokens.as_slice() {
        let unplaced = vec![reference.clone()];
        return (
            source_expression(vec![ExpressionToken::Text(text.to_owned())], unplaced),
            dropped,
        );
    }
    (source_expression(tokens, Vec::new()), dropped)
}

/// `text` as tokens, with each symbol of a parameter as a reference, and the
/// count of resolved parameter references omitted because their byte offset
/// did not slice cleanly.
fn reference_tokens(
    text: &str,
    occurrences: &[(u64, String)],
    symbols: &HashMap<&str, &Operand>,
) -> (Vec<ExpressionToken<ParameterRef>>, usize) {
    let mut tokens = Vec::new();
    let mut at = 0;
    let mut dropped = 0;
    for (offset, symbol) in occurrences {
        let Some(Operand::Parameter(reference, _)) = symbols.get(symbol.as_str()) else {
            continue;
        };
        let Some(before) = usize::try_from(*offset)
            .ok()
            .and_then(|start| text.get(at..start))
        else {
            dropped += 1;
            continue;
        };
        if !before.is_empty() {
            tokens.push(ExpressionToken::Text(before.to_owned()));
        }
        tokens.push(ExpressionToken::Reference(reference.clone()));
        at += before.len() + symbol.len();
    }
    if let Some(rest) = text.get(at..).filter(|rest| !rest.is_empty()) {
        tokens.push(ExpressionToken::Text(rest.to_owned()));
    }
    (tokens, dropped)
}

/// The native option `catia:<name>`.
fn native_option(name: &str, value: NativeOption) -> Option<(CodecName, NativeOption)> {
    Some((
        CodecName::new(&cadmpeg_ir::codec_id!("catia"), name)?,
        value,
    ))
}

fn text_value(text: &str) -> Option<NativeOption> {
    match NonBlankString::new(text.to_owned()) {
        Some(text) => Some(NativeOption::Text(Dimension::Literal(text))),
        None => BlankText::new(text.to_owned()).map(NativeOption::Blank),
    }
}

fn native_text(name: &str, text: &str) -> Option<(CodecName, NativeOption)> {
    native_option(name, text_value(text)?)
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

/// Whether two numbers are one stored value.
fn agree_numbers(stored: f64, value: f64) -> bool {
    let difference = (stored - value).abs();
    difference <= RESULT_RELATIVE_TOLERANCE * stored.abs().max(value.abs())
        || difference <= RESULT_ZERO_TOLERANCE
}

fn agree(stored: &Value, result: &Value) -> bool {
    match (stored, result) {
        (
            Value::Number {
                value: stored,
                quantity: declared,
            },
            Value::Number { value, quantity },
        ) => declared == quantity && agree_numbers(stored.get(), value.get()),
        (stored, result) => stored == result,
    }
}

/// The outputs that depend on themselves, and those that read one of them.
fn cyclic(definitions: &BTreeMap<ParameterId, Definition<'_>>) -> Vec<ParameterId> {
    let mut open = HashMap::new();
    let mut readers = HashMap::<&ParameterId, Vec<&ParameterId>>::new();
    let mut settled = Vec::new();
    for (output, definition) in definitions {
        let mut driven = 0_usize;
        for input in &definition.inputs {
            if definitions.contains_key(input) {
                readers.entry(input).or_default().push(output);
                driven += 1;
            }
        }
        if driven == 0 {
            settled.push(output);
        } else {
            open.insert(output, driven);
        }
    }
    while let Some(output) = settled.pop() {
        for reader in readers.remove(output).into_iter().flatten() {
            let Some(driven) = open.get_mut(reader) else {
                continue;
            };
            *driven -= 1;
            if *driven == 0 {
                open.remove(reader);
                settled.push(reader);
            }
        }
    }
    open.into_keys().cloned().collect()
}

#[derive(Default)]
pub(crate) struct LegacyParameterTransfer {
    pub(crate) parameters: usize,
    /// Legacy values whose role or type states no known quantity.
    pub(crate) unitless: usize,
    /// Legacy values that no text states: an inline value without a role, or a
    /// typed value without a name, identity, or reading.
    pub(crate) unnamed: usize,
    /// Legacy inline values whose stored real number is not finite.
    pub(crate) unread: usize,
}

#[derive(Clone, Copy)]
enum LegacyModelingScope<'a> {
    Unbounded,
    /// The containers of a part and of its product.
    Unresolved,
    Container(&'a crate::native::CatiaOuterContainerBinding),
}

impl<'a> LegacyModelingScope<'a> {
    fn of(native: &'a CatiaNative, graph_scope: &crate::decode::ModelingGraphScope) -> Self {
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

/// A final role segment `Diameter`, `CBDiameter`, or `Radius` is millimetres.
/// Other roles carry the stored real without a unit.
fn inline_value_type(name: &str) -> ValueType {
    match name.rsplit('_').next().unwrap_or(name) {
        "Diameter" | "CBDiameter" | "Radius" => ValueType::Length,
        _ => ValueType::Real,
    }
}

/// `CATPrtCont` or `CATProdCont` still holds values when no modeling graph
/// resolves, and when a legacy run is the design of the part.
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
    /// The stored number of an unknown quantity or enumeration.
    Unitless,
}

/// The type and the value of a legacy named value. A real of an unknown quantity
/// is a `Real`, and the number of an enumeration value is an `Integer`.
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

/// Admits the inline values of `run`, and its named typed values where no
/// graph restates it. The feature of a record with an inline value has the key
/// of its entity in the graph at `restated`.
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
            transfer.unnamed += 1;
            continue;
        };
        let record = run
            .identities
            .binary_search_by_key(&typed.entity_id, |identity| identity.entity_id)
            .ok()
            .and_then(|index| run.identities.get(index));
        let Some(record) = record else {
            transfer.unnamed += 1;
            continue;
        };
        let Some((value_type, stored, reading)) = legacy_typed_value(typed) else {
            transfer.unnamed += 1;
            continue;
        };
        admit(
            format!("value-{:016}", record.byte_offset),
            name,
            (value_type, stored),
            typed.byte_offset,
        )?;
        transfer.parameters += 1;
        transfer.unitless += usize::from(reading == LegacyReading::Unitless);
    }
    let mut inline = Vec::new();
    for field in &run.fields {
        let Some(CatiaLegacyValue::Real { bits }) = field.value else {
            continue;
        };
        let Some(role) = &field.role else {
            transfer.unnamed += 1;
            continue;
        };
        let value = f64::from_bits(bits);
        if !value.is_finite() {
            transfer.unread += 1;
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
        transfer.parameters += 1;
        transfer.unitless += usize::from(value_type == ValueType::Real);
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
    graph_scope: &crate::decode::ModelingGraphScope,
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
