// SPDX-License-Identifier: Apache-2.0
//! Reading of the statements of a rule or a law (`catia.md` §7.3.5).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::edit::{evaluate, Value};
use cadmpeg_ir::design::expr::{Neutral, Node};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::program::Statement;
use cadmpeg_ir::design::units::ValueKind;

use super::expression::{Operand, Reader, Reading};
use super::parameter_target;

/// Nesting depth of the statements of a program that a document can hold.
// resource-cap: MAX_STATEMENT_DEPTH = 2
const MAX_STATEMENT_DEPTH: usize = 40;

/// One statement whose text the grammar covers.
#[derive(Debug, PartialEq)]
enum Step {
    Assign {
        target: ParameterRef,
        kind: ValueKind,
        /// `None` where the value has no neutral form.
        value: Option<Node<ParameterRef>>,
    },
    If {
        /// `None` where the condition has no neutral form.
        condition: Option<Node<ParameterRef>>,
        then: Vec<Step>,
        otherwise: Vec<Step>,
    },
}

/// The statements of one text.
#[derive(Debug, PartialEq)]
pub(super) struct Program {
    steps: Vec<Step>,
    /// The steps state every construct of the text under the source's
    /// semantics.
    exact: bool,
}

/// The value of each output that a program assigned. `None` where the value is
/// not known. An output that it does not assign keeps its stored value.
pub(super) type Outcome = BTreeMap<ParameterId, Option<Value>>;

impl Program {
    /// The statements of `text`. `None` where the grammar does not cover it.
    /// `operands` are the inputs and the outputs that its symbols name, and
    /// `outputs` the symbols that a statement can assign.
    pub(super) fn read(
        text: &str,
        operands: &HashMap<&str, &Operand>,
        outputs: &[&str],
    ) -> Option<Self> {
        let mut statements = Statements {
            reader: Reader::new(text, operands),
            operands,
            outputs,
            exact: true,
        };
        let mut steps = Vec::new();
        while !statements.reader.is_at_end() {
            statements.next(0, &mut steps)?;
        }
        Some(Self {
            steps,
            exact: statements.exact,
        })
    }

    /// The outputs that a statement on some path assigns.
    pub(super) fn assigned(&self) -> BTreeSet<&ParameterId> {
        let mut assigned = BTreeSet::new();
        let mut pending = self.steps.iter().collect::<Vec<_>>();
        while let Some(step) = pending.pop() {
            match step {
                Step::Assign { target, .. } => assigned.extend(parameter_target(target)),
                Step::If {
                    then, otherwise, ..
                } => pending.extend(then.iter().chain(otherwise)),
            }
        }
        assigned
    }

    /// Runs the program at the `stored` values.
    pub(super) fn run(&self, stored: &dyn Fn(&ParameterId) -> Option<Value>) -> Outcome {
        let mut outcome = Outcome::new();
        run(&self.steps, stored, &mut outcome);
        outcome
    }

    /// The neutral statements, where the program has them.
    pub(super) fn into_statements(self) -> Option<Vec<Statement>> {
        self.exact.then(|| neutral(self.steps))?
    }
}

fn neutral(steps: Vec<Step>) -> Option<Vec<Statement>> {
    steps
        .into_iter()
        .map(|step| {
            Some(match step {
                Step::Assign { target, value, .. } => Statement::Assign {
                    target,
                    value: Neutral(value?),
                },
                Step::If {
                    condition,
                    then,
                    otherwise,
                } => Statement::If {
                    condition: Neutral(condition?),
                    then: neutral(then)?,
                    otherwise: neutral(otherwise)?,
                },
            })
        })
        .collect()
}

fn run(steps: &[Step], stored: &dyn Fn(&ParameterId) -> Option<Value>, outcome: &mut Outcome) {
    for step in steps {
        match step {
            Step::Assign {
                target,
                kind,
                value,
            } => {
                let value = value
                    .as_ref()
                    .and_then(|value| value_of(value, stored, outcome))
                    .filter(|value| holds(kind, value));
                if let Some(id) = parameter_target(target) {
                    outcome.insert(id.clone(), value);
                }
            }
            Step::If {
                condition,
                then,
                otherwise,
            } => {
                let condition = condition
                    .as_ref()
                    .and_then(|condition| value_of(condition, stored, outcome));
                match condition {
                    Some(Value::Boolean(true)) => run(then, stored, outcome),
                    Some(Value::Boolean(false)) => run(otherwise, stored, outcome),
                    _ => {
                        forget(then, outcome);
                        forget(otherwise, outcome);
                    }
                }
            }
        }
    }
}

fn value_of(
    tree: &Node<ParameterRef>,
    stored: &dyn Fn(&ParameterId) -> Option<Value>,
    outcome: &Outcome,
) -> Option<Value> {
    evaluate(tree, &mut |reference| {
        let id = parameter_target(reference)?;
        outcome.get(id).map_or_else(|| stored(id), Clone::clone)
    })
    .ok()
}

/// Whether a parameter of `kind` holds `value` without a conversion.
fn holds(kind: &ValueKind, value: &Value) -> bool {
    match (kind, value) {
        (ValueKind::Integer, Value::Number { value, .. }) => value.get().fract() == 0.0,
        _ => true,
    }
}

/// Makes the value of each output that `steps` can assign unknown.
fn forget(steps: &[Step], outcome: &mut Outcome) {
    for step in steps {
        match step {
            Step::Assign { target, .. } => {
                if let Some(id) = parameter_target(target) {
                    outcome.insert(id.clone(), None);
                }
            }
            Step::If {
                then, otherwise, ..
            } => {
                forget(then, outcome);
                forget(otherwise, outcome);
            }
        }
    }
}

struct Statements<'a> {
    reader: Reader<'a>,
    operands: &'a HashMap<&'a str, &'a Operand>,
    outputs: &'a [&'a str],
    exact: bool,
}

impl Statements<'_> {
    /// Reads one statement, a block, or a semicolon.
    fn next(&mut self, depth: usize, steps: &mut Vec<Step>) -> Option<()> {
        (depth <= MAX_STATEMENT_DEPTH).then_some(())?;
        if self.reader.take(";") {
            return Some(());
        }
        if self.reader.take("{") {
            while !self.reader.take("}") {
                self.next(depth + 1, steps)?;
            }
            return Some(());
        }
        if self.keyword("if") {
            let condition = tree(self.value(&ValueKind::Boolean)?);
            let mut then = Vec::new();
            self.next(depth + 1, &mut then)?;
            let mut otherwise = Vec::new();
            if self.keyword("else") {
                self.next(depth + 1, &mut otherwise)?;
            }
            steps.push(Step::If {
                condition,
                then,
                otherwise,
            });
            return Some(());
        }
        if self.reader.take_call("Message").is_some() {
            self.exact = false;
            return Some(());
        }
        self.assignment(steps)
    }

    fn keyword(&mut self, keyword: &str) -> bool {
        self.reader
            .take_name(|name| name.eq_ignore_ascii_case(keyword))
            .is_some()
    }

    /// `<symbol> = <expression>`. An output that is no parameter takes a value
    /// that no step states.
    fn assignment(&mut self, steps: &mut Vec<Step>) -> Option<()> {
        let symbol = self.reader.take_symbol()?;
        let operand = self.operands.get(symbol).copied();
        self.outputs.contains(&symbol).then_some(())?;
        self.reader.take("=").then_some(())?;
        let Some(Operand::Parameter(target, kind)) = operand else {
            self.exact = false;
            return self.reader.skip_value();
        };
        let value = tree(self.value(kind)?);
        steps.push(Step::Assign {
            target: target.clone(),
            kind: kind.clone(),
            value,
        });
        Some(())
    }

    /// The next expression, as a value of `kind`.
    fn value(&mut self, kind: &ValueKind) -> Option<Reading> {
        let reading = self.reader.value(kind)?;
        self.exact &= matches!(reading, Reading::Tree { exact: true, .. });
        Some(reading)
    }
}

/// The neutral form of `reading`.
fn tree(reading: Reading) -> Option<Node<ParameterRef>> {
    match reading {
        Reading::Opaque => None,
        Reading::Tree { tree, .. } => Some(tree),
    }
}

#[cfg(test)]
mod tests;
