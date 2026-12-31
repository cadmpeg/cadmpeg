// SPDX-License-Identifier: Apache-2.0
//! STEP AP242 design-recipe data model, safe unit-aware expression evaluator,
//! edit helpers, and structural validator (`#5801`).
//!
//! Keeps authored procedural design recipes (parameters, expressions, explicit
//! constraint roles, ordered operation sequences, and PMI target attachments)
//! strictly separate from evaluated/baked shape representations.
//! Unsupported expressions remain inert text and are never executed.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::{Identity, IdentityKey};
use serde::{Deserialize, Serialize};

use crate::ids::{self, kind};

cadmpeg_core::named_optional_field!(deserialize_unit, String, "unit");
cadmpeg_core::named_optional_field!(deserialize_description, String, "description");
cadmpeg_core::named_optional_field!(
    deserialize_linked_feature_definition,
    String,
    "linked_feature_definition"
);
cadmpeg_core::named_optional_field!(deserialize_suppressed, bool, "suppressed");
cadmpeg_core::named_optional_field!(
    deserialize_representation_item_ref,
    String,
    "representation_item_ref"
);
cadmpeg_core::named_optional_field!(deserialize_rationale, String, "rationale");
cadmpeg_core::named_optional_field!(deserialize_value, f64, "value");
cadmpeg_core::named_optional_field!(
    deserialize_target_operation_key,
    String,
    "target_operation_key"
);
cadmpeg_core::named_optional_field!(deserialize_occurrence_scope, String, "occurrence_scope");
cadmpeg_core::named_optional_field!(deserialize_angle_unit, String, "angle_unit");

fn sanitize_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        out.push_str("item");
    }
    out
}

fn identity_key_from(raw: &str) -> IdentityKey {
    IdentityKey::encode_segment(&sanitize_key(raw))
}

/// Canonical identity for a design recipe record scoped by part and optional
/// shared-part occurrence.
pub(crate) fn recipe_identity(
    part_scope: &str,
    occurrence_scope: Option<&str>,
    recipe_key: &str,
) -> Identity {
    let key = match occurrence_scope {
        Some(occ) if !occ.is_empty() => identity_key_from(part_scope)
            .dash(identity_key_from(occ))
            .dash(identity_key_from(recipe_key)),
        _ => identity_key_from(part_scope).dash(identity_key_from(recipe_key)),
    };
    ids::data(kind!("design-recipe"), key)
}

/// Distinguishes editable authored recipes from opaque recovered evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepRecipeOrigin {
    #[default]
    Authored,
    RetainedOpaque,
}

/// Role of a recipe parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepParameterRole {
    #[default]
    Driving,
    Driven,
}

/// One typed parameter belonging to an authored design recipe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepRecipeParameter {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) value: f64,
    pub(crate) unit: String,
    pub(crate) source_entity: String,
    pub(crate) role: StepParameterRole,
}

/// Safe arithmetic binary operators permitted in structured expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepBinaryOp {
    Add,
    Sub,
    Mul,
    Div,
}

/// Pure arithmetic expression AST. No arbitrary calls or vendor code exist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "node", rename_all = "snake_case")]
pub(crate) enum StepExprNode {
    Literal {
        value: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    ParamRef {
        key: String,
    },
    UnaryNeg {
        operand: Box<StepExprNode>,
    },
    Binary {
        op: StepBinaryOp,
        lhs: Box<StepExprNode>,
        rhs: Box<StepExprNode>,
    },
}

/// Structured safe expression or inert unsupported expression payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum StepExpressionKind {
    Structured { ast: StepExprNode },
    InertUnsupported { reason: String },
}

/// One parameter-driving expression attached to a design recipe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepRecipeExpression {
    pub(crate) key: String,
    pub(crate) target_parameter: String,
    pub(crate) source_text: String,
    pub(crate) kind: StepExpressionKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) referenced_parameters: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) referenced_elements: Vec<String>,
    pub(crate) source_entity: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unit"
    )]
    pub(crate) unit: Option<String>,
}

/// One ISO 10303-108 `EXPLICIT_CONSTRAINT` keeping controlled and reference
/// elements strictly distinct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepExplicitConstraint {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) constraint_type: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) constrained_elements: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) reference_elements: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub(crate) description: Option<String>,
    pub(crate) source_entity: String,
}

/// Parameter binding on a single procedural operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepOperationParamRef {
    pub(crate) parameter_key: String,
    pub(crate) role: String,
}

/// Presence state of one operation referenced by a procedural sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum StepOperationStatus {
    Present,
    MissingReference { missing_target: String },
}

/// One authored procedural operation inside a design recipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepProceduralOperation {
    pub(crate) key: String,
    pub(crate) sequence_index: usize,
    pub(crate) name: String,
    pub(crate) operation_kind: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_linked_feature_definition"
    )]
    pub(crate) linked_feature_definition: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) parameters: Vec<StepOperationParamRef>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_suppressed"
    )]
    pub(crate) suppressed: Option<bool>,
    pub(crate) status: StepOperationStatus,
    pub(crate) source_entity: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) target_elements: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_representation_item_ref"
    )]
    pub(crate) representation_item_ref: Option<String>,
}

/// One ordered `PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepProceduralSequence {
    pub(crate) key: String,
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) ordered_operation_keys: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rationale"
    )]
    pub(crate) rationale: Option<String>,
    pub(crate) source_entity: String,
}

/// Role of a paired evaluated/baked shape representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepEvaluatedShapeRole {
    #[default]
    Current,
    Alternate,
}

/// Freshness state of a paired evaluated shape relative to the recipe revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum StepEvaluatedShapeStatus {
    Current,
    Stale {
        recipe_revision: String,
        shape_revision: String,
        reason: String,
    },
    Unlinked,
}

/// Pairing between an authored recipe and a finished/baked shape representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepEvaluatedShapeBinding {
    pub(crate) shape_key: String,
    pub(crate) representation_name: String,
    pub(crate) representation_entity: String,
    pub(crate) paired_recipe_revision: String,
    pub(crate) pairing_entity: String,
    pub(crate) role: StepEvaluatedShapeRole,
    pub(crate) status: StepEvaluatedShapeStatus,
    pub(crate) source_entity: String,
    pub(crate) is_baked_geometry: bool,
}

/// Attachment status of a PMI tolerance linked to a recipe feature/operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum StepPmiAttachmentStatus {
    Attached,
    BrokenTarget { reason: String },
}

/// One PMI tolerance attached to a recipe operation or feature element.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepRecipePmiAttachment {
    pub(crate) key: String,
    pub(crate) tolerance_name: String,
    pub(crate) tolerance_kind: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_value"
    )]
    pub(crate) value: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unit"
    )]
    pub(crate) unit: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_operation_key"
    )]
    pub(crate) target_operation_key: Option<String>,
    pub(crate) target_element: String,
    pub(crate) attachment_status: StepPmiAttachmentStatus,
    pub(crate) source_entity: String,
}

/// One retained opaque record preserved separately from editable recipe items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepOpaqueRecipeRecord {
    pub(crate) entity_name: String,
    pub(crate) source_entity: String,
    pub(crate) raw_text: String,
}

/// One structured validation diagnostic computed over a design recipe graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepRecipeDiagnostic {
    pub(crate) code: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) affected: Vec<String>,
    pub(crate) message: String,
}

/// Complete native STEP design-recipe record stored in `native.step.design_recipes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepDesignRecipeRecord {
    pub(crate) id: Identity,
    pub(crate) part_scope: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_scope"
    )]
    pub(crate) occurrence_scope: Option<String>,
    pub(crate) recipe_key: String,
    pub(crate) name: String,
    pub(crate) revision: String,
    pub(crate) origin: StepRecipeOrigin,
    pub(crate) length_unit: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angle_unit"
    )]
    pub(crate) angle_unit: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) parameters: Vec<StepRecipeParameter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) expressions: Vec<StepRecipeExpression>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) constraints: Vec<StepExplicitConstraint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) operations: Vec<StepProceduralOperation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) sequences: Vec<StepProceduralSequence>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) evaluated_shapes: Vec<StepEvaluatedShapeBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) pmi_attachments: Vec<StepRecipePmiAttachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) opaque_records: Vec<StepOpaqueRecipeRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) diagnostics: Vec<StepRecipeDiagnostic>,
}

/// One independently evaluated parameter value with its unit.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StepEvaluatedValue {
    pub(crate) value: f64,
    pub(crate) unit: String,
}

/// Result of independent, inert-safe expression evaluation across a recipe.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct StepExpressionEvaluation {
    pub(crate) values: BTreeMap<String, StepEvaluatedValue>,
    pub(crate) cycles: Vec<Vec<String>>,
    pub(crate) missing_parameters: Vec<(String, String)>,
    pub(crate) missing_elements: Vec<(String, String)>,
    pub(crate) inert_expressions: Vec<String>,
    pub(crate) evaluation_errors: Vec<(String, String)>,
}

/// Outcome returned by [`StepDesignRecipeRecord::set_parameter_value`].
#[cfg(test)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StepRecipeEditOutcome {
    pub(crate) new_revision: String,
    pub(crate) evaluation: StepExpressionEvaluation,
    pub(crate) invalidated_shapes: Vec<String>,
}

impl StepDesignRecipeRecord {
    /// Sorts all collections deterministically by logical identity while keeping
    /// `ordered_operation_keys` inside each sequence in declared logical order.
    pub(crate) fn canonicalize(&mut self) {
        self.parameters.sort_by(|a, b| a.key.cmp(&b.key));
        for expr in &mut self.expressions {
            expr.referenced_parameters.sort();
            expr.referenced_parameters.dedup();
            expr.referenced_elements.sort();
            expr.referenced_elements.dedup();
        }
        self.expressions.sort_by(|a, b| a.key.cmp(&b.key));
        for c in &mut self.constraints {
            c.constrained_elements.sort();
            c.constrained_elements.dedup();
            c.reference_elements.sort();
            c.reference_elements.dedup();
        }
        self.constraints.sort_by(|a, b| a.key.cmp(&b.key));
        for op in &mut self.operations {
            op.parameters
                .sort_by(|a, b| (&a.parameter_key, &a.role).cmp(&(&b.parameter_key, &b.role)));
            op.target_elements.sort();
            op.target_elements.dedup();
        }
        self.operations
            .sort_by(|a, b| (a.sequence_index, &a.key).cmp(&(b.sequence_index, &b.key)));
        self.sequences.sort_by(|a, b| a.key.cmp(&b.key));
        self.evaluated_shapes
            .sort_by(|a, b| (a.role, &a.shape_key).cmp(&(b.role, &b.shape_key)));
        self.pmi_attachments.sort_by(|a, b| a.key.cmp(&b.key));
        self.opaque_records.sort_by(|a, b| {
            (&a.entity_name, &a.source_entity).cmp(&(&b.entity_name, &b.source_entity))
        });
        self.recompute_diagnostics();
    }

    /// Recomputes deterministic validation diagnostics from the current graph.
    pub(crate) fn recompute_diagnostics(&mut self) {
        self.diagnostics = validate_design_recipe(self);
    }

    /// Independently evaluates all safe structured expressions with unit
    /// normalization while keeping unsupported expressions inert and detecting
    /// dependency cycles and missing dependencies.
    pub(crate) fn evaluate_expressions(&self) -> StepExpressionEvaluation {
        let mut result = StepExpressionEvaluation::default();
        let param_map: BTreeMap<&str, &StepRecipeParameter> = self
            .parameters
            .iter()
            .map(|p| (p.key.as_str(), p))
            .collect();
        let mut known_elements: BTreeSet<&str> = BTreeSet::new();
        for op in &self.operations {
            if matches!(op.status, StepOperationStatus::Present) {
                known_elements.insert(op.key.as_str());
                known_elements.insert(op.name.as_str());
                for elem in &op.target_elements {
                    known_elements.insert(elem.as_str());
                }
            }
        }
        for c in &self.constraints {
            known_elements.insert(c.key.as_str());
            known_elements.insert(c.name.as_str());
        }
        for seq in &self.sequences {
            known_elements.insert(seq.key.as_str());
            known_elements.insert(seq.name.as_str());
        }
        for p in &self.parameters {
            known_elements.insert(p.key.as_str());
            known_elements.insert(p.name.as_str());
        }

        // Seed driving parameters.
        for param in &self.parameters {
            if param.role == StepParameterRole::Driving {
                result.values.insert(
                    param.key.clone(),
                    StepEvaluatedValue {
                        value: param.value,
                        unit: param.unit.clone(),
                    },
                );
            }
        }

        // Map target_parameter -> expression for dependency graph.
        let expr_by_target: BTreeMap<&str, &StepRecipeExpression> = self
            .expressions
            .iter()
            .map(|e| (e.target_parameter.as_str(), e))
            .collect();

        // Check missing parameter and element dependencies, and collect inert expressions.
        for expr in &self.expressions {
            for dep in &expr.referenced_parameters {
                if !param_map.contains_key(dep.as_str()) {
                    result
                        .missing_parameters
                        .push((expr.key.clone(), dep.clone()));
                }
            }
            for elem in &expr.referenced_elements {
                if !known_elements.contains(elem.as_str()) {
                    result
                        .missing_elements
                        .push((expr.key.clone(), elem.clone()));
                }
            }
            if matches!(expr.kind, StepExpressionKind::InertUnsupported { .. }) {
                result.inert_expressions.push(expr.key.clone());
            }
        }

        // Detect dependency cycles across target -> referenced_parameters using 3-color DFS.
        let mut color: BTreeMap<&str, u8> = BTreeMap::new(); // 0=white, 1=gray, 2=black
        let mut stack: Vec<&str> = Vec::new();
        let mut seen_cycles: BTreeSet<Vec<String>> = BTreeSet::new();

        for target in expr_by_target.keys().copied() {
            if color.get(target).copied().unwrap_or(0) == 0 {
                detect_expr_cycles(
                    target,
                    &expr_by_target,
                    &mut color,
                    &mut stack,
                    &mut seen_cycles,
                );
            }
        }
        result.cycles = seen_cycles.into_iter().collect();

        let cyclic_nodes: BTreeSet<&str> = result
            .cycles
            .iter()
            .flat_map(|cycle| cycle.iter().map(String::as_str))
            .collect();

        // Evaluate each structured expression after the expressions that give
        // its parameters. A parameter that already has a value, or that lies on
        // a cycle, orders nothing.
        let mut givers: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (index, expr) in self.expressions.iter().enumerate() {
            let target = expr.target_parameter.as_str();
            if !result.values.contains_key(target) && !cyclic_nodes.contains(target) {
                givers.entry(target).or_default().push(index);
            }
        }
        let order = cadmpeg_core::graph::dependency_order(
            self.expressions.len(),
            |node| {
                self.expressions[node]
                    .referenced_parameters
                    .iter()
                    .filter_map(|dep| givers.get(dep.as_str()))
                    .flatten()
                    .copied()
                    .collect::<Vec<_>>()
            },
            |node| node,
        );
        for expr in order.into_iter().map(|node| &self.expressions[node]) {
            let target = expr.target_parameter.as_str();
            if result.values.contains_key(target) || cyclic_nodes.contains(target) {
                continue;
            }
            let StepExpressionKind::Structured { ast } = &expr.kind else {
                continue;
            };
            if expr
                .referenced_parameters
                .iter()
                .any(|dep| !result.values.contains_key(dep.as_str()))
            {
                continue;
            }
            let target_unit = expr
                .unit
                .as_deref()
                .or_else(|| param_map.get(target).map(|p| p.unit.as_str()))
                .unwrap_or(&self.length_unit);
            match eval_ast(ast, &result.values, target_unit) {
                Ok(val) => {
                    result.values.insert(
                        target.to_owned(),
                        StepEvaluatedValue {
                            value: val,
                            unit: target_unit.to_owned(),
                        },
                    );
                }
                Err(err) => {
                    let pair = (expr.key.clone(), err);
                    if !result.evaluation_errors.contains(&pair) {
                        result.evaluation_errors.push(pair);
                    }
                }
            }
        }

        // Seed any remaining driven parameters that have no expression evaluation result.
        for param in &self.parameters {
            result
                .values
                .entry(param.key.clone())
                .or_insert_with(|| StepEvaluatedValue {
                    value: param.value,
                    unit: param.unit.clone(),
                });
        }

        result
    }

    /// Updates a parameter value, bumps the recipe revision, re-evaluates
    /// dependent safe expressions, and marks any mismatched evaluated shape
    /// binding explicitly as `Stale` rather than silently reusing the old solid.
    #[cfg(test)]
    pub(crate) fn set_parameter_value(
        &mut self,
        key: &str,
        new_value: f64,
        new_revision: &str,
    ) -> Result<StepRecipeEditOutcome, String> {
        if !new_value.is_finite() {
            return Err(format!("parameter '{key}' value must be finite"));
        }
        let Some(param) = self.parameters.iter_mut().find(|p| p.key == key) else {
            return Err(format!(
                "parameter '{key}' not found in recipe '{}'",
                self.recipe_key
            ));
        };
        param.value = new_value;
        param.role = StepParameterRole::Driving;
        new_revision.clone_into(&mut self.revision);

        let evaluation = self.evaluate_expressions();
        for param in &mut self.parameters {
            if param.role == StepParameterRole::Driven {
                if let Some(ev) = evaluation.values.get(&param.key) {
                    if let Ok(converted) = convert_unit(ev.value, &ev.unit, &param.unit) {
                        param.value = converted;
                    }
                }
            }
        }

        let mut invalidated_shapes = Vec::new();
        for binding in &mut self.evaluated_shapes {
            if binding.role == StepEvaluatedShapeRole::Current
                && binding.paired_recipe_revision != self.revision
            {
                let old_rev = binding.paired_recipe_revision.clone();
                binding.status = StepEvaluatedShapeStatus::Stale {
                    recipe_revision: self.revision.clone(),
                    shape_revision: old_rev.clone(),
                    reason: format!(
                        "recipe revised from '{old_rev}' to '{}' without replacement evaluated shape",
                        self.revision
                    ),
                };
                invalidated_shapes.push(binding.shape_key.clone());
            }
        }

        self.recompute_diagnostics();
        Ok(StepRecipeEditOutcome {
            new_revision: self.revision.clone(),
            evaluation,
            invalidated_shapes,
        })
    }

    /// Pairs a caller-supplied replacement evaluated shape with `paired_revision`.
    /// Existing `Current` shapes from earlier revisions are demoted to `Alternate`
    /// while retaining their original `paired_recipe_revision` and `Stale` status.
    #[cfg(test)]
    pub(crate) fn supply_replacement_evaluated_shape(
        &mut self,
        shape_key: &str,
        representation_name: &str,
        representation_entity: &str,
        paired_revision: &str,
        role: StepEvaluatedShapeRole,
        source_entity: &str,
    ) {
        if role == StepEvaluatedShapeRole::Current {
            for existing in &mut self.evaluated_shapes {
                if existing.role == StepEvaluatedShapeRole::Current
                    && existing.shape_key != shape_key
                {
                    existing.role = StepEvaluatedShapeRole::Alternate;
                    if existing.paired_recipe_revision != self.revision {
                        let old_rev = existing.paired_recipe_revision.clone();
                        existing.status = StepEvaluatedShapeStatus::Stale {
                            recipe_revision: self.revision.clone(),
                            shape_revision: old_rev,
                            reason: "superseded by replacement evaluated shape".to_owned(),
                        };
                    }
                }
            }
        }
        let status = if paired_revision == self.revision {
            StepEvaluatedShapeStatus::Current
        } else {
            StepEvaluatedShapeStatus::Stale {
                recipe_revision: self.revision.clone(),
                shape_revision: paired_revision.to_owned(),
                reason: format!(
                    "evaluated shape paired with revision '{paired_revision}' does not match recipe revision '{}'",
                    self.revision
                ),
            }
        };
        let binding = StepEvaluatedShapeBinding {
            shape_key: shape_key.to_owned(),
            representation_name: representation_name.to_owned(),
            representation_entity: representation_entity.to_owned(),
            paired_recipe_revision: paired_revision.to_owned(),
            pairing_entity: "VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP".to_owned(),
            role,
            status,
            source_entity: source_entity.to_owned(),
            is_baked_geometry: true,
        };
        if let Some(slot) = self
            .evaluated_shapes
            .iter_mut()
            .find(|s| s.shape_key == shape_key)
        {
            *slot = binding;
        } else {
            self.evaluated_shapes.push(binding);
        }
        self.canonicalize();
    }

    /// Reverses only the logical operation order of one named sequence.
    #[cfg(test)]
    pub(crate) fn reverse_sequence(&mut self, sequence_key: &str) -> bool {
        let Some(seq) = self.sequences.iter_mut().find(|s| s.key == sequence_key) else {
            return false;
        };
        seq.ordered_operation_keys.reverse();
        let order: BTreeMap<String, usize> = seq
            .ordered_operation_keys
            .iter()
            .enumerate()
            .map(|(idx, key)| (key.clone(), idx))
            .collect();
        for op in &mut self.operations {
            if let Some(&idx) = order.get(&op.key) {
                op.sequence_index = idx;
            }
        }
        self.canonicalize();
        true
    }

    /// Marks an operation reference as missing inside `sequence_key` while
    /// leaving any paired evaluated shape untouched. Any PMI tolerance aimed
    /// at the removed operation is explicitly marked `BrokenTarget`.
    #[cfg(test)]
    pub(crate) fn remove_operation_reference(&mut self, sequence_key: &str, op_key: &str) -> bool {
        let seq_has = self
            .sequences
            .iter()
            .any(|s| s.key == sequence_key && s.ordered_operation_keys.iter().any(|k| k == op_key));
        let op_exists = self.operations.iter().any(|op| op.key == op_key);
        if !seq_has && !op_exists {
            return false;
        }
        if let Some(op) = self.operations.iter_mut().find(|op| op.key == op_key) {
            op.status = StepOperationStatus::MissingReference {
                missing_target: op_key.to_owned(),
            };
        } else {
            let next_idx = self.operations.len();
            self.operations.push(StepProceduralOperation {
                key: op_key.to_owned(),
                sequence_index: next_idx,
                name: op_key.to_owned(),
                operation_kind: "MISSING".to_owned(),
                linked_feature_definition: None,
                parameters: Vec::new(),
                suppressed: None,
                status: StepOperationStatus::MissingReference {
                    missing_target: op_key.to_owned(),
                },
                source_entity: "missing".to_owned(),
                target_elements: Vec::new(),
                representation_item_ref: None,
            });
        }
        for pmi in &mut self.pmi_attachments {
            if pmi.target_operation_key.as_deref() == Some(op_key) || pmi.target_element == op_key {
                pmi.attachment_status = StepPmiAttachmentStatus::BrokenTarget {
                    reason: format!(
                        "target operation reference '{op_key}' was removed from sequence '{sequence_key}'"
                    ),
                };
            }
        }
        self.canonicalize();
        true
    }
}

/// Validates a design recipe record without relying on any retained evaluated
/// shape to claim recipe or PMI survival.
pub(crate) fn validate_design_recipe(recipe: &StepDesignRecipeRecord) -> Vec<StepRecipeDiagnostic> {
    let mut diags = Vec::new();
    let eval = recipe.evaluate_expressions();

    for cycle in &eval.cycles {
        diags.push(StepRecipeDiagnostic {
            code: "recipe.expression-cycle".to_owned(),
            affected: cycle.clone(),
            message: format!(
                "expression dependency cycle detected in recipe '{}': {}",
                recipe.recipe_key,
                cycle.join(" -> ")
            ),
        });
    }
    for (expr_key, missing_param) in &eval.missing_parameters {
        diags.push(StepRecipeDiagnostic {
            code: "recipe.missing-parameter-dependency".to_owned(),
            affected: vec![expr_key.clone(), missing_param.clone()],
            message: format!(
                "expression '{expr_key}' references missing parameter '{missing_param}'"
            ),
        });
    }
    for (expr_key, missing_elem) in &eval.missing_elements {
        diags.push(StepRecipeDiagnostic {
            code: "recipe.missing-element-dependency".to_owned(),
            affected: vec![expr_key.clone(), missing_elem.clone()],
            message: format!("expression '{expr_key}' references missing element '{missing_elem}'"),
        });
    }
    for expr_key in &eval.inert_expressions {
        let reason = recipe
            .expressions
            .iter()
            .find(|e| &e.key == expr_key)
            .and_then(|e| match &e.kind {
                StepExpressionKind::InertUnsupported { reason } => Some(reason.as_str()),
                StepExpressionKind::Structured { .. } => None,
            })
            .unwrap_or("unsupported expression syntax");
        diags.push(StepRecipeDiagnostic {
            code: "recipe.unsupported-expression-inert".to_owned(),
            affected: vec![expr_key.clone()],
            message: format!("expression '{expr_key}' kept inert: {reason}"),
        });
    }

    for binding in &recipe.evaluated_shapes {
        if binding.role != StepEvaluatedShapeRole::Current {
            continue;
        }
        let is_mismatched_current = binding.paired_recipe_revision != recipe.revision;
        if matches!(binding.status, StepEvaluatedShapeStatus::Stale { .. }) || is_mismatched_current
        {
            let detail = match &binding.status {
                StepEvaluatedShapeStatus::Stale { reason, .. } => reason.clone(),
                _ => format!(
                    "current evaluated shape '{}' paired with '{}' does not match recipe revision '{}'",
                    binding.shape_key, binding.paired_recipe_revision, recipe.revision
                ),
            };
            diags.push(StepRecipeDiagnostic {
                code: "recipe.stale-evaluated-shape".to_owned(),
                affected: vec![binding.shape_key.clone()],
                message: detail,
            });
        }
    }

    let op_by_key: BTreeMap<&str, &StepProceduralOperation> = recipe
        .operations
        .iter()
        .map(|op| (op.key.as_str(), op))
        .collect();
    for seq in &recipe.sequences {
        for (idx, op_key) in seq.ordered_operation_keys.iter().enumerate() {
            match op_by_key.get(op_key.as_str()) {
                None => {
                    diags.push(StepRecipeDiagnostic {
                        code: "recipe.missing-operation-reference".to_owned(),
                        affected: vec![seq.key.clone(), op_key.clone()],
                        message: format!(
                            "sequence '{}' references missing operation '{}'",
                            seq.key, op_key
                        ),
                    });
                }
                Some(op) => {
                    if let StepOperationStatus::MissingReference { missing_target } = &op.status {
                        diags.push(StepRecipeDiagnostic {
                            code: "recipe.missing-operation-reference".to_owned(),
                            affected: vec![seq.key.clone(), missing_target.clone()],
                            message: format!(
                                "sequence '{}' references broken/removed operation '{}'",
                                seq.key, missing_target
                            ),
                        });
                    }
                    if op.sequence_index != idx {
                        diags.push(StepRecipeDiagnostic {
                            code: "recipe.sequence-order-mismatch".to_owned(),
                            affected: vec![seq.key.clone(), op.key.clone()],
                            message: format!(
                                "operation '{}' sequence_index {} disagrees with sequence '{}' position {idx}",
                                op.key, op.sequence_index, seq.key
                            ),
                        });
                    }
                }
            }
        }
    }
    for op in &recipe.operations {
        if let StepOperationStatus::MissingReference { missing_target } = &op.status {
            let already_reported = diags.iter().any(|d| {
                d.code == "recipe.missing-operation-reference"
                    && d.affected.iter().any(|a| a == missing_target)
            });
            if !already_reported {
                diags.push(StepRecipeDiagnostic {
                    code: "recipe.missing-operation-reference".to_owned(),
                    affected: vec![missing_target.clone()],
                    message: format!("operation reference '{missing_target}' is missing or broken"),
                });
            }
        }
    }

    for pmi in &recipe.pmi_attachments {
        let broken_by_op =
            pmi.target_operation_key
                .as_deref()
                .is_some_and(|op_key| match op_by_key.get(op_key) {
                    None => true,
                    Some(op) => matches!(op.status, StepOperationStatus::MissingReference { .. }),
                });
        if matches!(
            pmi.attachment_status,
            StepPmiAttachmentStatus::BrokenTarget { .. }
        ) || broken_by_op
        {
            let detail = match &pmi.attachment_status {
                StepPmiAttachmentStatus::BrokenTarget { reason } => reason.clone(),
                StepPmiAttachmentStatus::Attached => format!(
                    "PMI tolerance '{}' targets missing operation '{:?}'",
                    pmi.key, pmi.target_operation_key
                ),
            };
            diags.push(StepRecipeDiagnostic {
                code: "recipe.broken-pmi-attachment".to_owned(),
                affected: vec![pmi.key.clone()],
                message: detail,
            });
        }
    }

    if recipe.origin == StepRecipeOrigin::RetainedOpaque || !recipe.opaque_records.is_empty() {
        let affected: Vec<String> = if recipe.opaque_records.is_empty() {
            vec![recipe.recipe_key.clone()]
        } else {
            recipe
                .opaque_records
                .iter()
                .map(|r| format!("{}({})", r.entity_name, r.source_entity))
                .collect()
        };
        diags.push(StepRecipeDiagnostic {
            code: "recipe.opaque-recovery".to_owned(),
            affected,
            message: format!(
                "recipe '{}' carries retained opaque recovery data kept distinct from editable recipe data",
                recipe.recipe_key
            ),
        });
    }

    diags.sort_by(|a, b| {
        (&a.code, &a.affected, &a.message).cmp(&(&b.code, &b.affected, &b.message))
    });
    diags
}

/// Parses a pure arithmetic expression string without executing vendor code.
/// Unsupported syntax (calls, unknown tokens, mismatched delimiters) returns
/// [`StepExpressionKind::InertUnsupported`] preserving `source_text`.
pub(crate) fn parse_safe_expression(source_text: &str) -> (StepExpressionKind, Vec<String>) {
    let tokens = match tokenize_expr(source_text) {
        Ok(toks) if !toks.is_empty() => toks,
        Ok(_) => {
            return (
                StepExpressionKind::InertUnsupported {
                    reason: "empty expression".to_owned(),
                },
                Vec::new(),
            );
        }
        Err(reason) => {
            return (StepExpressionKind::InertUnsupported { reason }, Vec::new());
        }
    };
    let mut parser = ExprParser {
        tokens: &tokens,
        pos: 0,
        refs: Vec::new(),
    };
    match parser.parse_additive() {
        Ok(ast) if parser.pos == parser.tokens.len() => {
            let mut refs = parser.refs;
            refs.sort();
            refs.dedup();
            (StepExpressionKind::Structured { ast }, refs)
        }
        Ok(_) => {
            let mut refs = parser.refs;
            refs.sort();
            refs.dedup();
            (
                StepExpressionKind::InertUnsupported {
                    reason: "unexpected trailing token".to_owned(),
                },
                refs,
            )
        }
        Err(reason) => {
            let mut refs = parser.refs;
            refs.sort();
            refs.dedup();
            (StepExpressionKind::InertUnsupported { reason }, refs)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum ExprToken {
    Number(f64, Option<String>),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    LParen,
    RParen,
}

fn is_known_unit(s: &str) -> bool {
    matches!(
        s,
        "mm" | "cm" | "m" | "in" | "ft" | "deg" | "rad" | "unitless"
    )
}

fn tokenize_expr(input: &str) -> Result<Vec<ExprToken>, String> {
    let bytes = input.as_bytes();
    let mut idx = 0usize;
    let mut tokens = Vec::new();
    while idx < bytes.len() {
        let ch = char::from(bytes[idx]);
        if ch.is_ascii_whitespace() {
            idx += 1;
            continue;
        }
        match ch {
            '+' => {
                tokens.push(ExprToken::Plus);
                idx += 1;
            }
            '-' => {
                tokens.push(ExprToken::Minus);
                idx += 1;
            }
            '*' => {
                tokens.push(ExprToken::Star);
                idx += 1;
            }
            '/' => {
                tokens.push(ExprToken::Slash);
                idx += 1;
            }
            '(' => {
                tokens.push(ExprToken::LParen);
                idx += 1;
            }
            ')' => {
                tokens.push(ExprToken::RParen);
                idx += 1;
            }
            '0'..='9' | '.' => {
                let start = idx;
                let mut seen_dot = false;
                while idx < bytes.len() {
                    let c = char::from(bytes[idx]);
                    if c.is_ascii_digit() {
                        idx += 1;
                    } else if c == '.' && !seen_dot {
                        seen_dot = true;
                        idx += 1;
                    } else {
                        break;
                    }
                }
                let num_text = &input[start..idx];
                let value = num_text
                    .parse::<f64>()
                    .map_err(|_| format!("invalid numeric literal '{num_text}'"))?;
                if !value.is_finite() {
                    return Err(format!("non-finite literal '{num_text}'"));
                }
                // Optional whitespace followed by a known unit token.
                let save = idx;
                while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                    idx += 1;
                }
                let unit_start = idx;
                while idx < bytes.len() && bytes[idx].is_ascii_alphabetic() {
                    idx += 1;
                }
                let unit = if unit_start < idx {
                    let candidate = input[unit_start..idx].to_ascii_lowercase();
                    if is_known_unit(&candidate) {
                        Some(candidate)
                    } else {
                        idx = save;
                        None
                    }
                } else {
                    idx = save;
                    None
                };
                tokens.push(ExprToken::Number(value, unit));
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let start = idx;
                while idx < bytes.len() {
                    let c = char::from(bytes[idx]);
                    if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                        idx += 1;
                    } else {
                        break;
                    }
                }
                let ident = input[start..idx].to_owned();
                tokens.push(ExprToken::Ident(ident));
            }
            other => {
                return Err(format!("unsupported token '{other}' in expression"));
            }
        }
    }
    Ok(tokens)
}

struct ExprParser<'a> {
    tokens: &'a [ExprToken],
    pos: usize,
    refs: Vec<String>,
}

impl ExprParser<'_> {
    fn parse_additive(&mut self) -> Result<StepExprNode, String> {
        let mut lhs = self.parse_multiplicative()?;
        while self.pos < self.tokens.len() {
            let op = match self.tokens[self.pos] {
                ExprToken::Plus => StepBinaryOp::Add,
                ExprToken::Minus => StepBinaryOp::Sub,
                _ => break,
            };
            self.pos += 1;
            let rhs = self.parse_multiplicative()?;
            lhs = StepExprNode::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_multiplicative(&mut self) -> Result<StepExprNode, String> {
        let mut lhs = self.parse_unary()?;
        while self.pos < self.tokens.len() {
            let op = match self.tokens[self.pos] {
                ExprToken::Star => StepBinaryOp::Mul,
                ExprToken::Slash => StepBinaryOp::Div,
                _ => break,
            };
            self.pos += 1;
            let rhs = self.parse_unary()?;
            lhs = StepExprNode::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<StepExprNode, String> {
        if let Some(ExprToken::Minus) = self.tokens.get(self.pos) {
            self.pos += 1;
            let operand = self.parse_unary()?;
            return Ok(StepExprNode::UnaryNeg {
                operand: Box::new(operand),
            });
        }
        if let Some(ExprToken::Plus) = self.tokens.get(self.pos) {
            self.pos += 1;
            return self.parse_unary();
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<StepExprNode, String> {
        let Some(tok) = self.tokens.get(self.pos).cloned() else {
            return Err("unexpected end of expression".to_owned());
        };
        match tok {
            ExprToken::Number(value, unit) => {
                self.pos += 1;
                Ok(StepExprNode::Literal { value, unit })
            }
            ExprToken::Ident(name) => {
                self.pos += 1;
                if matches!(self.tokens.get(self.pos), Some(ExprToken::LParen)) {
                    return Err(format!(
                        "unsupported function call '{name}(...)' kept inert"
                    ));
                }
                self.refs.push(name.clone());
                Ok(StepExprNode::ParamRef { key: name })
            }
            ExprToken::LParen => {
                self.pos += 1;
                let inner = self.parse_additive()?;
                if !matches!(self.tokens.get(self.pos), Some(ExprToken::RParen)) {
                    return Err("unclosed parenthesis in expression".to_owned());
                }
                self.pos += 1;
                Ok(inner)
            }
            other => Err(format!("unexpected token {other:?} in expression")),
        }
    }
}

fn detect_expr_cycles<'a>(
    node: &'a str,
    expr_by_target: &BTreeMap<&'a str, &'a StepRecipeExpression>,
    color: &mut BTreeMap<&'a str, u8>,
    stack: &mut Vec<&'a str>,
    cycles: &mut BTreeSet<Vec<String>>,
) {
    color.insert(node, 1);
    stack.push(node);
    if let Some(expr) = expr_by_target.get(node) {
        for dep in &expr.referenced_parameters {
            let dep_key = dep.as_str();
            match color.get(dep_key).copied().unwrap_or(0) {
                0 => {
                    if expr_by_target.contains_key(dep_key) {
                        detect_expr_cycles(dep_key, expr_by_target, color, stack, cycles);
                    }
                }
                1 => {
                    if let Some(pos) = stack.iter().position(|&item| item == dep_key) {
                        let mut cycle: Vec<String> =
                            stack[pos..].iter().map(|s| (*s).to_owned()).collect();
                        cycle.push(dep_key.to_owned());
                        cycles.insert(cycle);
                    }
                }
                _ => {}
            }
        }
    }
    stack.pop();
    color.insert(node, 2);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitDimension {
    Length,
    Angle,
    Dimensionless,
}

fn unit_to_base(unit: &str) -> Option<(UnitDimension, f64)> {
    use cadmpeg_ir::design::units::UnitSymbol::{Cm, Deg, Ft, In, Mm, Rad, M};
    match unit.to_ascii_lowercase().as_str() {
        "mm" | "millimetre" | "millimeter" => Some((UnitDimension::Length, Mm.canonical().0)),
        "cm" | "centimetre" | "centimeter" => Some((UnitDimension::Length, Cm.canonical().0)),
        "m" | "metre" | "meter" => Some((UnitDimension::Length, M.canonical().0)),
        "in" | "inch" => Some((UnitDimension::Length, In.canonical().0)),
        "ft" | "foot" => Some((UnitDimension::Length, Ft.canonical().0)),
        "rad" | "radian" => Some((UnitDimension::Angle, Rad.canonical().0)),
        "deg" | "degree" => Some((UnitDimension::Angle, Deg.canonical().0)),
        "" | "unitless" | "scalar" => Some((UnitDimension::Dimensionless, 1.0)),
        _ => None,
    }
}

pub(crate) fn convert_unit(value: f64, from_unit: &str, to_unit: &str) -> Result<f64, String> {
    if from_unit.eq_ignore_ascii_case(to_unit) {
        return Ok(value);
    }
    let Some((from_dim, from_scale)) = unit_to_base(from_unit) else {
        return Err(format!("unknown unit '{from_unit}'"));
    };
    let Some((to_dim, to_scale)) = unit_to_base(to_unit) else {
        return Err(format!("unknown unit '{to_unit}'"));
    };
    if from_dim == UnitDimension::Dimensionless || to_dim == UnitDimension::Dimensionless {
        return Ok(value);
    }
    if from_dim != to_dim {
        return Err(format!(
            "incompatible units '{from_unit}' ({from_dim:?}) and '{to_unit}' ({to_dim:?})"
        ));
    }
    Ok(value * from_scale / to_scale)
}

fn eval_ast(
    node: &StepExprNode,
    values: &BTreeMap<String, StepEvaluatedValue>,
    target_unit: &str,
) -> Result<f64, String> {
    let (val, unit) = eval_ast_with_unit(node, values)?;
    match unit {
        Some(u) => convert_unit(val, &u, target_unit),
        None => Ok(val),
    }
}

fn eval_ast_with_unit(
    node: &StepExprNode,
    values: &BTreeMap<String, StepEvaluatedValue>,
) -> Result<(f64, Option<String>), String> {
    match node {
        StepExprNode::Literal { value, unit } => Ok((*value, unit.clone())),
        StepExprNode::ParamRef { key } => {
            let Some(val) = values.get(key) else {
                return Err(format!("unresolved parameter '{key}'"));
            };
            Ok((val.value, Some(val.unit.clone())))
        }
        StepExprNode::UnaryNeg { operand } => {
            let (v, u) = eval_ast_with_unit(operand, values)?;
            Ok((-v, u))
        }
        StepExprNode::Binary { op, lhs, rhs } => {
            let (lv, lu) = eval_ast_with_unit(lhs, values)?;
            let (rv, ru) = eval_ast_with_unit(rhs, values)?;
            match op {
                StepBinaryOp::Add | StepBinaryOp::Sub => {
                    let (out_unit, r_conv) = match (lu.as_deref(), ru.as_deref()) {
                        (Some(l), Some(r)) => (Some(l.to_owned()), convert_unit(rv, r, l)?),
                        (Some(l), None) => (Some(l.to_owned()), rv),
                        (None, Some(r)) => (Some(r.to_owned()), rv),
                        (None, None) => (None, rv),
                    };
                    let res = if *op == StepBinaryOp::Add {
                        lv + r_conv
                    } else {
                        lv - r_conv
                    };
                    if !res.is_finite() {
                        return Err("non-finite arithmetic result".to_owned());
                    }
                    Ok((res, out_unit))
                }
                StepBinaryOp::Mul => {
                    let res = lv * rv;
                    if !res.is_finite() {
                        return Err("non-finite multiplication result".to_owned());
                    }
                    let unit = lu.or(ru);
                    Ok((res, unit))
                }
                StepBinaryOp::Div => {
                    if rv == 0.0 {
                        return Err("division by zero".to_owned());
                    }
                    let res = lv / rv;
                    if !res.is_finite() {
                        return Err("non-finite division result".to_owned());
                    }
                    let unit = match (lu, ru) {
                        (Some(l), Some(r)) if l.eq_ignore_ascii_case(&r) => None,
                        (l, _) => l,
                    };
                    Ok((res, unit))
                }
            }
        }
    }
}
