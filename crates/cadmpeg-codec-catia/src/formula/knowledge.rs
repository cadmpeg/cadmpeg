// SPDX-License-Identifier: Apache-2.0
//! Parameter sets and the relations other than formulas (`catia.md` §7.3.5).

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken, Neutral, Node};
use cadmpeg_ir::design::ids::{ParameterId, ParameterProgramId};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::program::ProgramBody;
use cadmpeg_ir::design::units::ValueKind;

use super::expression::Operand;
use super::program::Program as Statements;
use super::record::Program;
use super::{
    agree, charge_text, is_false, native_text, parameter_target, read_text, reference_tokens,
    Candidates, Definition, FormulaTransfer,
};
use crate::decode::ModelingGraphScope;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::named_value::StoredValue;
use crate::native::{relation_symbols, CatiaRelationExpression, CatiaRelationTypeInput};

const PARAMETER_SET: &str = "ParameterSet";
/// Second name of a set that holds the parameters of other documents.
const EXTERNAL_SET: &str = "ExternalParameterSet";
const EQUIVALENCE: &str = "EquivalentDimensions";
const CHECK: &str = "RelationExpCtr";
const RULE: &str = "RelationExpPg";
const LAW: &str = "CkeLaw";
/// Classes of the records whose text has no neutral record.
const REACTION: &str = "kweReaction";
const ACTION: &str = "kweAction";
const RULE_BASES: [&str; 2] = ["CATKWERuleBase", "RuleBase"];
const OPTIMIZATION: &str = "OptOptimizationSet";

const PROGRAM_TEXT_OPERATION: &str = "retain CATIA rule text";
pub(super) const OPTION_TEXT_OPERATION: &str = "retain CATIA parameter option text";

/// The relations that drive parameters, as the formulas state them.
pub(super) struct Drivers<'a> {
    pub(super) definitions: BTreeMap<ParameterId, Definition<'a>>,
    /// The active relations that drive each output, by entity record.
    pub(super) output_counts: HashMap<&'a str, usize>,
    /// The records that a transferred relation reads completely.
    pub(super) relations: HashSet<&'a str>,
}

/// A rule or a law and the outputs that its signature names.
pub(super) struct Rule<'a> {
    program: Program,
    /// The tokens of its text, which state a rule that has no neutral body.
    tokens: Vec<ExpressionToken<ParameterRef>>,
    /// Every output that is a parameter, with its entity record.
    outputs: Vec<(ParameterId, &'a str)>,
    /// Every output is a parameter that a statement assigns.
    closed: bool,
    checked: bool,
    law: bool,
    dropped_references: usize,
    /// The records that state the rule.
    pub(super) records: [&'a CatiaEntityRecord; 2],
}

/// The named records of the document, and the graphs that model the part or
/// the product.
pub(super) struct Knowledge<'s, 'c, 'n, 'a> {
    pub(super) ctx: &'s DecodeContext<'c>,
    pub(super) named: &'n NamedRecords<'a>,
    pub(super) scope: &'s ModelingGraphScope,
    pub(super) product_graph: Option<&'s str>,
}

impl<'n, 'a> Knowledge<'_, '_, 'n, 'a> {
    pub(super) fn records(&self) -> impl Iterator<Item = &'n NamedRecord<'a>> + '_ {
        let named = self.named;
        named
            .graphs()
            .iter()
            .filter(|graph| self.scope.contains(graph.id) || self.product_graph == Some(graph.id))
            .flat_map(move |graph| named.records(graph))
    }

    /// The members of the list `field` of `record`. `None` holds the place of
    /// a member that is no record of the graph.
    pub(super) fn members(
        &self,
        record: &NamedRecord<'_>,
        field: &str,
    ) -> Result<Vec<Option<&'n NamedRecord<'a>>>, CodecError> {
        let members = record.fields().members(field);
        self.ctx.charge_entities(
            u64_from_index(members.len()),
            "resolve CATIA relation member list",
        )?;
        Ok(members
            .into_iter()
            .map(|id| self.named.record(&record.entity.object_graph, id?))
            .collect())
    }

    /// The expressions that a relation other than a formula selects, in every
    /// graph.
    pub(super) fn expressions(&self) -> HashSet<String> {
        self.named
            .graphs()
            .iter()
            .flat_map(|graph| self.named.records(graph))
            .filter(|record| [CHECK, RULE, LAW, ACTION].contains(&record.class()))
            .filter_map(|record| Some(self.text(record)?.0.id.clone()))
            .collect()
    }

    /// Whether the `active` value of `record` is not false.
    pub(super) fn is_active(&self, record: &NamedRecord<'_>) -> bool {
        self.named
            .target(record, "active")
            .is_none_or(|active| !is_false(active.entity, active.catalog))
    }

    /// Admits each member of each parameter set of the part and returns how
    /// many non-set members had no read named value. The structure of a
    /// product gives the values of its own sets.
    pub(super) fn admit_sets(&self, candidates: &mut Candidates) -> Result<usize, CodecError> {
        let mut unread = 0;
        let of_part = |set: &NamedRecord<'_>| self.scope.contains(&set.entity.object_graph);
        for set in self
            .records()
            .filter(|it| it.class() == PARAMETER_SET && of_part(it))
        {
            let name = set.relation_alias();
            let external = set.second_name().is_some_and(|name| name == EXTERNAL_SET);
            for member in self.members(set, "Components")?.into_iter().flatten() {
                if member.class() == PARAMETER_SET {
                    continue;
                }
                let Some(candidate) = candidates.user(self.ctx, member.entity, member.catalog)?
                else {
                    unread += 1;
                    continue;
                };
                candidate.parameter.user = true;
                if external || member.repeats_parameter() {
                    candidate.mark_external();
                }
                if let Some(name) = name {
                    self.ctx
                        .retain_bytes(u64_from_index(name.len()), OPTION_TEXT_OPERATION)?;
                    let options = &mut candidate.parameter.options;
                    options.extend(native_text("parameter_set", name));
                }
            }
        }
        Ok(unread)
    }

    /// Reads the equivalences, the checks, the rules, and the laws.
    pub(super) fn relations(
        &self,
        candidates: &mut Candidates,
        drivers: &mut Drivers<'a>,
        transfer: &mut FormulaTransfer,
    ) -> Result<Vec<Rule<'a>>, CodecError> {
        let mut rules = Vec::new();
        for record in self.records() {
            let class = record.class();
            match class {
                EQUIVALENCE => self.equivalence(record, candidates, drivers, transfer)?,
                CHECK => self.check(record, candidates, drivers, transfer)?,
                RULE | LAW if !self.is_active(record) => transfer.inactive_rule_count += 1,
                RULE | LAW => {
                    count_external(record, transfer);
                    match self.rule(record, class == LAW, candidates, drivers)? {
                        Some(rule) => rules.push(rule),
                        None => transfer.untransferred_rule_count += 1,
                    }
                }
                REACTION => transfer.reaction_count += 1,
                OPTIMIZATION => transfer.optimization_count += 1,
                class if RULE_BASES.contains(&class) => transfer.rule_base_count += 1,
                _ => {}
            }
        }
        Ok(rules)
    }

    /// An equivalence is one formula for each output, whose expression is the
    /// parameter in the `value` field.
    fn equivalence(
        &self,
        record: &'n NamedRecord<'a>,
        candidates: &mut Candidates,
        drivers: &mut Drivers<'a>,
        transfer: &mut FormulaTransfer,
    ) -> Result<(), CodecError> {
        let value = match self.named.target(record, "value") {
            Some(value) => candidates.operand(self.ctx, value.entity, value.catalog, None)?,
            None => None,
        };
        let outputs = self.members(record, "paramout")?;
        if !self.is_active(record) {
            transfer.inactive_formula_count += outputs.len();
            return Ok(());
        }
        let external = if record.fields().links("value") == 0 {
            record.fields().links("paramout")
        } else {
            outputs.len()
        };
        transfer.external_formula_count += external;
        transfer.untransferred_formula_count += outputs.len() - external;
        for output in outputs.into_iter().flatten() {
            *drivers
                .output_counts
                .entry(output.entity.id.as_str())
                .or_default() += 1;
            let operand = candidates.operand(self.ctx, output.entity, output.catalog, None)?;
            let (
                Some(Operand::Parameter(value, value_kind)),
                Some(Operand::Parameter(output, kind)),
            ) = (&value, operand)
            else {
                continue;
            };
            let (Some(input), Some(output)) = (parameter_target(value), parameter_target(&output))
            else {
                continue;
            };
            if *value_kind != kind || matches!(kind, ValueKind::Native(_)) {
                continue;
            }
            let checked = match (candidates.stored(output), candidates.stored(input)) {
                (Some(stored), Some(value)) if agree(&stored, &value) => true,
                (Some(_), Some(_)) => continue,
                (None, _) => true,
                (Some(_), None) => false,
            };
            drivers.relations.insert(record.entity.id.as_str());
            drivers.definitions.insert(
                output.clone(),
                Definition {
                    expression: Expression::Neutral(Neutral(Node::Reference(value.clone()))),
                    inputs: vec![input.clone()],
                    checked,
                    dropped_references: 0,
                    records: [Some(record.entity), None, None],
                },
            );
        }
        Ok(())
    }

    /// A check is a formula whose output is its `result` value.
    fn check(
        &self,
        record: &'n NamedRecord<'a>,
        candidates: &mut Candidates,
        drivers: &mut Drivers<'a>,
        transfer: &mut FormulaTransfer,
    ) -> Result<(), CodecError> {
        if !self.is_active(record) {
            transfer.inactive_formula_count += 1;
            return Ok(());
        }
        transfer.untransferred_formula_count += 1;
        count_external(record, transfer);
        let Some((expression, text)) = self.text(record) else {
            return Ok(());
        };
        charge_text(self.ctx, text, super::FORMULA_TEXT_OPERATION)?;
        let Some(signature) = text.signature().filter(|it| it.outputs.is_empty()) else {
            return Ok(());
        };
        let inputs = self.operands(record, "paramin", &signature.inputs, candidates)?;
        let (Some(inputs), Some(result)) = (inputs, self.named.target(record, "result")) else {
            return Ok(());
        };
        let Some(Operand::Parameter(output, kind)) =
            candidates.operand(self.ctx, result.entity, result.catalog, Some("Boolean"))?
        else {
            return Ok(());
        };
        let Some(output) = parameter_target(&output) else {
            return Ok(());
        };
        let source = text.expression.value.as_str();
        let occurrences = relation_symbols(source);
        let symbols = symbols(&signature.inputs, &inputs);
        let Some(reading) = read_text(source, &occurrences, &symbols, &kind, candidates) else {
            return Ok(());
        };
        let checked = match (candidates.stored(output), &reading.result) {
            (Some(stored), Some(result)) if !agree(&stored, result) => return Ok(()),
            (Some(_), None) => false,
            _ => true,
        };
        if let Some(candidate) = candidates.0.get_mut(output) {
            let options = &mut candidate.parameter.options;
            if let Some(name) = record.relation_alias() {
                name.clone_into(&mut candidate.parameter.name);
            }
            let severity = self.named.target(record, "sever");
            if let Some(severity) = severity
                .and_then(NamedRecord::value)
                .and_then(|it| it.integer())
            {
                options.extend(super::native_integer("check_severity", severity));
            }
            if let Some(StoredValue::Text(message)) = self
                .named
                .target(record, "warning")
                .and_then(NamedRecord::value)
                .map(|value| value.value)
            {
                options.extend(native_text("check_message", message));
            }
        }
        transfer.check_count += 1;
        *drivers
            .output_counts
            .entry(result.entity.id.as_str())
            .or_default() += 1;
        drivers.relations.insert(record.entity.id.as_str());
        drivers.definitions.insert(
            output.clone(),
            Definition {
                expression: reading.expression,
                inputs: reading.inputs,
                checked,
                dropped_references: reading.dropped_references,
                records: [Some(record.entity), Some(expression), None],
            },
        );
        Ok(())
    }

    /// A rule, or a law, which is a rule over the stored values of its formal
    /// parameters. `None` where its signature does not name its inputs and
    /// outputs, or where the text gives an output another value than it
    /// stores.
    fn rule(
        &self,
        record: &'n NamedRecord<'a>,
        law: bool,
        candidates: &mut Candidates,
        drivers: &mut Drivers<'a>,
    ) -> Result<Option<Rule<'a>>, CodecError> {
        let targets = self.members(record, "paramout")?;
        for target in targets.iter().flatten() {
            *drivers
                .output_counts
                .entry(target.entity.id.as_str())
                .or_default() += 1;
        }
        let Some((expression, text)) = self.text(record) else {
            return Ok(None);
        };
        charge_text(self.ctx, text, PROGRAM_TEXT_OPERATION)?;
        let Some(signature) = text.signature() else {
            return Ok(None);
        };
        let inputs = self.operands(record, "paramin", &signature.inputs, candidates)?;
        let results = self.operands(record, "paramout", &signature.outputs, candidates)?;
        let (Some(inputs), Some(results)) = (inputs, results) else {
            return Ok(None);
        };
        let source = text.expression.value.as_str();
        let mut operands = symbols(&signature.inputs, &inputs);
        operands.extend(symbols(&signature.outputs, &results));
        let names = signature
            .outputs
            .iter()
            .map(|clause| clause.parameter.as_str())
            .collect::<Vec<_>>();
        let read = Statements::read(source, &operands, &names);
        let outcome = read
            .as_ref()
            .map(|read| read.run(&|id| candidates.stored(id)));
        let mut outputs = Vec::new();
        let mut checked = true;
        for (operand, target) in results.iter().zip(&targets) {
            let (Operand::Parameter(reference, _), Some(target)) = (operand, target) else {
                continue;
            };
            let Some(id) = parameter_target(reference) else {
                continue;
            };
            if let Some(stored) = candidates.stored(id) {
                match outcome.as_ref().map(|outcome| outcome.get(id)) {
                    Some(Some(Some(value))) if !agree(&stored, value) => return Ok(None),
                    Some(Some(None)) | None => checked = false,
                    Some(Some(Some(_)) | None) => {}
                }
            }
            outputs.push((id.clone(), target.entity.id.as_str()));
        }
        let closed = outputs.len() == results.len()
            && read.as_ref().is_some_and(|read| {
                let assigned = read.assigned();
                outputs.iter().all(|(id, _)| assigned.contains(id))
            });
        let (tokens, dropped_references) =
            reference_tokens(source, &relation_symbols(source), &operands);
        let body = read
            .and_then(Statements::into_statements)
            .map_or_else(|| source_body(tokens.clone()), ProgramBody::Neutral);
        let id = crate::ids::neutral_history_id(
            &record.entity.id,
            &cadmpeg_ir::identity_component!("program"),
        )?;
        drivers.relations.insert(record.entity.id.as_str());
        Ok(Some(Rule {
            program: Program {
                id: ParameterProgramId::from(id),
                name: relation_name(record),
                body,
            },
            tokens,
            outputs,
            closed,
            checked,
            law,
            dropped_references,
            records: [record.entity, expression],
        }))
    }

    /// The expression entity of `record` and its text.
    fn text(
        &self,
        record: &NamedRecord<'_>,
    ) -> Option<(&'a CatiaEntityRecord, &'a CatiaRelationExpression)> {
        let entity = self.named.target(record, "expression")?.entity;
        Some((entity, entity.relation_expression.as_ref()?))
    }

    /// The operand that each clause names: the member of the list `field` at
    /// its position. `None` where the list has another length.
    fn operands(
        &self,
        record: &NamedRecord<'_>,
        field: &str,
        clauses: &[CatiaRelationTypeInput],
        candidates: &mut Candidates,
    ) -> Result<Option<Vec<Operand>>, CodecError> {
        let members = self.members(record, field)?;
        if members.len() != clauses.len() {
            return Ok(None);
        }
        let mut operands = Vec::with_capacity(members.len());
        for (member, clause) in members.into_iter().zip(clauses) {
            let operand = match member {
                Some(member) => candidates.operand(
                    self.ctx,
                    member.entity,
                    member.catalog,
                    Some(&clause.input_type),
                )?,
                None => None,
            };
            operands.push(operand.unwrap_or(Operand::Unread));
        }
        Ok(Some(operands))
    }
}

impl Rule<'_> {
    /// Gives the outputs that only this rule drives to its program. A program
    /// with another output holds its source text.
    pub(super) fn assign(
        self,
        output_counts: &HashMap<&str, usize>,
        candidates: &mut Candidates,
        transfer: &mut FormulaTransfer,
    ) {
        let Self {
            mut program,
            tokens,
            outputs,
            closed,
            checked,
            law,
            dropped_references,
            records: _,
        } = self;
        let assigned = outputs
            .iter()
            .filter(|(_, entity)| output_counts.get(entity) == Some(&1))
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        if !closed || assigned.len() != outputs.len() || outputs.is_empty() {
            program.body = source_body(tokens);
        }
        for id in assigned {
            if let Some(candidate) = candidates.0.get_mut(id) {
                candidate.parameter.definition = ParameterDefinition::Assigned(program.id.clone());
            }
        }
        transfer.unchecked_rule_count += usize::from(!checked);
        transfer.law_count += usize::from(law);
        transfer.dropped_reference_count += dropped_references;
        transfer.programs.push(program);
    }
}

/// Counts `record` where one of its parameters is one of another document.
pub(super) fn count_external(record: &NamedRecord<'_>, transfer: &mut FormulaTransfer) {
    let fields = record.fields();
    let external = ["paramin", "paramout", "result"]
        .into_iter()
        .any(|field| fields.links(field) != 0);
    transfer.external_relation_count += usize::from(external);
}

fn source_body(tokens: Vec<ExpressionToken<ParameterRef>>) -> ProgramBody {
    ProgramBody::Source {
        dialect: ExpressionDialect::Catia,
        tokens,
    }
}

fn symbols<'c>(
    clauses: &'c [CatiaRelationTypeInput],
    operands: &'c [Operand],
) -> HashMap<&'c str, &'c Operand> {
    clauses
        .iter()
        .map(|clause| clause.parameter.as_str())
        .zip(operands)
        .collect()
}

/// The user's name of a relation: its `CkeAliasName` text, or else its second
/// name where that name is not its class.
pub(super) fn relation_name(record: &NamedRecord<'_>) -> Option<NonBlankString> {
    record
        .relation_alias()
        .map(str::to_owned)
        .or_else(|| {
            record
                .second_name()
                .filter(|second| second != record.class())
        })
        .and_then(NonBlankString::new)
}
