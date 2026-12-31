// SPDX-License-Identifier: Apache-2.0
//! Parameter sets and the relations other than formulas (`catia.md` §7.3.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken, Neutral, Node};
use cadmpeg_ir::design::expr_eval::Value;
use cadmpeg_ir::design::ids::{ParameterId, ParameterProgramId};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::program::ProgramBody;
use cadmpeg_ir::design::units::ValueKind;

use super::expression::Operand;
use super::program::Program as Statements;
use super::record::Program;
use super::{
    add_count, charge_text, is_false, native_text, parameter_target, placed_references, read_text,
    Candidates, Definition, FormulaTransfer,
};
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::named_value::StoredValue;
use crate::native::{relation_symbols, CatiaRelationExpression, CatiaRelationTypeInput};
use crate::object_graph::ModelingGraphScope;

const PARAMETER_SET: &str = "ParameterSet";
const EXTERNAL_SET: &str = "ExternalParameterSet";
const EQUIVALENCE: &str = "EquivalentDimensions";
const CHECK: &str = "RelationExpCtr";
const RULE: &str = "RelationExpPg";
const LAW: &str = "CkeLaw";
const REACTION: &str = "kweReaction";
const ACTION: &str = "kweAction";
const RULE_BASES: [&str; 2] = ["CATKWERuleBase", "RuleBase"];
const OPTIMIZATION: &str = "OptOptimizationSet";

const PROGRAM_TEXT_OPERATION: &str = "retain CATIA rule text";
pub(super) const OPTION_TEXT_OPERATION: &str = "retain CATIA parameter option text";

pub(super) struct Drivers<'a> {
    /// Each definition with whether its computed value was compared with the stored value.
    pub(super) definitions: BTreeMap<ParameterId, (Definition<'a>, bool)>,
    pub(super) outputs: HashMap<&'a str, Option<()>>,
    pub(super) relations: HashSet<&'a str>,
}

impl<'a> Drivers<'a> {
    pub(super) fn drive(&mut self, output: &'a CatiaEntityRecord) {
        cadmpeg_core::decode::insert_unique(&mut self.outputs, output.id.as_str(), ());
    }

    /// Stores `definition` for `output` unless `result` disagrees with the stored value.
    pub(super) fn bind(
        &mut self,
        candidates: &Candidates,
        output: &ParameterId,
        result: Option<&Value>,
        definition: Definition<'a>,
    ) -> bool {
        let Some(checked) = candidates.confirmed(output, result) else {
            return false;
        };
        self.relations.insert(definition.relation.id.as_str());
        self.definitions
            .insert(output.clone(), (definition, checked));
        true
    }
}

pub(super) struct Rule<'a> {
    program: Program,
    source: ProgramBody,
    outputs: Vec<(ParameterId, &'a str)>,
    closed: bool,
    checked: bool,
    law: bool,
    pub(super) records: [&'a CatiaEntityRecord; 2],
}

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

    pub(super) fn members(
        &self,
        record: &NamedRecord<'_>,
        field: &str,
    ) -> Result<Vec<Option<&'n NamedRecord<'a>>>, CodecError> {
        self.named.resolve_member_ids(
            self.ctx,
            &record.entity.object_graph,
            record.fields().members(field).into_iter(),
            "resolve CATIA relation member list",
        )
    }

    pub(super) fn expressions(&self) -> HashSet<String> {
        self.named
            .graphs()
            .iter()
            .flat_map(|graph| self.named.records(graph))
            .filter(|record| [CHECK, RULE, LAW, ACTION].contains(&record.class()))
            .filter_map(|record| Some(self.text(record)?.0.id.clone()))
            .collect()
    }

    pub(super) fn is_active(&self, record: &NamedRecord<'_>) -> bool {
        self.named
            .target(record, "active")
            .is_none_or(|active| !is_false(active.entity, active.catalog))
    }

    pub(super) fn admit_sets(&self, candidates: &mut Candidates) -> Result<usize, CodecError> {
        let mut unread = 0_usize;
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
                    add_count(&mut unread, 1, "CATIA unread set member count overflow")?;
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
                RULE | LAW if !self.is_active(record) => {
                    add_count(
                        &mut transfer.inactive_rule_count,
                        1,
                        "CATIA inactive rule count overflow",
                    )?;
                }
                RULE | LAW => {
                    count_external(record, transfer)?;
                    match self.rule(record, class == LAW, candidates, drivers)? {
                        Some(rule) => rules.push(rule),
                        None => add_count(
                            &mut transfer.untransferred_rule_count,
                            1,
                            "CATIA untransferred rule count overflow",
                        )?,
                    }
                }
                REACTION => add_count(
                    &mut transfer.reaction_count,
                    1,
                    "CATIA reaction count overflow",
                )?,
                OPTIMIZATION => add_count(
                    &mut transfer.optimization_count,
                    1,
                    "CATIA optimization count overflow",
                )?,
                class if RULE_BASES.contains(&class) => add_count(
                    &mut transfer.rule_base_count,
                    1,
                    "CATIA rule base count overflow",
                )?,
                _ => {}
            }
        }
        Ok(rules)
    }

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
            add_count(
                &mut transfer.inactive_formula_count,
                outputs.len(),
                "CATIA inactive formula count overflow",
            )?;
            return Ok(());
        }
        let value_links = record
            .fields()
            .links("value")
            .ok_or_else(|| CodecError::malformed("CATIA value link count overflow"))?;
        let external = if value_links == 0 {
            record
                .fields()
                .links("paramout")
                .ok_or_else(|| CodecError::malformed("CATIA paramout link count overflow"))?
        } else {
            outputs.len()
        };
        add_count(
            &mut transfer.external_formula_count,
            external,
            "CATIA external formula count overflow",
        )?;
        let untransferred = outputs.len().checked_sub(external).ok_or_else(|| {
            CodecError::malformed("CATIA equivalence external count exceeds outputs")
        })?;
        add_count(
            &mut transfer.untransferred_formula_count,
            untransferred,
            "CATIA untransferred formula count overflow",
        )?;
        for output in outputs.into_iter().flatten() {
            drivers.drive(output.entity);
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
            let result = candidates.stored(input);
            drivers.bind(
                candidates,
                output,
                result.as_ref(),
                Definition {
                    expression: Expression::Neutral(Neutral(Node::Reference(value.clone()))),
                    inputs: vec![input.clone()],
                    is_check: false,
                    relation: record.entity,
                    companions: [None, None],
                },
            );
        }
        Ok(())
    }

    fn check(
        &self,
        record: &'n NamedRecord<'a>,
        candidates: &mut Candidates,
        drivers: &mut Drivers<'a>,
        transfer: &mut FormulaTransfer,
    ) -> Result<(), CodecError> {
        if !self.is_active(record) {
            add_count(
                &mut transfer.inactive_formula_count,
                1,
                "CATIA inactive formula count overflow",
            )?;
            return Ok(());
        }
        add_count(
            &mut transfer.untransferred_formula_count,
            1,
            "CATIA untransferred formula count overflow",
        )?;
        count_external(record, transfer)?;
        let result = self.named.target(record, "result");
        if let Some(result) = result {
            drivers.drive(result.entity);
        }
        let Some((expression, text)) = self.text(record) else {
            return Ok(());
        };
        charge_text(self.ctx, text, super::FORMULA_TEXT_OPERATION)?;
        let Some(signature) = text.signature().filter(|it| it.outputs.is_empty()) else {
            return Ok(());
        };
        let inputs = self.operands(record, "paramin", &signature.inputs, candidates)?;
        let (Some(inputs), Some(result)) = (inputs, result) else {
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
        if !drivers.bind(
            candidates,
            output,
            reading.result.as_ref(),
            Definition {
                expression: reading.expression,
                inputs: reading.inputs,
                is_check: true,
                relation: record.entity,
                companions: [Some(expression), None],
            },
        ) {
            return Ok(());
        }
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
        Ok(())
    }

    fn rule(
        &self,
        record: &'n NamedRecord<'a>,
        law: bool,
        candidates: &mut Candidates,
        drivers: &mut Drivers<'a>,
    ) -> Result<Option<Rule<'a>>, CodecError> {
        let targets = self.members(record, "paramout")?;
        for target in targets.iter().flatten() {
            drivers.drive(target.entity);
        }
        let Some((expression, text)) = self.text(record) else {
            return Ok(None);
        };
        charge_text(self.ctx, text, PROGRAM_TEXT_OPERATION)?;
        let Some(signature) = text
            .signature()
            .filter(|signature| signature.result_type == "VoidType")
        else {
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
            let result = outcome.as_ref().map(|outcome| outcome.get(id));
            if !matches!(result, Some(None)) {
                let result = result.flatten().and_then(Option::as_ref);
                let Some(confirmed) = candidates.confirmed(id, result) else {
                    return Ok(None);
                };
                checked &= confirmed;
            }
            outputs.push((id.clone(), target.entity.id.as_str()));
        }
        let closed = outputs.len() == results.len()
            && read.as_ref().is_some_and(|read| {
                let assigned = read.assigned();
                outputs.iter().all(|(id, _)| assigned.contains(id))
            });
        let occurrences = relation_symbols(source);
        let (tokens, _) =
            ExpressionToken::split(source, placed_references(&occurrences, &operands));
        let source = ProgramBody::Source {
            dialect: ExpressionDialect::Catia,
            tokens,
        };
        let body = read
            .and_then(Statements::into_statements)
            .map_or_else(|| source.clone(), ProgramBody::Neutral);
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
            source,
            outputs,
            closed,
            checked,
            law,
            records: [record.entity, expression],
        }))
    }

    fn text(
        &self,
        record: &NamedRecord<'_>,
    ) -> Option<(&'a CatiaEntityRecord, &'a CatiaRelationExpression)> {
        let entity = self.named.target(record, "expression")?.entity;
        Some((entity, entity.relation_expression.as_ref()?))
    }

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
    pub(super) fn assign(
        self,
        driven: &HashMap<&str, Option<()>>,
        candidates: &mut Candidates,
        transfer: &mut FormulaTransfer,
    ) -> Result<(), CodecError> {
        let Self {
            mut program,
            source,
            outputs,
            closed,
            checked,
            law,
            records: _,
        } = self;
        let assigned = outputs
            .iter()
            .filter(|(_, entity)| driven.get(entity) == Some(&Some(())))
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        if !closed || assigned.len() != outputs.len() || outputs.is_empty() {
            program.body = source;
        }
        for id in assigned {
            if let Some(candidate) = candidates.0.get_mut(id) {
                candidate.parameter.definition = ParameterDefinition::Assigned(program.id.clone());
            }
        }
        add_count(
            &mut transfer.unchecked_rule_count,
            usize::from(!checked),
            "CATIA unchecked rule count overflow",
        )?;
        add_count(
            &mut transfer.law_count,
            usize::from(law),
            "CATIA law count overflow",
        )?;
        transfer.programs.push(program);
        Ok(())
    }
}

pub(super) fn count_external(
    record: &NamedRecord<'_>,
    transfer: &mut FormulaTransfer,
) -> Result<(), CodecError> {
    let fields = record.fields();
    let mut external = false;
    for field in ["paramin", "paramout", "result"] {
        let count = fields
            .links(field)
            .ok_or_else(|| CodecError::malformed("CATIA relation link count overflow"))?;
        external |= count != 0;
    }
    add_count(
        &mut transfer.external_relation_count,
        usize::from(external),
        "CATIA external relation count overflow",
    )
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
