// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 exporter for manufacturing operation histories,
//! work-instruction document links, inspection evidence, and edition-gated
//! AP242 Edition 4 task-method graphs (`#5802`).

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::manufacturing::{
    validate_operation_history, validate_task_method_graph, MethodGraphRepresentation,
    StepActionMethod, StepManufacturingOperationHistory, StepTaskMethodGraph,
};
use crate::writer::{push_ref, push_refs, string, Ref, StepEmit};

/// Loads decoded manufacturing operation histories from the `step` native namespace.
pub(crate) fn load_histories(
    namespace: Option<&NativeNamespace>,
) -> Vec<StepManufacturingOperationHistory> {
    let Some(arena) = namespace.and_then(|ns| {
        ns.arenas()
            .get(crate::native::MANUFACTURING_OPERATIONS_ARENA)
    }) else {
        return Vec::new();
    };
    arena
        .iter()
        .filter_map(|record| {
            cadmpeg_core::serde_erase::json::to_value(record)
                .ok()
                .and_then(|value| {
                    cadmpeg_core::serde_erase::json::from_value::<
                        StepManufacturingOperationHistory,
                    >(value)
                    .ok()
                })
        })
        .collect()
}

/// Loads decoded AP242 Edition 4 task-method graphs from the `step` native namespace.
pub(crate) fn load_task_graphs(namespace: Option<&NativeNamespace>) -> Vec<StepTaskMethodGraph> {
    let Some(arena) =
        namespace.and_then(|ns| ns.arenas().get(crate::native::TASK_METHOD_GRAPHS_ARENA))
    else {
        return Vec::new();
    };
    arena
        .iter()
        .filter_map(|record| {
            cadmpeg_core::serde_erase::json::to_value(record)
                .ok()
                .and_then(|value| {
                    cadmpeg_core::serde_erase::json::from_value::<StepTaskMethodGraph>(value).ok()
                })
        })
        .collect()
}

/// Checks export compatibility of manufacturing operation histories and
/// task-method graphs against `schema`.
///
/// When `refuse_lossy` is `true`, returns an error if any association,
/// document link, or task-method graph cannot be transferred losslessly.
pub(crate) fn plan_losses(
    histories: &[StepManufacturingOperationHistory],
    task_graphs: &[StepTaskMethodGraph],
    schema: StepSchema,
    refuse_lossy: bool,
) -> Result<Vec<LossNote>, CodecError> {
    if histories.is_empty() && task_graphs.is_empty() {
        return Ok(Vec::new());
    }
    let mut losses = Vec::new();
    let mut refusal_reasons = Vec::new();

    for history in histories {
        for diag in validate_operation_history(history) {
            match diag.code.as_str() {
                "operation.document_unresolved" => {
                    losses
                        .push(StepLossCode::OperationDocumentUnresolved.note(diag.message.clone()));
                    refusal_reasons.push(diag.message);
                }
                "precedence.cycle" => {
                    losses.push(StepLossCode::OperationPrecedenceCycle.note(diag.message.clone()));
                    refusal_reasons.push(diag.message);
                }
                _ => {}
            }
        }
        if !schema.supports_action_method_with_documents() {
            let has_method_docs = history.methods.iter().any(|m| !m.document_keys.is_empty())
                || history
                    .operations
                    .iter()
                    .any(|op| !history.effective_document_keys(op).is_empty());
            if has_method_docs {
                let msg = format!(
                    "operation history '{}' uses ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS, which is unavailable in {}",
                    history.part_scope,
                    schema.id()
                );
                losses.push(StepLossCode::OperationAssociationUnavailable.note(msg.clone()));
                refusal_reasons.push(msg);
            }
        }
        if !schema.supports_applied_manufacturing_assignments() {
            let has_assignments = history
                .operations
                .iter()
                .any(|op| !op.responsibilities.is_empty() || op.target_part.is_some());
            if has_assignments {
                let msg = format!(
                    "operation history '{}' uses APPLIED_ACTION_ASSIGNMENT / APPLIED_ORGANIZATION_ASSIGNMENT / APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT, which are unavailable in {}",
                    history.part_scope,
                    schema.id()
                );
                losses.push(StepLossCode::OperationAssociationUnavailable.note(msg.clone()));
                refusal_reasons.push(msg);
            }
        }
    }

    // All writable Part 21 targets currently top out at AP242 Edition 3; E4 task-method
    // graphs cannot be exported as usable graphs to these targets.
    for graph in task_graphs {
        let diag_msgs = validate_task_method_graph(graph);
        for diag in diag_msgs {
            losses.push(StepLossCode::TaskMethodLinkIncomplete.note(diag.message.clone()));
            refusal_reasons.push(diag.message);
        }
        let kind_label = match graph.representation {
            MethodGraphRepresentation::UsableGraph => "usable AP242-E4 task-method graph",
            MethodGraphRepresentation::RetainedOpaque => "retained opaque task-method graph",
        };
        let msg = format!(
            "{kind_label} '{}' cannot be exported as a usable graph to {} (requires AP242 Edition 4 TASK_METHOD / TASK_METHOD_VERSION / TASK_INVOCATION / control elements)",
            graph.id,
            schema.id()
        );
        losses.push(StepLossCode::TaskMethodGraphUnavailable.note(msg.clone()));
        refusal_reasons.push(msg);

        let has_structured_control = graph.elements.iter().any(|el| {
            matches!(
                el.kind,
                crate::manufacturing::TaskElementKind::TaskElementSequence
                    | crate::manufacturing::TaskElementKind::DecisionPoint
                    | crate::manufacturing::TaskElementKind::LoopingElement
                    | crate::manufacturing::TaskElementKind::ExitLoop
                    | crate::manufacturing::TaskElementKind::ConcurrentTaskElement
                    | crate::manufacturing::TaskElementKind::SimultaneousTaskElement
            )
        });
        if has_structured_control {
            let flat_msg = format!(
                "task-method graph '{}' control structure (sequence, decision, loop/exit, or concurrent elements) would be flattened on export to {}",
                graph.id,
                schema.id()
            );
            losses.push(StepLossCode::TaskMethodFlattened.note(flat_msg.clone()));
            refusal_reasons.push(flat_msg);
        }
    }

    if refuse_lossy && !refusal_reasons.is_empty() {
        return Err(CodecError::InvalidInput(format!(
            "refusing lossy transfer of manufacturing operation links to {}: {}",
            schema.id(),
            refusal_reasons.join("; ")
        )));
    }
    Ok(losses)
}

/// Emits manufacturing operation histories into Part 21 entities with fresh
/// instance numbers.
///
/// When two operations share a `method_key` but have different effective
/// document sets (for instance after editing only operation `D`'s document
/// revision in CADIR), distinct `ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS`
/// instances are emitted so reopening without source keeps `B` and `D`
/// independently bound to their respective revisions.
pub(crate) fn emit_histories(
    emitter: &mut impl StepEmit,
    histories: &[StepManufacturingOperationHistory],
    schema: StepSchema,
    product_def_ref: Option<Ref>,
    length_unit_ref: Option<Ref>,
) {
    if histories.is_empty() {
        return;
    }
    let supports_method_docs = schema.supports_action_method_with_documents();
    let supports_applied = schema.supports_applied_manufacturing_assignments();

    for history in histories {
        // Emit resolved documents and their version assignments.
        let mut doc_refs: BTreeMap<String, Ref> = BTreeMap::new();
        let mut doc_type_ref: Option<Ref> = None;
        for doc in &history.documents {
            if !doc.resolved {
                continue;
            }
            let type_name = doc.kind.as_deref().unwrap_or("work instruction");
            let type_ref = *doc_type_ref.get_or_insert_with(|| {
                emitter.emit_entity("DOCUMENT_TYPE", |out| {
                    out.push_str(&string(type_name));
                })
            });
            let dref = emitter.emit_entity("DOCUMENT", |out| {
                out.push_str(&string(doc.doc_id.as_deref().unwrap_or(&doc.key)));
                out.push(',');
                out.push_str(&string(doc.name.as_deref().unwrap_or(&doc.key)));
                out.push(',');
                match doc.description.as_deref() {
                    Some(desc) => out.push_str(&string(desc)),
                    None => out.push('$'),
                }
                out.push(',');
                push_ref(out, type_ref);
            });
            if let Some(rev) = doc.revision.as_deref() {
                if supports_applied {
                    let role = emitter.emit_entity("IDENTIFICATION_ROLE", |out| {
                        out.push_str("'version',''");
                    });
                    emitter.emit_entity("APPLIED_IDENTIFICATION_ASSIGNMENT", |out| {
                        out.push_str(&string(rev));
                        out.push(',');
                        push_ref(out, role);
                        out.push_str(",(");
                        push_ref(out, dref);
                        out.push(')');
                    });
                }
            }
            doc_refs.insert(doc.key.clone(), dref);
        }

        let methods_by_key: BTreeMap<&str, &StepActionMethod> = history
            .methods
            .iter()
            .map(|m| (m.key.as_str(), m))
            .collect();

        // Intern emitted action methods by `(method_key, effective_doc_keys)`.
        let mut emitted_methods: BTreeMap<(Option<String>, Vec<String>), Ref> = BTreeMap::new();
        let mut action_refs: BTreeMap<String, Ref> = BTreeMap::new();

        // Optional shared length-measure unit context for observations.
        let obs_unit_ref = length_unit_ref;
        let obs_context_ref: Option<Ref> = if history
            .operations
            .iter()
            .any(|op| !op.observations.is_empty())
        {
            Some(emitter.emit_entity("REPRESENTATION_CONTEXT", |out| {
                out.push_str("'inspection','manufacturing evidence'");
            }))
        } else {
            None
        };

        for op in &history.operations {
            let eff_docs = history.effective_document_keys(op);
            let method_pair_key = (op.method_key.clone(), eff_docs.clone());
            let method_ref = *emitted_methods.entry(method_pair_key).or_insert_with(|| {
                let resolved_docs: Vec<Ref> = eff_docs
                    .iter()
                    .filter_map(|k| doc_refs.get(k).copied())
                    .collect();
                let (m_name, m_desc, m_cons, m_purp, constrained) = op
                    .method_key
                    .as_deref()
                    .and_then(|mk| methods_by_key.get(mk))
                    .map_or((op.label.as_str(), None, "", "", false), |m| {
                        (
                            m.name.as_str(),
                            m.description.as_deref(),
                            m.consequence.as_str(),
                            m.purpose.as_str(),
                            m.constrained,
                        )
                    });
                if supports_method_docs && !resolved_docs.is_empty() {
                    let entity = if constrained {
                        "ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS_CONSTRAINED"
                    } else {
                        "ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS"
                    };
                    emitter.emit_entity(entity, |out| {
                        out.push_str(&string(m_name));
                        out.push(',');
                        match m_desc {
                            Some(d) => out.push_str(&string(d)),
                            None => out.push('$'),
                        }
                        out.push(',');
                        out.push_str(&string(m_cons));
                        out.push(',');
                        out.push_str(&string(m_purp));
                        out.push(',');
                        push_refs(out, &resolved_docs);
                        if constrained {
                            out.push_str(",()");
                        }
                    })
                } else {
                    emitter.emit_entity("ACTION_METHOD", |out| {
                        out.push_str(&string(m_name));
                        out.push(',');
                        match m_desc {
                            Some(d) => out.push_str(&string(d)),
                            None => out.push('$'),
                        }
                        out.push(',');
                        out.push_str(&string(m_cons));
                        out.push(',');
                        out.push_str(&string(m_purp));
                    })
                }
            });

            let directive_ref = (op.action_kind
                == crate::manufacturing::StepActionKind::DirectedAction)
                .then(|| {
                    emitter.emit_entity("ACTION_DIRECTIVE", |out| {
                        out.push_str(&string(op.directive.as_deref().unwrap_or("")));
                        out.push_str(",$,$,$,()");
                    })
                });
            let aref = emitter.emit_entity(op.action_kind.entity_name(), |out| {
                out.push_str(&string(&op.label));
                out.push(',');
                match op.description.as_deref() {
                    Some(d) => out.push_str(&string(d)),
                    None => out.push('$'),
                }
                out.push(',');
                push_ref(out, method_ref);
                if let Some(dref) = directive_ref {
                    out.push(',');
                    push_ref(out, dref);
                }
            });
            emitter.emit_entity("ID_ATTRIBUTE", |out| {
                out.push_str(&string(&op.local_id));
                out.push(',');
                push_ref(out, aref);
            });

            // Assign operation to product definition target when supported.
            if supports_applied {
                if let Some(pd_ref) = product_def_ref {
                    emitter.emit_entity("APPLIED_ACTION_ASSIGNMENT", |out| {
                        push_ref(out, aref);
                        out.push_str(",(");
                        push_ref(out, pd_ref);
                        out.push(')');
                    });
                }
                for resp in &op.responsibilities {
                    let org_ref = emitter.emit_entity("ORGANIZATION", |out| {
                        match resp.organization_id.as_deref() {
                            Some(oid) => out.push_str(&string(oid)),
                            None => out.push('$'),
                        }
                        out.push(',');
                        out.push_str(&string(resp.organization_name.as_deref().unwrap_or("")));
                        out.push_str(",$");
                    });
                    if resp.is_person_and_organization {
                        let person_ref = emitter.emit_entity("PERSON", |out| {
                            out.push_str(&string(resp.person_id.as_deref().unwrap_or("")));
                            out.push(',');
                            match resp.person_last_name.as_deref() {
                                Some(n) => out.push_str(&string(n)),
                                None => out.push('$'),
                            }
                            out.push(',');
                            match resp.person_first_name.as_deref() {
                                Some(n) => out.push_str(&string(n)),
                                None => out.push('$'),
                            }
                            out.push_str(",$,$,$");
                        });
                        let po_ref = emitter.emit_entity("PERSON_AND_ORGANIZATION", |out| {
                            push_ref(out, person_ref);
                            out.push(',');
                            push_ref(out, org_ref);
                        });
                        let role_ref = emitter.emit_entity("PERSON_AND_ORGANIZATION_ROLE", |out| {
                            out.push_str(&string(&resp.role));
                        });
                        emitter.emit_entity("APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT", |out| {
                            push_ref(out, po_ref);
                            out.push(',');
                            push_ref(out, role_ref);
                            out.push_str(",(");
                            push_ref(out, aref);
                            out.push(')');
                        });
                    } else {
                        let role_ref = emitter.emit_entity("ORGANIZATION_ROLE", |out| {
                            out.push_str(&string(&resp.role));
                        });
                        emitter.emit_entity("APPLIED_ORGANIZATION_ASSIGNMENT", |out| {
                            push_ref(out, org_ref);
                            out.push(',');
                            push_ref(out, role_ref);
                            out.push_str(",(");
                            push_ref(out, aref);
                            out.push(')');
                        });
                    }
                }
            }

            // Emit inspection observations distinctly with scoped ID_ATTRIBUTE.
            if let (Some(ctx_ref), Some(unit_ref)) = (obs_context_ref, obs_unit_ref) {
                for obs in &op.observations {
                    let prop_ref = emitter.emit_entity("ACTION_PROPERTY", |out| {
                        out.push_str(&string(&obs.characteristic));
                        out.push(',');
                        match obs.description.as_deref() {
                            Some(d) => out.push_str(&string(d)),
                            None => out.push('$'),
                        }
                        out.push(',');
                        push_ref(out, aref);
                    });
                    let item_ref = if let Some(val_mm) = obs.value_mm {
                        emitter.emit_entity("MEASURE_REPRESENTATION_ITEM", |out| {
                            out.push_str(&string(&obs.observation_key));
                            out.push_str(",LENGTH_MEASURE(");
                            out.push_str(&crate::writer::Emitter::real(val_mm));
                            out.push_str("),");
                            push_ref(out, unit_ref);
                        })
                    } else {
                        emitter.emit_entity("VALUE_REPRESENTATION_ITEM", |out| {
                            out.push_str(&string(&obs.observation_key));
                            out.push(',');
                            out.push_str(&string(obs.raw_value.as_deref().unwrap_or("")));
                        })
                    };
                    emitter.emit_entity("ID_ATTRIBUTE", |out| {
                        out.push_str(&string(&obs.observation_key));
                        out.push(',');
                        push_ref(out, item_ref);
                    });
                    let rep_ref = emitter.emit_entity("REPRESENTATION", |out| {
                        out.push_str(&string(&obs.observation_key));
                        out.push_str(",(");
                        push_ref(out, item_ref);
                        out.push_str("),");
                        push_ref(out, ctx_ref);
                    });
                    emitter.emit_entity("ACTION_PROPERTY_REPRESENTATION", |out| {
                        out.push_str(&string(&obs.characteristic));
                        out.push_str(",$,");
                        push_ref(out, prop_ref);
                        out.push(',');
                        push_ref(out, rep_ref);
                    });
                }
            }

            action_refs.insert(op.key.clone(), aref);
        }

        // Emit explicit directed `ACTION_RELATIONSHIP` edges with roles.
        for rel in &history.relationships {
            let (Some(&from_ref), Some(&to_ref)) =
                (action_refs.get(&rel.from_key), action_refs.get(&rel.to_key))
            else {
                continue;
            };
            let rel_ref = emitter.emit_entity("ACTION_RELATIONSHIP", |out| {
                out.push_str(&string(&rel.name));
                out.push(',');
                match rel.description.as_deref() {
                    Some(d) => out.push_str(&string(d)),
                    None => out.push('$'),
                }
                out.push(',');
                push_ref(out, from_ref);
                out.push(',');
                push_ref(out, to_ref);
            });
            if !rel.role_label.is_empty() {
                let role_ref = emitter.emit_entity("OBJECT_ROLE", |out| {
                    out.push_str(&string(&rel.role_label));
                    out.push_str(",$");
                });
                emitter.emit_entity("ROLE_ASSOCIATION", |out| {
                    push_ref(out, role_ref);
                    out.push(',');
                    push_ref(out, rel_ref);
                });
            }
        }
    }
}
