// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 exporter for authored AP242 design recipes kept strictly
//! separate from evaluated/baked shapes (`#5801`).

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::report::loss::LossNote;

use crate::design_recipe::{
    validate_design_recipe, StepDesignRecipeRecord, StepEvaluatedShapeRole,
    StepEvaluatedShapeStatus, StepOperationStatus, StepParameterRole, StepPmiAttachmentStatus,
    StepRecipeOrigin,
};
use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::reader::design_recipe::escape_field;
use crate::writer::{push_ref, push_refs, string, Emitter, Ref, StepEmit};

/// Loads decoded design recipes from the `step` native `design_recipes` arena.
pub(crate) fn load_recipes(namespace: Option<&NativeNamespace>) -> Vec<StepDesignRecipeRecord> {
    let Some(arena) = namespace.and_then(|ns| ns.arenas().get(crate::native::DESIGN_RECIPES_ARENA))
    else {
        return Vec::new();
    };
    arena
        .iter()
        .filter_map(|record| {
            cadmpeg_core::serde_erase::json::to_value(record)
                .ok()
                .and_then(|value| {
                    cadmpeg_core::serde_erase::json::from_value::<StepDesignRecipeRecord>(value)
                        .ok()
                })
        })
        .collect()
}

/// Checks export compatibility of design recipes against `schema` and names
/// every loss before writing.
///
/// When `refuse_lossy` is `true`, returns an error if any recipe cannot be
/// transferred losslessly.
pub(crate) fn plan_losses(
    recipes: &[StepDesignRecipeRecord],
    schema: StepSchema,
    refuse_lossy: bool,
) -> Result<Vec<LossNote>, CodecError> {
    if recipes.is_empty() {
        return Ok(Vec::new());
    }
    let mut losses = Vec::new();
    let mut refusal_reasons = Vec::new();

    for recipe in recipes {
        if !schema.supports_design_recipes() {
            let msg = format!(
                "design recipe '{}' requires AP242 PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE / EXPLICIT_CONSTRAINT / VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP, unavailable in {}",
                recipe.recipe_key,
                schema.id()
            );
            losses.push(StepLossCode::DesignRecipeSchemaUnavailable.note(msg.clone()));
            refusal_reasons.push(msg);
        }
        if recipe.origin == StepRecipeOrigin::RetainedOpaque && recipe.opaque_records.is_empty() {
            let msg = format!(
                "design recipe '{}' is retained opaque recovery data distinct from editable recipe data",
                recipe.recipe_key
            );
            losses.push(StepLossCode::DesignRecipeOpaqueRecovery.note(msg.clone()));
            refusal_reasons.push(msg);
        }
        for diag in validate_design_recipe(recipe) {
            let code = match diag.code.as_str() {
                "recipe.expression-cycle" => StepLossCode::DesignRecipeExpressionCycle,
                "recipe.missing-parameter-dependency" | "recipe.missing-element-dependency" => {
                    StepLossCode::DesignRecipeMissingDependency
                }
                "recipe.unsupported-expression-inert" => {
                    StepLossCode::DesignRecipeUnsupportedExpressionInert
                }
                "recipe.stale-evaluated-shape" => StepLossCode::DesignRecipeStaleEvaluatedShape,
                "recipe.missing-operation-reference" => {
                    StepLossCode::DesignRecipeMissingOperationRef
                }
                "recipe.broken-pmi-attachment" => StepLossCode::DesignRecipeBrokenPmiAttachment,
                "recipe.opaque-recovery" => StepLossCode::DesignRecipeOpaqueRecovery,
                _ => continue,
            };
            losses.push(code.note(diag.message.clone()));
            refusal_reasons.push(diag.message);
        }
    }

    if refuse_lossy && !refusal_reasons.is_empty() {
        return Err(CodecError::InvalidInput(format!(
            "refusing lossy export of design recipes to {}: {}",
            schema.id(),
            refusal_reasons.join("; ")
        )));
    }
    Ok(losses)
}

fn emit_unit_ref(
    emitter: &mut impl StepEmit,
    unit: &str,
    cache: &mut BTreeMap<String, Ref>,
) -> Ref {
    let key = unit.to_ascii_lowercase();
    if let Some(&r) = cache.get(&key) {
        return r;
    }
    let uref = match key.as_str() {
        "mm" | "millimetre" | "millimeter" => emitter.emit_with("LENGTH_UNIT", |out| {
            out.push_str("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )");
        }),
        "cm" | "centimetre" | "centimeter" => emitter.emit_with("LENGTH_UNIT", |out| {
            out.push_str("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.) )");
        }),
        "m" | "metre" | "meter" => emitter.emit_with("LENGTH_UNIT", |out| {
            out.push_str("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.) )");
        }),
        "in" | "inch" => {
            let metre = emit_unit_ref(emitter, "m", cache);
            let dim = emitter.emit_entity("DIMENSIONAL_EXPONENTS", |out| {
                out.push_str("1.,0.,0.,0.,0.,0.,0.");
            });
            let factor = emitter.emit_entity("LENGTH_MEASURE_WITH_UNIT", |out| {
                out.push_str("LENGTH_MEASURE(0.0254),");
                push_ref(out, metre);
            });
            emitter.emit_with("CONVERSION_BASED_UNIT", |out| {
                out.push_str("( CONVERSION_BASED_UNIT('inch',");
                push_ref(out, factor);
                out.push_str(") LENGTH_UNIT() NAMED_UNIT(");
                push_ref(out, dim);
                out.push_str(") )");
            })
        }
        "deg" | "degree" => {
            let rad = emit_unit_ref(emitter, "rad", cache);
            let dim = emitter.emit_entity("DIMENSIONAL_EXPONENTS", |out| {
                out.push_str("0.,0.,0.,0.,0.,0.,0.");
            });
            let factor = emitter.emit_entity("PLANE_ANGLE_MEASURE_WITH_UNIT", |out| {
                out.push_str("PLANE_ANGLE_MEASURE(");
                out.push_str(&Emitter::real(
                    cadmpeg_ir::design::units::UnitSymbol::Deg.canonical().0,
                ));
                out.push_str("),");
                push_ref(out, rad);
            });
            emitter.emit_with("CONVERSION_BASED_UNIT", |out| {
                out.push_str("( CONVERSION_BASED_UNIT('degree',");
                push_ref(out, factor);
                out.push_str(") NAMED_UNIT(");
                push_ref(out, dim);
                out.push_str(") PLANE_ANGLE_UNIT() )");
            })
        }
        "rad" | "radian" => emitter.emit_with("PLANE_ANGLE_UNIT", |out| {
            out.push_str("( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )");
        }),
        _ => emitter.emit_with("LENGTH_UNIT", |out| {
            out.push_str("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )");
        }),
    };
    cache.insert(key, uref);
    uref
}

/// Emits authored design recipes as standard AP242 Part 21 entities strictly
/// separate from evaluated/baked shapes. Does nothing for non-AP242 schemas.
pub(crate) fn emit_recipes(
    emitter: &mut impl StepEmit,
    recipes: &[StepDesignRecipeRecord],
    schema: StepSchema,
    context_ref: Option<Ref>,
) {
    if recipes.is_empty() || !schema.supports_design_recipes() {
        return;
    }

    let mut unit_cache: BTreeMap<String, Ref> = BTreeMap::new();
    let app_ctx = emitter.emit_entity("APPLICATION_CONTEXT", |out| {
        out.push_str("'managed model based 3d engineering'");
    });
    let prod_ctx = emitter.emit_entity("PRODUCT_CONTEXT", |out| {
        out.push_str("'',");
        push_ref(out, app_ctx);
        out.push_str(",'mechanical'");
    });
    let pd_ctx = emitter.emit_entity("PRODUCT_DEFINITION_CONTEXT", |out| {
        out.push_str("'part definition',");
        push_ref(out, app_ctx);
        out.push_str(",'design'");
    });

    for recipe in recipes {
        let len_unit = emit_unit_ref(emitter, &recipe.length_unit, &mut unit_cache);
        let rep_ctx = match context_ref {
            Some(c) => c,
            None => emitter.emit_entity("GEOMETRIC_REPRESENTATION_CONTEXT", |out| {
                out.push('3');
            }),
        };

        // Scope each recipe to its own part definition so cross-part isolation holds on reopen.
        let prod = emitter.emit_entity("PRODUCT", |out| {
            out.push_str(&string(&recipe.part_scope));
            out.push(',');
            out.push_str(&string(&recipe.part_scope));
            out.push_str(",'',");
            push_refs(out, &[prod_ctx]);
        });
        let pdf = emitter.emit_entity("PRODUCT_DEFINITION_FORMATION", |out| {
            out.push_str(&string(&recipe.revision));
            out.push_str(",'',");
            push_ref(out, prod);
        });
        let pd = emitter.emit_entity("PRODUCT_DEFINITION", |out| {
            out.push_str(&string(&recipe.recipe_key));
            out.push_str(",'',");
            push_ref(out, pdf);
            out.push(',');
            push_ref(out, pd_ctx);
        });
        let pds = emitter.emit_entity("PRODUCT_DEFINITION_SHAPE", |out| {
            out.push_str(&string(&recipe.recipe_key));
            out.push_str(",'',");
            push_ref(out, pd);
        });

        let mut proc_items: Vec<Ref> = Vec::new();
        let mut elem_refs: BTreeMap<String, Ref> = BTreeMap::new();

        // Recipe metadata item.
        let origin_str = match recipe.origin {
            StepRecipeOrigin::Authored => "authored",
            StepRecipeOrigin::RetainedOpaque => "opaque",
        };
        let meta_desc = format!(
            "part={}|occ={}|key={}|name={}|rev={}|origin={}|lu={}|au={}",
            escape_field(&recipe.part_scope),
            escape_field(recipe.occurrence_scope.as_deref().unwrap_or("")),
            escape_field(&recipe.recipe_key),
            escape_field(&recipe.name),
            escape_field(&recipe.revision),
            origin_str,
            escape_field(&recipe.length_unit),
            escape_field(recipe.angle_unit.as_deref().unwrap_or("")),
        );
        proc_items.push(
            emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                out.push_str("'cadmpeg.recipe.meta',");
                out.push_str(&string(&meta_desc));
            }),
        );

        // Parameters (metadata + standard MEASURE_REPRESENTATION_ITEM with unit).
        for param in &recipe.parameters {
            let role = match param.role {
                StepParameterRole::Driving => "driving",
                StepParameterRole::Driven => "driven",
            };
            let desc = format!(
                "key={}|name={}|role={}|unit={}|val={}",
                escape_field(&param.key),
                escape_field(&param.name),
                role,
                escape_field(&param.unit),
                Emitter::real(param.value),
            );
            proc_items.push(
                emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                    out.push_str("'cadmpeg.recipe.param',");
                    out.push_str(&string(&desc));
                }),
            );
            let uref = if param.unit.is_empty() {
                len_unit
            } else {
                emit_unit_ref(emitter, &param.unit, &mut unit_cache)
            };
            let is_angle = matches!(
                param.unit.to_ascii_lowercase().as_str(),
                "deg" | "degree" | "rad" | "radian"
            );
            let mtype = if is_angle {
                "PLANE_ANGLE_MEASURE"
            } else {
                "LENGTH_MEASURE"
            };
            let mref = emitter.emit_with("MEASURE_REPRESENTATION_ITEM", |out| {
                out.push_str("( MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(");
                out.push_str(mtype);
                out.push('(');
                out.push_str(&Emitter::real(param.value));
                out.push_str("),");
                push_ref(out, uref);
                out.push_str(") REPRESENTATION_ITEM(");
                out.push_str(&string(&param.key));
                out.push_str(") )");
            });
            elem_refs.insert(param.key.clone(), mref);
            proc_items.push(mref);
        }

        // Expressions (verbatim source_text preserved inert, never executed).
        for expr in &recipe.expressions {
            let desc = format!(
                "key={}|target={}|unit={}|elems={}|refs={}|src={}",
                escape_field(&expr.key),
                escape_field(&expr.target_parameter),
                escape_field(expr.unit.as_deref().unwrap_or("")),
                escape_field(&expr.referenced_elements.join(",")),
                escape_field(&expr.referenced_parameters.join(",")),
                escape_field(&expr.source_text),
            );
            proc_items.push(
                emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                    out.push_str("'cadmpeg.recipe.expr',");
                    out.push_str(&string(&desc));
                }),
            );
        }

        // Operations (REPRESENTATION_ITEM for present ops; never fabricate present items for missing ops!).
        let mut op_item_refs: BTreeMap<String, Ref> = BTreeMap::new();
        for op in &recipe.operations {
            let status_str = match &op.status {
                StepOperationStatus::Present => "present".to_owned(),
                StepOperationStatus::MissingReference { missing_target } => {
                    format!("missing:{missing_target}")
                }
            };
            let supp_str = match op.suppressed {
                Some(true) => "true",
                Some(false) => "false",
                None => "none",
            };
            let params_str = op
                .parameters
                .iter()
                .map(|p| format!("{}:{}", p.parameter_key, p.role))
                .collect::<Vec<_>>()
                .join(",");
            let desc = format!(
                "key={}|idx={}|kind={}|name={}|feat={}|supp={}|status={}|params={}|targets={}",
                escape_field(&op.key),
                op.sequence_index,
                escape_field(&op.operation_kind),
                escape_field(&op.name),
                escape_field(op.linked_feature_definition.as_deref().unwrap_or("")),
                supp_str,
                escape_field(&status_str),
                escape_field(&params_str),
                escape_field(&op.target_elements.join(",")),
            );
            proc_items.push(
                emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                    out.push_str("'cadmpeg.recipe.op',");
                    out.push_str(&string(&desc));
                }),
            );
            if matches!(op.status, StepOperationStatus::Present) {
                let op_ref = emitter.emit_entity("REPRESENTATION_ITEM", |out| {
                    out.push_str(&string(&op.key));
                });
                op_item_refs.insert(op.key.clone(), op_ref);
                elem_refs.insert(op.key.clone(), op_ref);
                proc_items.push(op_ref);
            }
        }

        // Explicit constraints keeping controlled vs reference elements strictly separated.
        for constraint in &recipe.constraints {
            let meta = format!(
                "key={}|type={}|name={}|desc={}",
                escape_field(&constraint.key),
                escape_field(&constraint.constraint_type),
                escape_field(&constraint.name),
                escape_field(constraint.description.as_deref().unwrap_or("")),
            );
            proc_items.push(
                emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                    out.push_str("'cadmpeg.recipe.constraint',");
                    out.push_str(&string(&meta));
                }),
            );
            let mut controlled = Vec::new();
            for label in &constraint.constrained_elements {
                let r = *elem_refs.entry(label.clone()).or_insert_with(|| {
                    emitter.emit_entity("REPRESENTATION_ITEM", |out| {
                        out.push_str(&string(label));
                    })
                });
                controlled.push(r);
            }
            let mut reference = Vec::new();
            for label in &constraint.reference_elements {
                let r = *elem_refs.entry(label.clone()).or_insert_with(|| {
                    emitter.emit_entity("REPRESENTATION_ITEM", |out| {
                        out.push_str(&string(label));
                    })
                });
                reference.push(r);
            }
            let cref = emitter.emit_entity("EXPLICIT_CONSTRAINT", |out| {
                out.push_str(&string(&constraint.key));
                out.push(',');
                match constraint.description.as_deref() {
                    Some(d) => out.push_str(&string(d)),
                    None => out.push('$'),
                }
                out.push(',');
                push_refs(out, &controlled);
                out.push(',');
                push_refs(out, &reference);
            });
            proc_items.push(cref);
        }

        // Ordered PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE entities.
        for seq in &recipe.sequences {
            let meta = format!(
                "key={}|name={}|rationale={}|ops={}",
                escape_field(&seq.key),
                escape_field(&seq.name),
                escape_field(seq.rationale.as_deref().unwrap_or("")),
                escape_field(&seq.ordered_operation_keys.join(",")),
            );
            proc_items.push(
                emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                    out.push_str("'cadmpeg.recipe.seq',");
                    out.push_str(&string(&meta));
                }),
            );
            let mut seq_elems = Vec::new();
            let mut supp_elems = Vec::new();
            for op_key in &seq.ordered_operation_keys {
                if let Some(&r) = op_item_refs.get(op_key) {
                    seq_elems.push(r);
                    if recipe
                        .operations
                        .iter()
                        .any(|op| &op.key == op_key && op.suppressed == Some(true))
                    {
                        supp_elems.push(r);
                    }
                }
            }
            let sref = emitter.emit_entity("PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE", |out| {
                out.push_str(&string(&seq.key));
                out.push(',');
                push_refs(out, &seq_elems);
                out.push(',');
                push_refs(out, &supp_elems);
                out.push(',');
                match seq.rationale.as_deref() {
                    Some(r) => out.push_str(&string(r)),
                    None => out.push('$'),
                }
            });
            proc_items.push(sref);
        }

        // Shape pairing metadata items.
        for shape in &recipe.evaluated_shapes {
            let role = match shape.role {
                StepEvaluatedShapeRole::Current => "current",
                StepEvaluatedShapeRole::Alternate => "alternate",
            };
            let status = match &shape.status {
                StepEvaluatedShapeStatus::Current => "current".to_owned(),
                StepEvaluatedShapeStatus::Stale {
                    recipe_revision,
                    shape_revision,
                    reason,
                } => format!("stale:{recipe_revision}:{shape_revision}:{reason}"),
                StepEvaluatedShapeStatus::Unlinked => "unlinked".to_owned(),
            };
            let desc = format!(
                "key={}|rep={}|entity={}|rev={}|pairing={}|role={}|status={}|baked={}",
                escape_field(&shape.shape_key),
                escape_field(&shape.representation_name),
                escape_field(&shape.representation_entity),
                escape_field(&shape.paired_recipe_revision),
                escape_field(&shape.pairing_entity),
                role,
                escape_field(&status),
                if shape.is_baked_geometry {
                    "true"
                } else {
                    "false"
                },
            );
            proc_items.push(
                emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                    out.push_str("'cadmpeg.recipe.shape',");
                    out.push_str(&string(&desc));
                }),
            );
        }

        // PMI attachments (metadata + SHAPE_ASPECT).
        for pmi in &recipe.pmi_attachments {
            let status = match &pmi.attachment_status {
                StepPmiAttachmentStatus::Attached => "attached".to_owned(),
                StepPmiAttachmentStatus::BrokenTarget { reason } => format!("broken:{reason}"),
            };
            let val_str = pmi.value.map_or_else(String::new, Emitter::real);
            let desc = format!(
                "key={}|name={}|kind={}|val={}|unit={}|op={}|target={}|status={}",
                escape_field(&pmi.key),
                escape_field(&pmi.tolerance_name),
                escape_field(&pmi.tolerance_kind),
                val_str,
                escape_field(pmi.unit.as_deref().unwrap_or("")),
                escape_field(pmi.target_operation_key.as_deref().unwrap_or("")),
                escape_field(&pmi.target_element),
                escape_field(&status),
            );
            proc_items.push(
                emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                    out.push_str("'cadmpeg.recipe.pmi',");
                    out.push_str(&string(&desc));
                }),
            );
            if matches!(pmi.attachment_status, StepPmiAttachmentStatus::Attached) {
                emitter.emit_entity("SHAPE_ASPECT", |out| {
                    out.push_str(&string(&pmi.target_element));
                    out.push(',');
                    out.push_str(&string(&pmi.tolerance_name));
                    out.push(',');
                    push_ref(out, pds);
                    out.push_str(",.T.");
                });
            }
        }

        // Retained opaque records kept explicitly distinct from editable items.
        for opq in &recipe.opaque_records {
            let desc = format!(
                "entity={}|src_id={}|raw={}",
                escape_field(&opq.entity_name),
                escape_field(&opq.source_entity),
                escape_field(&opq.raw_text),
            );
            proc_items.push(
                emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                    out.push_str("'cadmpeg.recipe.opaque',");
                    out.push_str(&string(&desc));
                }),
            );
        }

        // Emit the authored PROCEDURAL_SHAPE_REPRESENTATION.
        let proc_rep = emitter.emit_entity("PROCEDURAL_SHAPE_REPRESENTATION", |out| {
            out.push_str(&string(&recipe.recipe_key));
            out.push(',');
            push_refs(out, &proc_items);
            out.push(',');
            push_ref(out, rep_ctx);
        });
        emitter.emit_entity("SHAPE_DEFINITION_REPRESENTATION", |out| {
            push_ref(out, pds);
            out.push(',');
            push_ref(out, proc_rep);
        });

        // Emit separate evaluated/baked shape representations paired via VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP (or alternate relationship).
        for shape in &recipe.evaluated_shapes {
            let rep_entity: &'static str = match shape.representation_entity.as_str() {
                "ADVANCED_BREP_SHAPE_REPRESENTATION" => "ADVANCED_BREP_SHAPE_REPRESENTATION",
                "MANIFOLD_SURFACE_SHAPE_REPRESENTATION" => "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
                "FACETED_BREP_SHAPE_REPRESENTATION" => "FACETED_BREP_SHAPE_REPRESENTATION",
                "TESSELLATED_SHAPE_REPRESENTATION" => "TESSELLATED_SHAPE_REPRESENTATION",
                "SHAPE_REPRESENTATION" => "SHAPE_REPRESENTATION",
                _ => "ADVANCED_BREP_SHAPE_REPRESENTATION",
            };
            let eval_rep = emitter.emit_entity(rep_entity, |out| {
                out.push_str(&string(&shape.representation_name));
                out.push_str(",(),");
                push_ref(out, rep_ctx);
            });
            emitter.emit_entity("SHAPE_DEFINITION_REPRESENTATION", |out| {
                push_ref(out, pds);
                out.push(',');
                push_ref(out, eval_rep);
            });
            if shape.role == StepEvaluatedShapeRole::Current {
                emitter.emit_entity("VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP", |out| {
                    out.push_str(&string(&shape.shape_key));
                    out.push(',');
                    out.push_str(&string(&shape.paired_recipe_revision));
                    out.push(',');
                    push_ref(out, proc_rep);
                    out.push(',');
                    push_ref(out, eval_rep);
                    out.push(',');
                    push_ref(out, eval_rep);
                });
            } else {
                emitter.emit_entity("REPRESENTATION_RELATIONSHIP", |out| {
                    out.push_str(&string(&shape.shape_key));
                    out.push(',');
                    out.push_str(&string(&shape.paired_recipe_revision));
                    out.push(',');
                    push_ref(out, proc_rep);
                    out.push(',');
                    push_ref(out, eval_rep);
                });
            }
        }
    }
}
