// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 exporter and target-schema loss planning for AP242 assembly
//! constraints, kinematic links, joint frames, limits, poses, motion
//! trajectories, and Domain Model XML actuation records (`#5568`).

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::StepSchema;
use crate::kinematics::{
    validate_kinematics, StepJointKind, StepKinematicsRecord, StepMatingConstraintKind,
};
use crate::loss::StepLossCode;
use crate::writer::{push_ref, push_refs, string, Ref, StepEmit};

const META_PREFIX: &str = "cadmpeg.kinematics.v1:";

fn escape_field(raw: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'%' | b';' | b'=' | b'\'' | b'\n' | b'\r' => {
                out.push('%');
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 0x0f)]));
            }
            _ => out.push(char::from(byte)),
        }
    }
    out
}

fn fmt_mat4(m: &[f64; 16]) -> String {
    m.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn fmt_vec3(v: &[f64; 3]) -> String {
    format!("{},{},{}", v[0], v[1], v[2])
}

/// Loads kinematics records from `native.step.kinematics`.
pub(crate) fn load_records(namespace: Option<&NativeNamespace>) -> Vec<StepKinematicsRecord> {
    let Some(arena) = namespace.and_then(|ns| ns.arenas().get(crate::native::KINEMATICS_ARENA))
    else {
        return Vec::new();
    };
    arena
        .iter()
        .filter_map(|record| {
            cadmpeg_core::serde_erase::json::to_value(record)
                .ok()
                .and_then(|value| {
                    cadmpeg_core::serde_erase::json::from_value::<StepKinematicsRecord>(value).ok()
                })
        })
        .collect()
}

/// Collects human-readable names of every unrepresentable link when targeting a schema
/// lacking AP242 kinematics and assembly constraints.
fn unrepresentable_links(record: &StepKinematicsRecord) -> Vec<String> {
    let mut names = Vec::new();
    for j in &record.joints {
        names.push(format!("joint:{}({})", j.joint_id, j.kind.label()));
    }
    for lp in &record.loops {
        names.push(format!("loop:{}", lp.loop_id));
    }
    for c in &record.constraints {
        names.push(format!(
            "constraint:{}({})",
            c.constraint_id,
            c.kind.label()
        ));
    }
    for p in &record.poses {
        names.push(format!("pose:{}", p.pose_id));
    }
    for m in &record.motions {
        names.push(format!("motion:{}", m.motion_id));
    }
    for a in &record.xml_actuations {
        names.push(format!(
            "actuation:{}({}:{})",
            a.uid,
            a.kind.token(a.axis),
            a.direction.label()
        ));
    }
    names
}

/// Evaluates export losses and target-schema gaps before writing.
/// When `refuse_lossy` is `true`, returns `Err` naming every unrepresentable
/// link, coupling, actuation, or diagnostic.
pub(crate) fn plan_losses(
    records: &[StepKinematicsRecord],
    schema: StepSchema,
    refuse_lossy: bool,
) -> Result<Vec<LossNote>, CodecError> {
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let mut losses = Vec::new();
    let mut refusal_reasons = Vec::new();

    for record in records {
        if !schema.supports_kinematics() {
            let missing = unrepresentable_links(record);
            let msg = format!(
                "kinematics '{}' cannot be represented losslessly in {}; unrepresentable links: {}",
                record.scope,
                schema.id(),
                missing.join(", ")
            );
            losses.push(StepLossCode::KinematicsSchemaUnavailable.note(msg.clone()));
            refusal_reasons.push(msg);
        }

        for diag in validate_kinematics(record) {
            let code = match diag.code.as_str() {
                "kinematics.missing-endpoint" => StepLossCode::KinematicsMissingEndpoint,
                "kinematics.unknown-unit" => StepLossCode::KinematicsUnknownUnit,
                "kinematics.unsupported-coupling" => StepLossCode::KinematicsUnsupportedCoupling,
                "kinematics.unsupported-actuation" => StepLossCode::KinematicsUnsupportedActuation,
                "kinematics.actuation-semantic-mismatch" => {
                    StepLossCode::KinematicsActuationSemanticMismatch
                }
                "kinematics.motion-unrepresentable" => {
                    StepLossCode::KinematicsMotionUnrepresentable
                }
                "kinematics.loop-unresolved" => StepLossCode::KinematicsLoopUnresolved,
                "kinematics.constraint-incomplete" => StepLossCode::KinematicsConstraintIncomplete,
                "kinematics.schema-mismatch" => StepLossCode::KinematicsSchemaMismatch,
                _ => continue,
            };
            losses.push(code.note(diag.message.clone()));
            refusal_reasons.push(diag.message);
        }
    }

    if refuse_lossy && !refusal_reasons.is_empty() {
        return Err(CodecError::InvalidInput(format!(
            "refusing lossy export of kinematics to {}: {}",
            schema.id(),
            refusal_reasons.join("; ")
        )));
    }
    Ok(losses)
}

fn fmt_real(value: f64) -> String {
    let text = value.to_string();
    if text.contains('.') || text.contains('e') || text.contains('E') {
        text
    } else {
        format!("{text}.0")
    }
}

fn push_triple(out: &mut String, x: f64, y: f64, z: f64) {
    out.push_str(&fmt_real(x));
    out.push(',');
    out.push_str(&fmt_real(y));
    out.push(',');
    out.push_str(&fmt_real(z));
}

fn emit_axis2(emitter: &mut impl StepEmit, name: &str, m: &[f64; 16]) -> Ref {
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

fn joint_pair_entity(kind: &StepJointKind) -> &'static str {
    match kind {
        StepJointKind::Revolute => "REVOLUTE_PAIR",
        StepJointKind::Prismatic => "PRISMATIC_PAIR",
        StepJointKind::Cylindrical => "CYLINDRICAL_PAIR",
        StepJointKind::Spherical => "SPHERICAL_PAIR",
        StepJointKind::Planar => "PLANAR_PAIR",
        StepJointKind::Universal => "UNIVERSAL_PAIR",
        StepJointKind::Screw => "SCREW_PAIR",
        StepJointKind::Gear => "GEAR_PAIR",
        StepJointKind::RackAndPinion => "RACK_AND_PINION_PAIR",
        StepJointKind::Coupled => "LOW_ORDER_KINEMATIC_PAIR_WITH_MOTION_COUPLING",
        StepJointKind::Rigid => "FULLY_CONSTRAINED_PAIR",
        StepJointKind::Contact => "HIGH_ORDER_KINEMATIC_PAIR",
        StepJointKind::Unsupported(_) => "KINEMATIC_PAIR",
    }
}

fn constraint_entity(kind: &StepMatingConstraintKind) -> &'static str {
    match kind {
        StepMatingConstraintKind::Coincident => "INCIDENCE_ASSEMBLY_CONSTRAINT",
        StepMatingConstraintKind::Concentric => "COAXIAL_ASSEMBLY_CONSTRAINT",
        StepMatingConstraintKind::Parallel => "PARALLEL_ASSEMBLY_CONSTRAINT",
        StepMatingConstraintKind::Perpendicular => "PERPENDICULAR_ASSEMBLY_CONSTRAINT",
        StepMatingConstraintKind::Distance => "SURFACE_DISTANCE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
        StepMatingConstraintKind::Angle => "ANGLE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
        StepMatingConstraintKind::Contact => "ASSEMBLY_GEOMETRIC_CONSTRAINT",
        StepMatingConstraintKind::Fixed => "FIXED_CONSTITUENT_ASSEMBLY_CONSTRAINT",
        StepMatingConstraintKind::Other(_) => "ASSEMBLY_GEOMETRIC_CONSTRAINT",
    }
}

fn emit_meta(emitter: &mut impl StepEmit, kind: &str, fields: &[(&str, String)]) -> Ref {
    let mut text = String::from(META_PREFIX);
    text.push_str(kind);
    text.push(':');
    for (idx, (k, v)) in fields.iter().enumerate() {
        if idx > 0 {
            text.push(';');
        }
        text.push_str(k);
        text.push('=');
        text.push_str(&escape_field(v));
    }
    emitter.emit_entity("DESCRIPTIVE_REPRESENTATION_ITEM", |out| {
        out.push_str("'cadmpeg_kinematics',");
        out.push_str(&string(&text));
    })
}

/// Emits AP242 kinematic records as fresh deterministic Part 21 entities.
pub(crate) fn emit_records(
    emitter: &mut impl StepEmit,
    records: &[StepKinematicsRecord],
    schema: StepSchema,
) {
    if records.is_empty() || !schema.supports_kinematics() {
        return;
    }

    let mm_unit = emitter.emit_with("LENGTH_UNIT", |out| {
        out.push_str("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )");
    });
    let rad_unit = emitter.emit_with("PLANE_ANGLE_UNIT", |out| {
        out.push_str("( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )");
    });
    let kin_ctx = emitter.emit_with("GEOMETRIC_REPRESENTATION_CONTEXT", |out| {
        out.push_str("( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((");
        push_ref(out, mm_unit);
        out.push(',');
        push_ref(out, rad_unit);
        out.push_str(")) REPRESENTATION_CONTEXT('kinematics','3D') )");
    });

    for record in records {
        let mut meta_refs: Vec<Ref> = Vec::new();
        meta_refs.push(emit_meta(
            emitter,
            "scope",
            &[("scope", record.scope.clone())],
        ));

        for occ in &record.occurrences {
            meta_refs.push(emit_meta(
                emitter,
                "occ",
                &[
                    ("id", occ.occurrence_id.clone()),
                    ("prod", occ.product_id.clone().unwrap_or_default()),
                    ("label", occ.label.clone()),
                    (
                        "parent",
                        occ.parent_occurrence_id.clone().unwrap_or_default(),
                    ),
                    ("m", fmt_mat4(&occ.placement)),
                ],
            ));
            for marker in &occ.markers {
                meta_refs.push(emit_meta(
                    emitter,
                    "marker",
                    &[
                        ("occ", occ.occurrence_id.clone()),
                        ("name", marker.name.clone()),
                        ("p", fmt_vec3(&marker.local_position_mm)),
                        ("unit", marker.unit.label()),
                    ],
                ));
            }
        }

        let mut link_refs: BTreeMap<String, Ref> = BTreeMap::new();
        for link in &record.links {
            let lref = emitter.emit_entity("KINEMATIC_LINK", |out| {
                out.push_str(&string(&link.name));
            });
            link_refs.insert(link.link_id.clone(), lref);
            meta_refs.push(emit_meta(
                emitter,
                "link",
                &[
                    ("id", link.link_id.clone()),
                    ("name", link.name.clone()),
                    ("occ", link.occurrence_id.clone().unwrap_or_default()),
                    ("ground", if link.is_ground { "1" } else { "0" }.to_owned()),
                ],
            ));
        }

        let mut joint_refs: BTreeMap<String, Ref> = BTreeMap::new();
        for joint in &record.joints {
            let f1_ref = emit_axis2(
                emitter,
                &format!("{}_f1", joint.joint_id),
                &joint.pair_placement_in_first_link,
            );
            let f2_ref = emit_axis2(
                emitter,
                &format!("{}_f2", joint.joint_id),
                &joint.pair_placement_in_second_link,
            );
            emitter.emit_entity("ITEM_DEFINED_TRANSFORMATION", |out| {
                out.push_str(&string(&joint.name));
                out.push_str(",'',");
                push_ref(out, f1_ref);
                out.push(',');
                push_ref(out, f2_ref);
            });
            let first_lref = joint
                .first_link_id
                .as_deref()
                .and_then(|id| link_refs.get(id).copied());
            let second_lref = joint
                .second_link_id
                .as_deref()
                .and_then(|id| link_refs.get(id).copied());
            let jref = emitter.emit_entity("KINEMATIC_JOINT", |out| {
                out.push_str(&string(&joint.name));
                out.push(',');
                if let Some(r) = first_lref {
                    push_ref(out, r);
                } else {
                    out.push('$');
                }
                out.push(',');
                if let Some(r) = second_lref {
                    push_ref(out, r);
                } else {
                    out.push('$');
                }
            });
            joint_refs.insert(joint.joint_id.clone(), jref);

            let pair_entity = joint_pair_entity(&joint.kind);
            emitter.emit_with(pair_entity, |out| {
                out.push_str("( ITEM_DEFINED_TRANSFORMATION(");
                out.push_str(&string(&joint.name));
                out.push_str(",'',");
                push_ref(out, f1_ref);
                out.push(',');
                push_ref(out, f2_ref);
                out.push_str(") KINEMATIC_PAIR(");
                out.push_str(&string(&joint.name));
                out.push(',');
                push_ref(out, jref);
                out.push_str(") ");
                out.push_str(pair_entity);
                out.push('(');
                out.push_str(&string(&joint.name));
                if let Some(lim) = &joint.limits {
                    out.push(',');
                    match lim.lower {
                        Some(lo) => out.push_str(&fmt_real(lo)),
                        None => out.push('$'),
                    }
                    out.push(',');
                    match lim.upper {
                        Some(hi) => out.push_str(&fmt_real(hi)),
                        None => out.push('$'),
                    }
                }
                out.push_str(") )");
            });

            let mut fields = vec![
                ("id", joint.joint_id.clone()),
                ("name", joint.name.clone()),
                ("kind", joint.kind.label()),
                ("l1", joint.first_link_id.clone().unwrap_or_default()),
                ("l2", joint.second_link_id.clone().unwrap_or_default()),
                ("o1", joint.first_occurrence_id.clone().unwrap_or_default()),
                ("o2", joint.second_occurrence_id.clone().unwrap_or_default()),
                ("f1", fmt_mat4(&joint.pair_placement_in_first_link)),
                ("f2", fmt_mat4(&joint.pair_placement_in_second_link)),
                ("axis", fmt_vec3(&joint.axis)),
                ("sense", joint.positive_sense.to_string()),
                ("unit", joint.value_unit.label()),
                ("ref", joint.reference_value.to_string()),
            ];
            if let Some(lim) = &joint.limits {
                if let Some(lo) = lim.lower {
                    fields.push(("lo", lo.to_string()));
                }
                if let Some(hi) = lim.upper {
                    fields.push(("hi", hi.to_string()));
                }
                fields.push(("lim_unit", lim.unit.label()));
            }
            if let Some(coup) = &joint.coupling {
                fields.push(("coup_kind", coup.coupling_kind.clone()));
                if let Some(r) = coup.ratio {
                    fields.push(("coup_ratio", r.to_string()));
                }
                if let Some(p) = coup.pitch_mm {
                    fields.push(("coup_pitch", p.to_string()));
                }
                if !coup.coupled_joint_ids.is_empty() {
                    fields.push(("coup_joints", coup.coupled_joint_ids.join(",")));
                }
                fields.push(("coup_ok", if coup.supported { "1" } else { "0" }.to_owned()));
                if let Some(err) = &coup.restriction {
                    fields.push(("coup_err", err.clone()));
                }
            }
            if let Some(contact) = &joint.contact_geometry_ref {
                fields.push(("contact", contact.clone()));
            }
            if let Some(lp) = &joint.loop_id {
                fields.push(("loop", lp.clone()));
            }
            if !joint.actuation_uids.is_empty() {
                fields.push(("act_uids", joint.actuation_uids.join(",")));
            }
            meta_refs.push(emit_meta(emitter, "joint", &fields));
        }

        for lp in &record.loops {
            let ljoints: Vec<Ref> = lp
                .joint_ids
                .iter()
                .filter_map(|jid| joint_refs.get(jid).copied())
                .collect();
            emitter.emit_entity("KINEMATIC_LOOP", |out| {
                out.push_str(&string(&lp.name));
                out.push(',');
                push_refs(out, &ljoints);
            });
            meta_refs.push(emit_meta(
                emitter,
                "loop",
                &[
                    ("id", lp.loop_id.clone()),
                    ("name", lp.name.clone()),
                    ("joints", lp.joint_ids.join(",")),
                    ("closed", if lp.is_closed { "1" } else { "0" }.to_owned()),
                ],
            ));
        }

        for c in &record.constraints {
            let centity = constraint_entity(&c.kind);
            emitter.emit_entity(centity, |out| {
                out.push_str(&string(&c.name));
                out.push_str(",'',");
                match c.offset {
                    Some(v) => out.push_str(&v.to_string()),
                    None => out.push('$'),
                }
            });
            let mut fields = vec![
                ("id", c.constraint_id.clone()),
                ("name", c.name.clone()),
                ("kind", c.kind.label()),
                ("o1", c.first_occurrence_id.clone().unwrap_or_default()),
                ("g1", c.first_ref_geometry.clone()),
                ("o2", c.second_occurrence_id.clone().unwrap_or_default()),
                ("g2", c.second_ref_geometry.clone()),
            ];
            if let Some(v) = c.offset {
                fields.push(("offset", v.to_string()));
            }
            if let Some(u) = &c.unit {
                fields.push(("unit", u.label()));
            }
            if let Some(s) = c.positive_sense {
                fields.push(("sense", s.to_string()));
            }
            meta_refs.push(emit_meta(emitter, "constraint", &fields));
        }

        for pose in &record.poses {
            emitter.emit_entity("MECHANISM_STATE_REPRESENTATION", |out| {
                out.push_str(&string(&pose.name));
                out.push_str(",(),");
                push_ref(out, kin_ctx);
            });
            meta_refs.push(emit_meta(
                emitter,
                "pose",
                &[
                    ("id", pose.pose_id.clone()),
                    ("name", pose.name.clone()),
                    ("ref", if pose.is_reference { "1" } else { "0" }.to_owned()),
                ],
            ));
            for jv in &pose.joint_values {
                meta_refs.push(emit_meta(
                    emitter,
                    "pose_val",
                    &[
                        ("pose", pose.pose_id.clone()),
                        ("joint", jv.joint_id.clone()),
                        ("v", jv.value.to_string()),
                        ("unit", jv.unit.label()),
                    ],
                ));
            }
        }

        for motion in &record.motions {
            emitter.emit_entity("INTERPOLATED_CONFIGURATION_SEQUENCE", |out| {
                out.push_str(&string(&motion.name));
                out.push(',');
                out.push_str(&string(&motion.interpolation));
            });
            meta_refs.push(emit_meta(
                emitter,
                "motion",
                &[
                    ("id", motion.motion_id.clone()),
                    ("name", motion.name.clone()),
                    ("joint", motion.target_joint_id.clone().unwrap_or_default()),
                    ("link", motion.target_link_id.clone().unwrap_or_default()),
                    ("interp", motion.interpolation.clone()),
                ],
            ));
            for sample in &motion.samples {
                meta_refs.push(emit_meta(
                    emitter,
                    "motion_sample",
                    &[
                        ("motion", motion.motion_id.clone()),
                        ("t", sample.time_s.to_string()),
                        ("v", sample.value.to_string()),
                        ("unit", sample.unit.label()),
                    ],
                ));
            }
        }

        for act in &record.xml_actuations {
            meta_refs.push(emit_meta(
                emitter,
                "act",
                &[
                    ("uid", act.uid.clone()),
                    ("name", act.name.clone().unwrap_or_default()),
                    ("joint", act.owning_joint_id.clone().unwrap_or_default()),
                    ("occ", act.occurrence_id.clone().unwrap_or_default()),
                    ("axis", act.kind.token(act.axis).to_owned()),
                    ("dir", act.direction.label().to_owned()),
                    ("dm", act.schema_family.map_or("", |f| f.label()).to_owned()),
                ],
            ));
        }

        emitter.emit_entity("KINEMATIC_PROPERTY_MECHANISM_REPRESENTATION", |out| {
            out.push_str(&string(&record.scope));
            out.push(',');
            push_refs(out, &meta_refs);
            out.push(',');
            push_ref(out, kin_ctx);
        });
    }
}
