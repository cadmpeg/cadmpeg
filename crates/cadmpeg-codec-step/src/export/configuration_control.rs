// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 exporter and target-schema loss planning for AP242
//! configuration control, revisions, serial-number effectivity, scoped
//! security classifications, delivery manifests, interface connector versions,
//! person qualifications, approval scopes, and risk consequences (`#5567`).

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::configuration_control::{
    validate_configuration_control, StepApprovalTargetKind, StepClassificationScope,
    StepConfigurationControlRecord, StepConnectorLinkKind, StepConnectorVersionKind,
    StepMemberIntegrityStatus, StepRiskDisposition, StepRiskScopeKind,
};
use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::writer::{push_ref, push_refs, string, Ref, StepEmit};

/// Loads configuration-control records from `native.step.configuration_control`.
pub(crate) fn load_records(
    namespace: Option<&NativeNamespace>,
) -> Vec<StepConfigurationControlRecord> {
    let Some(arena) =
        namespace.and_then(|ns| ns.arenas().get(crate::native::CONFIGURATION_CONTROL_ARENA))
    else {
        return Vec::new();
    };
    arena
        .iter()
        .filter_map(|record| {
            cadmpeg_core::serde_erase::json::to_value(record)
                .ok()
                .and_then(|value| {
                    cadmpeg_core::serde_erase::json::from_value::<StepConfigurationControlRecord>(
                        value,
                    )
                    .ok()
                })
        })
        .collect()
}

/// Evaluates export losses and target-schema gaps before writing.
/// When `refuse_lossy` is `true`, returns `Err` naming every unrepresentable
/// link or invariant violation.
pub(crate) fn plan_losses(
    records: &[StepConfigurationControlRecord],
    schema: StepSchema,
    refuse_lossy: bool,
) -> Result<Vec<LossNote>, CodecError> {
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let mut losses = Vec::new();
    let mut refusal_reasons = Vec::new();

    for record in records {
        if !schema.supports_applied_configuration_assignments()
            && record.has_applied_configuration_assignments()
        {
            let msg = format!(
                "configuration control '{}' requires APPLIED_* assignments / SERIAL_NUMBERED_EFFECTIVITY, unavailable in {}",
                record.scope,
                schema.id()
            );
            losses.push(StepLossCode::ConfigurationSchemaUnavailable.note(msg.clone()));
            refusal_reasons.push(msg);
        }
        if record.has_e4_governance_links() {
            let mut missing_links: Vec<&str> = Vec::new();
            if !record.interface_links.is_empty() {
                missing_links.push("INTERFACE_CONNECTOR_DESIGN_TO_{PLANNED,REALIZED}");
            }
            if !record.qualification_assignments.is_empty() {
                missing_links.push("APPLIED_QUALIFICATION_TYPE_ASSIGNMENT");
            }
            if !record.risk_assessments.is_empty() {
                missing_links.push("RISK_CONSEQUENCE/RISK_ASSESSMENT");
            }
            let msg = format!(
                "AP242 Edition 4 governance links ({}) cannot be represented losslessly in {}",
                missing_links.join(", "),
                schema.id()
            );
            losses.push(StepLossCode::ConfigurationSchemaUnavailable.note(msg.clone()));
            refusal_reasons.push(msg);
        }

        for occurrence in &record.occurrences {
            if occurrence.transform.is_some_and(|rows| !is_rigid(&rows)) {
                let msg = format!(
                    "managed occurrence '{}' has a placement that is not rigid, which its AXIS2_PLACEMENT_3D cannot state",
                    occurrence.occurrence_id
                );
                losses.push(StepLossCode::OccurrencePlacementNotRigid.note(msg.clone()));
                refusal_reasons.push(msg);
            }
        }

        for diag in validate_configuration_control(record) {
            let code = match diag.code.as_str() {
                "configuration.effectivity-ambiguous" => {
                    StepLossCode::ConfigurationEffectivityAmbiguous
                }
                "configuration.missing-target" => StepLossCode::ConfigurationMissingTarget,
                "configuration.missing-responsible-role" => {
                    StepLossCode::ConfigurationMissingResponsibleRole
                }
                "configuration.scope-lost" => StepLossCode::ConfigurationScopeLost,
                "configuration.delivery-unverified" => {
                    StepLossCode::ConfigurationDeliveryUnverified
                }
                "configuration.interface-product-mismatch" => {
                    StepLossCode::ConfigurationInterfaceProductMismatch
                }
                "configuration.qualification-changed" => {
                    StepLossCode::ConfigurationQualificationChanged
                }
                "configuration.approval-wrong-target-type" => {
                    StepLossCode::ConfigurationApprovalWrongTargetType
                }
                "configuration.risk-scope-violation" => {
                    StepLossCode::ConfigurationRiskScopeViolation
                }
                "configuration.schema-mismatch" => StepLossCode::ConfigurationSchemaMismatch,
                _ => continue,
            };
            losses.push(code.note(diag.message.clone()));
            refusal_reasons.push(diag.message);
        }
    }

    if refuse_lossy && !refusal_reasons.is_empty() {
        return Err(CodecError::InvalidInput(format!(
            "refusing lossy export of configuration control to {}: {}",
            schema.id(),
            refusal_reasons.join("; ")
        )));
    }
    Ok(losses)
}

fn risk_scope_label(scope: StepRiskScopeKind) -> &'static str {
    match scope {
        StepRiskScopeKind::Formation => "formation",
        StepRiskScopeKind::Product => "product",
        StepRiskScopeKind::Occurrence => "occurrence",
        StepRiskScopeKind::Other => "other",
    }
}

fn risk_disposition_label(disposition: StepRiskDisposition) -> &'static str {
    match disposition {
        StepRiskDisposition::Pending => "pending",
        StepRiskDisposition::Accepted => "accepted",
        StepRiskDisposition::Mitigated => "mitigated",
        StepRiskDisposition::Rejected => "rejected",
    }
}

fn member_status_label(status: StepMemberIntegrityStatus) -> &'static str {
    match status {
        StepMemberIntegrityStatus::Verified => "verified",
        StepMemberIntegrityStatus::Changed => "changed",
        StepMemberIntegrityStatus::Missing => "missing",
        StepMemberIntegrityStatus::Unverified => "unverified",
    }
}

fn connector_version_label(kind: StepConnectorVersionKind) -> &'static str {
    match kind {
        StepConnectorVersionKind::Design => "design",
        StepConnectorVersionKind::Planned => "planned",
        StepConnectorVersionKind::Realized => "realized",
    }
}

fn push_triple(out: &mut String, first: f64, second: f64, third: f64) {
    out.push_str(&first.to_string());
    out.push(',');
    out.push_str(&second.to_string());
    out.push(',');
    out.push_str(&third.to_string());
}

fn push_axis2_from_matrix(emitter: &mut impl StepEmit, name: &str, m: &[f64; 16]) -> Ref {
    let origin = emitter.emit_entity("CARTESIAN_POINT", |out| {
        out.push_str("'origin',(");
        push_triple(out, m[3], m[7], m[11]);
        out.push(')');
    });
    let z = emitter.emit_entity("DIRECTION", |out| {
        out.push_str("'axis',(");
        push_triple(out, m[2], m[6], m[10]);
        out.push(')');
    });
    let x = emitter.emit_entity("DIRECTION", |out| {
        out.push_str("'ref_direction',(");
        push_triple(out, m[0], m[4], m[8]);
        out.push(')');
    });
    emitter.emit_entity("AXIS2_PLACEMENT_3D", |out| {
        out.push_str(&string(name));
        out.push(',');
        push_ref(out, origin);
        out.push(',');
        push_ref(out, z);
        out.push(',');
        push_ref(out, x);
    })
}

const IDENTITY: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

/// Whether an `AXIS2_PLACEMENT_3D` states the placement.
fn is_rigid(m: &[f64; 16]) -> bool {
    Transform::affine([
        [m[0], m[1], m[2], m[3]],
        [m[4], m[5], m[6], m[7]],
        [m[8], m[9], m[10], m[11]],
    ])
    .is_some_and(|transform| transform.is_proper_rigid())
}

fn push_refs_bare(out: &mut String, refs: &[Ref]) {
    for (index, reference) in refs.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_ref(out, *reference);
    }
}

fn push_definition_shape(emitter: &mut impl StepEmit, definition: Ref) -> Ref {
    emitter.emit_entity("PRODUCT_DEFINITION_SHAPE", |out| {
        out.push_str("'','',");
        push_ref(out, definition);
    })
}

/// The shape representation of a product view that places occurrences or is
/// placed: its own origin, then the target of each occurrence that it owns.
struct ViewShape {
    definition: Ref,
    items: Vec<Ref>,
}

impl ViewShape {
    fn of<'s, 'r>(
        shapes: &'s mut BTreeMap<&'r str, Self>,
        view_key: &'r str,
        definition: Ref,
        emitter: &mut impl StepEmit,
    ) -> &'s mut Self {
        shapes.entry(view_key).or_insert_with(|| Self {
            definition,
            items: vec![push_axis2_from_matrix(emitter, "origin", &IDENTITY)],
        })
    }

    fn emit(self, emitter: &mut impl StepEmit, length: Ref, angle: Ref) -> Ref {
        let context = emitter.emit_with("GEOMETRIC_REPRESENTATION_CONTEXT", |out| {
            out.push_str("( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((");
            push_refs_bare(out, &[length, angle]);
            out.push_str(")) REPRESENTATION_CONTEXT('','3D') )");
        });
        let representation = emitter.emit_entity("SHAPE_REPRESENTATION", |out| {
            out.push_str("'',");
            push_refs(out, &self.items);
            out.push(',');
            push_ref(out, context);
        });
        let shape = push_definition_shape(emitter, self.definition);
        emitter.emit_entity("SHAPE_DEFINITION_REPRESENTATION", |out| {
            push_refs_bare(out, &[shape, representation]);
        });
        representation
    }
}

/// Emits configuration-control records as fresh deterministic Part 21 entities.
pub(crate) fn emit_records(
    emitter: &mut impl StepEmit,
    records: &[StepConfigurationControlRecord],
    schema: StepSchema,
) {
    if records.is_empty() {
        return;
    }

    let app_ctx = emitter.emit_entity("APPLICATION_CONTEXT", |out| {
        let (proto, _, _) = schema.application_protocol();
        out.push_str(&string(proto));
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
    let mm_unit = emitter.emit_with("LENGTH_UNIT", |out| {
        out.push_str("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )");
    });
    let rad_unit = emitter.emit_with("PLANE_ANGLE_UNIT", |out| {
        out.push_str("( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )");
    });

    for record in records {
        let mut prod_refs: BTreeMap<String, Ref> = BTreeMap::new();
        for prod in &record.products {
            let pref = emitter.emit_entity("PRODUCT", |out| {
                out.push_str(&string(&prod.product_id));
                out.push(',');
                out.push_str(&string(&prod.name));
                out.push(',');
                out.push_str(&string(&prod.description));
                out.push_str(",(");
                push_ref(out, prod_ctx);
                out.push(')');
            });
            prod_refs.insert(prod.product_id.clone(), pref);
        }

        let mut form_refs: BTreeMap<String, Ref> = BTreeMap::new();
        for ver in &record.versions {
            let pref = prod_refs.get(&ver.product_id).copied().unwrap_or_else(|| {
                let r = emitter.emit_entity("PRODUCT", |out| {
                    out.push_str(&string(&ver.product_id));
                    out.push(',');
                    out.push_str(&string(&ver.product_id));
                    out.push_str(",'',(");
                    push_ref(out, prod_ctx);
                    out.push(')');
                });
                prod_refs.insert(ver.product_id.clone(), r);
                r
            });
            let desc = if let Some(status) = &ver.release_status {
                format!("release_status={status}")
            } else {
                ver.description.clone()
            };
            let fref = emitter.emit_entity("PRODUCT_DEFINITION_FORMATION", |out| {
                out.push_str(&string(&ver.revision_id));
                out.push(',');
                out.push_str(&string(&desc));
                out.push(',');
                push_ref(out, pref);
            });
            form_refs.insert(ver.formation_key.clone(), fref);
        }

        // Emit explicit derivation relationships between product formations.
        for ver in &record.versions {
            if let Some(src_rev) = &ver.derived_from_revision {
                let src_key = format!("{}@{src_rev}", ver.product_id);
                if let (Some(&src_ref), Some(&dst_ref)) =
                    (form_refs.get(&src_key), form_refs.get(&ver.formation_key))
                {
                    emitter.emit_entity("PRODUCT_DEFINITION_FORMATION_RELATIONSHIP", |out| {
                        out.push_str(&string(&format!("derive_{src_rev}_to_{}", ver.revision_id)));
                        out.push_str(",'derived','',");
                        push_ref(out, src_ref);
                        out.push(',');
                        push_ref(out, dst_ref);
                    });
                }
            }
        }

        let mut view_refs: BTreeMap<String, Ref> = BTreeMap::new();
        for view in &record.views {
            let Some(&fref) = form_refs.get(&view.formation_key) else {
                continue;
            };
            let vref = emitter.emit_entity("PRODUCT_DEFINITION", |out| {
                out.push_str(&string(&view.view_key));
                out.push(',');
                out.push_str(&string(&view.description));
                out.push(',');
                push_ref(out, fref);
                out.push(',');
                push_ref(out, pd_ctx);
            });
            view_refs.insert(view.view_key.clone(), vref);
        }

        let mut ci_refs: BTreeMap<String, Ref> = BTreeMap::new();
        if schema.supports_applied_configuration_assignments() {
            for ci in &record.configuration_items {
                let concept_ref = ci
                    .product_id
                    .as_deref()
                    .and_then(|pid| prod_refs.get(pid).copied());
                let cref = emitter.emit_entity("CONFIGURATION_ITEM", |out| {
                    out.push_str(&string(&ci.item_id));
                    out.push(',');
                    out.push_str(&string(&ci.name));
                    out.push_str(",'',");
                    if let Some(r) = concept_ref {
                        push_ref(out, r);
                    } else {
                        out.push('$');
                    }
                    out.push(',');
                    out.push_str(&string(&ci.purpose));
                });
                ci_refs.insert(ci.item_id.clone(), cref);
            }
            for cd in &record.configuration_designs {
                if let (Some(&cref), Some(&fref)) = (
                    ci_refs.get(&cd.config_item_id),
                    form_refs.get(&cd.formation_key),
                ) {
                    emitter.emit_entity("CONFIGURATION_DESIGN", |out| {
                        push_ref(out, cref);
                        out.push(',');
                        push_ref(out, fref);
                    });
                }
            }
            let eff_role = emitter.emit_entity("EFFECTIVITY_CONTEXT_ROLE", |out| {
                out.push_str("'serial applicability',''");
            });
            for eff in &record.effectivities {
                let start_s = eff
                    .start_serial
                    .map_or_else(|| "*".to_owned(), |v| v.to_string());
                let end_s = eff
                    .end_serial
                    .map_or_else(|| "*".to_owned(), |v| v.to_string());
                let eref = emitter.emit_entity("SERIAL_NUMBERED_EFFECTIVITY", |out| {
                    out.push_str(&string(&eff.effectivity_id));
                    out.push(',');
                    out.push_str(&string(&start_s));
                    out.push(',');
                    out.push_str(&string(&end_s));
                });
                let targets: Vec<Ref> = eff
                    .resolved_formation_key
                    .as_deref()
                    .and_then(|fk| form_refs.get(fk).copied())
                    .into_iter()
                    .collect();
                if !targets.is_empty() && !eff.is_missing_target {
                    emitter.emit_entity("APPLIED_EFFECTIVITY_ASSIGNMENT", |out| {
                        push_ref(out, eref);
                        out.push(',');
                        push_ref(out, eff_role);
                        out.push(',');
                        push_refs(out, &targets);
                    });
                }
            }
        }

        let mut occ_refs: BTreeMap<String, Ref> = BTreeMap::new();
        let mut shapes: BTreeMap<&str, ViewShape> = BTreeMap::new();
        let mut placed = Vec::new();
        for occ in &record.occurrences {
            let (Some(&parent_ref), Some(&child_ref)) = (
                view_refs.get(&occ.parent_view_key),
                view_refs.get(&occ.related_view_key),
            ) else {
                continue;
            };
            let desc = occ
                .physical_item_id
                .as_deref()
                .map_or_else(String::new, |p| format!("physical_item={p}"));
            let nauo_ref = emitter.emit_entity("NEXT_ASSEMBLY_USAGE_OCCURRENCE", |out| {
                out.push_str(&string(&occ.occurrence_id));
                out.push(',');
                out.push_str(&string(&occ.name));
                out.push(',');
                out.push_str(&string(&desc));
                out.push(',');
                push_ref(out, parent_ref);
                out.push(',');
                push_ref(out, child_ref);
                out.push(',');
                match &occ.reference_designator {
                    Some(rd) => out.push_str(&string(rd)),
                    None => out.push('$'),
                }
            });
            occ_refs.insert(occ.occurrence_id.clone(), nauo_ref);

            if let Some(placement) = occ.transform.filter(is_rigid) {
                let target = push_axis2_from_matrix(emitter, &occ.occurrence_id, &placement);
                ViewShape::of(&mut shapes, &occ.parent_view_key, parent_ref, emitter)
                    .items
                    .push(target);
                let origin =
                    ViewShape::of(&mut shapes, &occ.related_view_key, child_ref, emitter).items[0];
                placed.push((occ, nauo_ref, origin, target));
            }
        }
        let representations: BTreeMap<&str, Ref> = shapes
            .into_iter()
            .map(|(view, shape)| (view, shape.emit(emitter, mm_unit, rad_unit)))
            .collect();
        for (occ, nauo_ref, origin, target) in placed {
            let idt = emitter.emit_entity("ITEM_DEFINED_TRANSFORMATION", |out| {
                out.push_str(&string(&occ.occurrence_id));
                out.push_str(",'',");
                push_refs_bare(out, &[origin, target]);
            });
            let pds = push_definition_shape(emitter, nauo_ref);
            let relation =
                emitter.emit_with("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION", |out| {
                    out.push_str("( REPRESENTATION_RELATIONSHIP(");
                    out.push_str(&string(&occ.occurrence_id));
                    out.push_str(",'',");
                    push_refs_bare(
                        out,
                        &[
                            representations[occ.related_view_key.as_str()],
                            representations[occ.parent_view_key.as_str()],
                        ],
                    );
                    out.push_str(") REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(");
                    push_ref(out, idt);
                    out.push_str(") SHAPE_REPRESENTATION_RELATIONSHIP() )");
                });
            emitter.emit_entity("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION", |out| {
                push_refs_bare(out, &[relation, pds]);
            });
        }

        for tol in &record.bore_tolerances {
            let mref = emitter.emit_entity("LENGTH_MEASURE_WITH_UNIT", |out| {
                out.push_str("LENGTH_MEASURE(");
                out.push_str(&tol.value_mm.to_string());
                out.push_str("),");
                push_ref(out, mm_unit);
            });
            let desc = format!(
                "feature={};formation={};rev={}",
                tol.feature_name, tol.formation_key, tol.revision_id
            );
            emitter.emit_entity("POSITION_TOLERANCE", |out| {
                out.push_str(&string(&tol.tolerance_id));
                out.push(',');
                out.push_str(&string(&desc));
                out.push(',');
                push_ref(out, mref);
                out.push(',');
                match form_refs.get(&tol.formation_key).copied() {
                    Some(fref) => push_ref(out, fref),
                    None => out.push('$'),
                }
            });
        }

        let doc_type = emitter.emit_entity("DOCUMENT_TYPE", |out| {
            out.push_str("'drawing'");
        });
        for doc in &record.documents {
            let mut desc_parts = Vec::new();
            if doc.is_released {
                desc_parts.push("status=released".to_owned());
            }
            if let Some(rev) = &doc.revision {
                desc_parts.push(format!("rev={rev}"));
            }
            let dref = emitter.emit_entity("DOCUMENT", |out| {
                out.push_str(&string(&doc.doc_id));
                out.push(',');
                out.push_str(&string(&doc.name));
                out.push(',');
                out.push_str(&string(&desc_parts.join(";")));
                out.push(',');
                push_ref(out, doc_type);
            });
            let targets: Vec<Ref> = doc
                .bound_formation_keys
                .iter()
                .filter_map(|fk| form_refs.get(fk).copied())
                .chain(
                    doc.bound_view_keys
                        .iter()
                        .filter_map(|vk| view_refs.get(vk).copied()),
                )
                .collect();
            if !targets.is_empty() && schema.supports_applied_configuration_assignments() {
                let role = emitter.emit_entity("OBJECT_ROLE", |out| {
                    out.push_str("'mandatory',''");
                });
                emitter.emit_entity("APPLIED_DOCUMENT_REFERENCE", |out| {
                    push_ref(out, dref);
                    out.push(',');
                    push_ref(out, role);
                    out.push(',');
                    push_refs(out, &targets);
                });
            }
        }

        let mut method_refs: BTreeMap<String, Ref> = BTreeMap::new();
        let mut action_refs: BTreeMap<String, Ref> = BTreeMap::new();
        let action_role = emitter.emit_entity("ACTION_ROLE", |out| {
            out.push_str("'inspection',''");
        });
        for insp in &record.inspections {
            let mref = match insp.method_id.as_deref() {
                Some(mid) => *method_refs.entry(mid.to_owned()).or_insert_with(|| {
                    emitter.emit_entity("ACTION_METHOD", |out| {
                        out.push_str(&string(mid));
                        out.push_str(",'','',''");
                    })
                }),
                None => emitter.emit_entity("ACTION_METHOD", |out| {
                    out.push_str("'unspecified','','',''");
                }),
            };
            let aref = emitter.emit_entity("EXECUTED_ACTION", |out| {
                out.push_str(&string(&insp.inspection_id));
                out.push(',');
                out.push_str(&string(&format!("result={}", insp.result_summary)));
                out.push(',');
                push_ref(out, mref);
            });
            action_refs.insert(insp.inspection_id.clone(), aref);
            let targets: Vec<Ref> = insp
                .formation_key
                .as_deref()
                .and_then(|fk| form_refs.get(fk).copied())
                .into_iter()
                .chain(
                    insp.occurrence_id
                        .as_deref()
                        .and_then(|oid| occ_refs.get(oid).copied()),
                )
                .collect();
            if !targets.is_empty() && schema.supports_applied_configuration_assignments() {
                emitter.emit_entity("APPLIED_ACTION_ASSIGNMENT", |out| {
                    push_ref(out, aref);
                    out.push(',');
                    push_ref(out, action_role);
                    out.push(',');
                    push_refs(out, &targets);
                });
            }
        }

        let mut person_refs: BTreeMap<String, Ref> = BTreeMap::new();
        let default_org = emitter.emit_entity("ORGANIZATION", |out| {
            out.push_str("'org','Default Org',''");
        });
        for person in &record.people {
            let pref = emitter.emit_entity("PERSON", |out| {
                out.push_str(&string(&person.person_id));
                out.push(',');
                out.push_str(&string(&person.display_label));
                out.push_str(",'',$,$,$");
            });
            person_refs.insert(person.person_id.clone(), pref);
        }

        if schema.supports_applied_configuration_assignments() {
            for cls in &record.security_classifications {
                let lvl = emitter.emit_entity("SECURITY_CLASSIFICATION_LEVEL", |out| {
                    out.push_str(&string(&cls.level));
                });
                let purpose = if let Some(lost) = &cls.lost_scope_note {
                    format!("{};lost_scope={lost}", cls.purpose)
                } else {
                    cls.purpose.clone()
                };
                let sc_ref = emitter.emit_entity("SECURITY_CLASSIFICATION", |out| {
                    out.push_str(&string(&cls.classification_id));
                    out.push(',');
                    out.push_str(&string(&purpose));
                    out.push(',');
                    push_ref(out, lvl);
                });
                let targets: Vec<Ref> = cls
                    .target_ids
                    .iter()
                    .filter_map(|tid| match cls.scope_kind {
                        StepClassificationScope::Occurrence => occ_refs.get(tid).copied(),
                        StepClassificationScope::Product => prod_refs.get(tid).copied(),
                        StepClassificationScope::Formation => form_refs.get(tid).copied(),
                        StepClassificationScope::View => view_refs.get(tid).copied(),
                        _ => occ_refs
                            .get(tid)
                            .or_else(|| prod_refs.get(tid))
                            .or_else(|| form_refs.get(tid))
                            .copied(),
                    })
                    .collect();
                if !targets.is_empty() {
                    emitter.emit_entity("APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT", |out| {
                        push_ref(out, sc_ref);
                        out.push(',');
                        push_refs(out, &targets);
                    });
                }
                if let Some(role_name) = &cls.responsible_role {
                    let role = emitter.emit_entity("PERSON_AND_ORGANIZATION_ROLE", |out| {
                        out.push_str(&string(role_name));
                    });
                    let pref = cls
                        .responsible_actor_id
                        .as_deref()
                        .and_then(|aid| person_refs.get(aid).copied())
                        .unwrap_or_else(|| {
                            emitter.emit_entity("PERSON", |out| {
                                out.push_str("'unassigned','Unassigned','',$,$,$");
                            })
                        });
                    let pao = emitter.emit_entity("PERSON_AND_ORGANIZATION", |out| {
                        push_ref(out, pref);
                        out.push(',');
                        push_ref(out, default_org);
                    });
                    emitter.emit_entity("APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT", |out| {
                        push_ref(out, pao);
                        out.push(',');
                        push_ref(out, role);
                        out.push_str(",(");
                        push_ref(out, sc_ref);
                        out.push(')');
                    });
                }
            }
        }

        // Interface connectors & links (preserved as typed records when emitting AP242).
        let mut conn_refs: BTreeMap<String, Ref> = BTreeMap::new();
        for conn in &record.interface_connectors {
            let mut parts = vec![
                format!("version={}", connector_version_label(conn.version_kind)),
                format!("product={}", conn.product_id),
            ];
            if let Some(fk) = &conn.formation_key {
                parts.push(format!("formation={fk}"));
            }
            if let Some(oid) = &conn.occurrence_id {
                parts.push(format!("occurrence={oid}"));
            }
            if let Some([pos_0, pos_1, pos_2]) = conn.position {
                parts.push(format!("pos={pos_0},{pos_1},{pos_2}"));
            }
            let cref = emitter.emit_entity("INTERFACE_CONNECTOR_DESIGN", |out| {
                out.push_str(&string(&conn.connector_id));
                out.push(',');
                out.push_str(&string(&conn.label));
                out.push(',');
                out.push_str(&string(&parts.join(";")));
                out.push(',');
                match prod_refs.get(&conn.product_id).copied() {
                    Some(pr) => push_ref(out, pr),
                    None => out.push('$'),
                }
            });
            conn_refs.insert(conn.connector_id.clone(), cref);
        }
        for link in &record.interface_links {
            let (Some(&src), Some(&dst)) = (
                conn_refs.get(&link.source_connector_id),
                conn_refs.get(&link.target_connector_id),
            ) else {
                continue;
            };
            match link.relation_kind {
                StepConnectorLinkKind::DesignToPlanned => {
                    emitter.emit_entity("INTERFACE_CONNECTOR_DESIGN_TO_PLANNED", |out| {
                        out.push_str(&string(&link.link_id));
                        out.push_str(",'design_to_planned','',");
                        push_ref(out, src);
                        out.push(',');
                        push_ref(out, dst);
                    });
                }
                StepConnectorLinkKind::DesignToRealized => {
                    emitter.emit_entity("INTERFACE_CONNECTOR_DESIGN_TO_REALIZED", |out| {
                        out.push_str(&string(&link.link_id));
                        out.push_str(",'design_to_realized','',");
                        push_ref(out, src);
                        out.push(',');
                        push_ref(out, dst);
                    });
                }
                StepConnectorLinkKind::PlannedToRealized => {
                    emitter.emit_entity("PRODUCT_DEFINITION_FORMATION_RELATIONSHIP", |out| {
                        out.push_str(&string(&link.link_id));
                        out.push_str(",'planned_to_realized','',");
                        push_ref(out, src);
                        out.push(',');
                        push_ref(out, dst);
                    });
                }
            }
        }

        // Scoped approvals preserving exact action target, role, decision, actor, and date.
        if schema.supports_applied_configuration_assignments() {
            for appr in &record.approvals {
                let target_ref = match appr.target_kind {
                    StepApprovalTargetKind::ExecutedAction => {
                        action_refs.get(&appr.target_id).copied()
                    }
                    StepApprovalTargetKind::ActionMethod => {
                        method_refs.get(&appr.target_id).copied()
                    }
                    StepApprovalTargetKind::Formation => form_refs.get(&appr.target_id).copied(),
                    StepApprovalTargetKind::View => view_refs.get(&appr.target_id).copied(),
                    _ => None,
                };
                let Some(tref) = target_ref else {
                    continue;
                };
                let status = emitter.emit_entity("APPROVAL_STATUS", |out| {
                    out.push_str(&string(&appr.status));
                });
                let app_ref = emitter.emit_entity("APPROVAL", |out| {
                    push_ref(out, status);
                    out.push(',');
                    out.push_str(&string(&appr.decision));
                });
                let arole = emitter.emit_entity("APPROVAL_ROLE", |out| {
                    out.push_str(&string(&appr.role));
                });
                if let Some(actor_id) = &appr.actor_id {
                    let pref = person_refs.get(actor_id).copied().unwrap_or_else(|| {
                        emitter.emit_entity("PERSON", |out| {
                            out.push_str(&string(actor_id));
                            out.push(',');
                            out.push_str(&string(actor_id));
                            out.push_str(",'',$,$,$");
                        })
                    });
                    let pao = emitter.emit_entity("PERSON_AND_ORGANIZATION", |out| {
                        push_ref(out, pref);
                        out.push(',');
                        push_ref(out, default_org);
                    });
                    emitter.emit_entity("APPROVAL_PERSON_ORGANIZATION", |out| {
                        push_ref(out, pao);
                        out.push(',');
                        push_ref(out, app_ref);
                        out.push(',');
                        push_ref(out, arole);
                    });
                }
                if let Some(date) = &appr.date {
                    let parts: Vec<i64> = date.split('-').filter_map(|p| p.parse().ok()).collect();
                    if parts.len() == 3 {
                        let cal = emitter.emit_entity("CALENDAR_DATE", |out| {
                            out.push_str(&parts[0].to_string());
                            out.push(',');
                            out.push_str(&parts[2].to_string());
                            out.push(',');
                            out.push_str(&parts[1].to_string());
                        });
                        emitter.emit_entity("APPROVAL_DATE_TIME", |out| {
                            push_ref(out, cal);
                            out.push(',');
                            push_ref(out, app_ref);
                        });
                    }
                }
                emitter.emit_entity("APPLIED_APPROVAL_ASSIGNMENT", |out| {
                    push_ref(out, app_ref);
                    out.push_str(",(");
                    push_ref(out, tref);
                    out.push(')');
                });
            }
        }

        // Preserve qualification links distinctly from signer roles.
        for qual in &record.qualification_assignments {
            let Some(&pref) = person_refs.get(&qual.person_id) else {
                continue;
            };
            let qt = emitter.emit_entity("QUALIFICATION_TYPE", |out| {
                out.push_str(&string(&qual.qualification_type));
            });
            let qr = emitter.emit_entity("QUALIFICATION_TYPE_ROLE", |out| {
                out.push_str(&string(&qual.qualification_role));
                out.push_str(",''");
            });
            emitter.emit_entity("APPLIED_QUALIFICATION_TYPE_ASSIGNMENT", |out| {
                push_ref(out, qt);
                out.push(',');
                push_ref(out, qr);
                out.push_str(",(");
                push_ref(out, pref);
                out.push(')');
            });
        }

        // Preserve delivery package manifests as inert metadata (never re-signs).
        for pkg in &record.delivery_packages {
            let mut meta = format!("id={};rev={}", pkg.package_id, pkg.revision_id);
            if let Some(origin) = &pkg.origin_package_id {
                meta.push_str(";origin=");
                meta.push_str(origin);
            }
            emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                out.push_str("'config.package',");
                out.push_str(&string(&meta));
            });
            for member in &pkg.members {
                let mut mmeta = format!(
                    "pkg={};name={};sha256={};size={};original={};status={}",
                    pkg.package_id,
                    member.name,
                    member.expected_sha256,
                    member.size_bytes,
                    member.is_original_reference,
                    member_status_label(member.status),
                );
                if let Some(actual) = &member.actual_sha256 {
                    mmeta.push_str(";actual_sha256=");
                    mmeta.push_str(actual);
                }
                emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
                    out.push_str("'config.package_member',");
                    out.push_str(&string(&mmeta));
                });
            }
        }

        // Preserve risk consequences with exact scope and pending disposition.
        for risk in &record.risk_assessments {
            let mut meta = format!(
                "id={};level={};evidence={};scope={};target={};disposition={}",
                risk.risk_id,
                risk.level,
                risk.evidence,
                risk_scope_label(risk.scope_kind),
                risk.target_id,
                risk_disposition_label(risk.disposition),
            );
            if let Some(owner) = &risk.owner_id {
                meta.push_str(";owner=");
                meta.push_str(owner);
            }
            if let Some(derived) = &risk.derived_from {
                meta.push_str(";derived_from=");
                meta.push_str(derived);
            }
            emitter.emit_entity("RISK_CONSEQUENCE", |out| {
                out.push_str(&string(&risk.label));
                out.push(',');
                out.push_str(&string(&meta));
                out.push_str(",$");
            });
        }
    }
}
