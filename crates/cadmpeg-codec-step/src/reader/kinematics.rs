// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 reader for AP242 assembly mating constraints, kinematic links,
//! joint frames, limits, named/sampled poses, time-indexed motion trajectories,
//! and Domain Model XML actuation metadata (`#5568`).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::StepSchema;
use crate::kinematics::{
    canonicalize_record, kinematics_identity, mat4_identity, validate_kinematics,
    StepActuationDirectionState, StepActuationKind, StepAssemblyConstraint, StepDomainModelFamily,
    StepJointCoupling, StepJointKind, StepJointLimits, StepJointPoseValue, StepJointUnit,
    StepKinematicJoint, StepKinematicLink, StepKinematicLoop, StepKinematicOccurrence,
    StepKinematicsRecord, StepMarkerPoint, StepMatingConstraintKind, StepMechanismPose,
    StepMotionSample, StepMotionTrajectory, StepXmlActuationRecord,
};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::{RecordExt, ValueExt};

pub(super) struct KinematicsDecodeOutput {
    pub(super) records: Vec<StepKinematicsRecord>,
    pub(super) claims: Claims,
    pub(super) losses: Vec<LossNote>,
}

const TRIGGER_ENTITIES: &[&str] = &[
    "KINEMATIC_STRUCTURE",
    "KINEMATIC_MECHANISM",
    "KINEMATIC_TOPOLOGY_STRUCTURE",
    "KINEMATIC_TOPOLOGY_TREE_STRUCTURE",
    "KINEMATIC_TOPOLOGY_NETWORK_STRUCTURE",
    "KINEMATIC_TOPOLOGY_DIRECTED_STRUCTURE",
    "KINEMATIC_LINK",
    "KINEMATIC_LINK_REPRESENTATION",
    "KINEMATIC_LINK_REPRESENTATION_ASSOCIATION",
    "CONTEXT_DEPENDENT_KINEMATIC_LINK_REPRESENTATION",
    "KINEMATIC_JOINT",
    "KINEMATIC_PAIR",
    "REVOLUTE_PAIR",
    "REVOLUTE_PAIR_WITH_RANGE",
    "REVOLUTE_PAIR_VALUE",
    "REVOLUTE_PAIR_RANGE",
    "PRISMATIC_PAIR",
    "PRISMATIC_PAIR_WITH_RANGE",
    "PRISMATIC_PAIR_VALUE",
    "PRISMATIC_PAIR_RANGE",
    "CYLINDRICAL_PAIR",
    "CYLINDRICAL_PAIR_WITH_RANGE",
    "CYLINDRICAL_PAIR_VALUE",
    "SPHERICAL_PAIR",
    "SPHERICAL_PAIR_WITH_RANGE",
    "SPHERICAL_PAIR_VALUE",
    "PLANAR_PAIR",
    "PLANAR_PAIR_WITH_RANGE",
    "PLANAR_PAIR_VALUE",
    "UNIVERSAL_PAIR",
    "UNIVERSAL_PAIR_WITH_RANGE",
    "UNIVERSAL_PAIR_VALUE",
    "SCREW_PAIR",
    "SCREW_PAIR_WITH_RANGE",
    "SCREW_PAIR_VALUE",
    "GEAR_PAIR",
    "GEAR_PAIR_WITH_RANGE",
    "GEAR_PAIR_VALUE",
    "RACK_AND_PINION_PAIR",
    "RACK_AND_PINION_PAIR_WITH_RANGE",
    "RACK_AND_PINION_PAIR_VALUE",
    "LOW_ORDER_KINEMATIC_PAIR",
    "LOW_ORDER_KINEMATIC_PAIR_WITH_RANGE",
    "LOW_ORDER_KINEMATIC_PAIR_WITH_MOTION_COUPLING",
    "LOW_ORDER_KINEMATIC_PAIR_VALUE",
    "HIGH_ORDER_KINEMATIC_PAIR",
    "ROLLING_SURFACE_PAIR",
    "POINT_ON_SURFACE_PAIR",
    "SURFACE_PAIR",
    "UNCONSTRAINED_PAIR",
    "FULLY_CONSTRAINED_PAIR",
    "RIGID_LINK_PAIR",
    "PAIR_VALUE",
    "PAIR_ACTUATOR",
    "ACTUATED_KINEMATIC_PAIR",
    "KINEMATIC_LOOP",
    "MECHANISM_STATE_REPRESENTATION",
    "KINEMATIC_PROPERTY_MECHANISM_REPRESENTATION",
    "KINEMATIC_PROPERTY_DEFINITION_REPRESENTATION",
    "LINK_MOTION_RELATIONSHIP",
    "LINK_MOTION_REPRESENTATION_ALONG_PATH",
    "INTERPOLATED_CONFIGURATION_SEQUENCE",
    "INTERPOLATED_CONFIGURATION_SEGMENT",
    "KINEMATIC_PATH",
    "KINEMATIC_CONTROL",
    "ASSEMBLY_GEOMETRIC_CONSTRAINT",
    "SURFACE_DISTANCE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
    "PARALLEL_ASSEMBLY_CONSTRAINT",
    "PARALLEL_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
    "PERPENDICULAR_ASSEMBLY_CONSTRAINT",
    "COAXIAL_ASSEMBLY_CONSTRAINT",
    "INCIDENCE_ASSEMBLY_CONSTRAINT",
    "ANGLE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
    "FIXED_CONSTITUENT_ASSEMBLY_CONSTRAINT",
];

const PAIR_ENTITIES: &[(&str, StepJointKind)] = &[
    ("REVOLUTE_PAIR", StepJointKind::Revolute),
    ("REVOLUTE_PAIR_WITH_RANGE", StepJointKind::Revolute),
    ("PRISMATIC_PAIR", StepJointKind::Prismatic),
    ("PRISMATIC_PAIR_WITH_RANGE", StepJointKind::Prismatic),
    ("CYLINDRICAL_PAIR", StepJointKind::Cylindrical),
    ("CYLINDRICAL_PAIR_WITH_RANGE", StepJointKind::Cylindrical),
    ("SPHERICAL_PAIR", StepJointKind::Spherical),
    ("SPHERICAL_PAIR_WITH_RANGE", StepJointKind::Spherical),
    ("PLANAR_PAIR", StepJointKind::Planar),
    ("PLANAR_PAIR_WITH_RANGE", StepJointKind::Planar),
    ("UNIVERSAL_PAIR", StepJointKind::Universal),
    ("UNIVERSAL_PAIR_WITH_RANGE", StepJointKind::Universal),
    ("SCREW_PAIR", StepJointKind::Screw),
    ("SCREW_PAIR_WITH_RANGE", StepJointKind::Screw),
    ("GEAR_PAIR", StepJointKind::Gear),
    ("GEAR_PAIR_WITH_RANGE", StepJointKind::Gear),
    ("RACK_AND_PINION_PAIR", StepJointKind::RackAndPinion),
    (
        "RACK_AND_PINION_PAIR_WITH_RANGE",
        StepJointKind::RackAndPinion,
    ),
    (
        "LOW_ORDER_KINEMATIC_PAIR_WITH_MOTION_COUPLING",
        StepJointKind::Coupled,
    ),
    ("HIGH_ORDER_KINEMATIC_PAIR", StepJointKind::Contact),
    ("ROLLING_SURFACE_PAIR", StepJointKind::Contact),
    ("POINT_ON_SURFACE_PAIR", StepJointKind::Contact),
    ("SURFACE_PAIR", StepJointKind::Contact),
    ("FULLY_CONSTRAINED_PAIR", StepJointKind::Rigid),
    ("RIGID_LINK_PAIR", StepJointKind::Rigid),
];

const CONSTRAINT_ENTITIES: &[(&str, StepMatingConstraintKind)] = &[
    (
        "SURFACE_DISTANCE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
        StepMatingConstraintKind::Distance,
    ),
    (
        "ANGLE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
        StepMatingConstraintKind::Angle,
    ),
    (
        "PARALLEL_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
        StepMatingConstraintKind::Parallel,
    ),
    (
        "PARALLEL_ASSEMBLY_CONSTRAINT",
        StepMatingConstraintKind::Parallel,
    ),
    (
        "PERPENDICULAR_ASSEMBLY_CONSTRAINT",
        StepMatingConstraintKind::Perpendicular,
    ),
    (
        "COAXIAL_ASSEMBLY_CONSTRAINT",
        StepMatingConstraintKind::Concentric,
    ),
    (
        "INCIDENCE_ASSEMBLY_CONSTRAINT",
        StepMatingConstraintKind::Coincident,
    ),
    (
        "FIXED_CONSTITUENT_ASSEMBLY_CONSTRAINT",
        StepMatingConstraintKind::Fixed,
    ),
    (
        "ASSEMBLY_GEOMETRIC_CONSTRAINT",
        StepMatingConstraintKind::Coincident,
    ),
];

const META_PREFIX: &str = "cadmpeg.kinematics.v1:";

fn decode_str(exchange: &Exchange, value: &Value) -> Option<String> {
    match value {
        Value::String(bytes) => exchange.decode_string(bytes).ok(),
        _ => None,
    }
}

fn partial_str(
    exchange: &Exchange,
    record: &RawRecord,
    entity: &str,
    index: usize,
) -> Option<String> {
    record
        .partial(entity)
        .and_then(|p| p.parameters.get(index))
        .and_then(|v| decode_str(exchange, v))
}

fn partial_ref(record: &RawRecord, entity: &str, index: usize) -> Option<u64> {
    record
        .partial(entity)
        .and_then(|p| p.parameters.get(index))
        .and_then(ValueExt::reference)
}

fn partial_refs(record: &RawRecord, entity: &str, index: usize) -> Vec<u64> {
    record
        .partial(entity)
        .and_then(|p| p.parameters.get(index))
        .and_then(ValueExt::list)
        .map(|items| items.iter().filter_map(ValueExt::reference).collect())
        .unwrap_or_default()
}

fn partial_num(record: &RawRecord, entity: &str, index: usize) -> Option<f64> {
    record
        .partial(entity)
        .and_then(|p| p.parameters.get(index))
        .and_then(ValueExt::typed_number)
}

fn has_any_partial(record: &RawRecord, entities: &[&str]) -> bool {
    record
        .partials
        .iter()
        .any(|p| entities.contains(&p.name.as_str()))
}

fn parse_triple(exchange: &Exchange, id: u64) -> Option<[f64; 3]> {
    let record = exchange.records().get(id)?;
    let partial = record
        .partial("CARTESIAN_POINT")
        .or_else(|| record.partial("DIRECTION"))?;
    let list = partial.parameters.get(1)?.list()?;
    let x = list.first()?.number()?;
    let y = list.get(1)?.number()?;
    let z = list.get(2)?.number()?;
    Some([x, y, z])
}

const AXIS_NORM_EPS: f64 = 1e-12;

fn normalize_vec3(v: [f64; 3]) -> [f64; 3] {
    let norm = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if norm > AXIS_NORM_EPS {
        [v[0] / norm, v[1] / norm, v[2] / norm]
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn parse_axis2_matrix(exchange: &Exchange, id: u64) -> Option<[f64; 16]> {
    let record = exchange.records().get(id)?;
    let origin = partial_ref(record, "AXIS2_PLACEMENT_3D", 1)
        .and_then(|pid| parse_triple(exchange, pid))
        .unwrap_or([0.0, 0.0, 0.0]);
    let z_dir = partial_ref(record, "AXIS2_PLACEMENT_3D", 2)
        .and_then(|did| parse_triple(exchange, did))
        .map_or([0.0, 0.0, 1.0], normalize_vec3);
    let x_raw = partial_ref(record, "AXIS2_PLACEMENT_3D", 3)
        .and_then(|did| parse_triple(exchange, did))
        .map_or([1.0, 0.0, 0.0], normalize_vec3);
    let y_dir = normalize_vec3(cross(z_dir, x_raw));
    let x_dir = normalize_vec3(cross(y_dir, z_dir));
    Some([
        x_dir[0], y_dir[0], z_dir[0], origin[0], //
        x_dir[1], y_dir[1], z_dir[1], origin[1], //
        x_dir[2], y_dir[2], z_dir[2], origin[2], //
        0.0, 0.0, 0.0, 1.0,
    ])
}

fn parse_mat4_csv(raw: &str) -> Option<[f64; 16]> {
    let mut vals = Vec::with_capacity(16);
    for part in raw.split(',') {
        let v = part.trim().parse::<f64>().ok()?;
        if !v.is_finite() {
            return None;
        }
        vals.push(v);
    }
    if vals.len() != 16 {
        return None;
    }
    let mut out = [0.0; 16];
    for (dst, src) in out.iter_mut().zip(vals) {
        *dst = src;
    }
    Some(out)
}

fn parse_vec3_csv(raw: &str) -> Option<[f64; 3]> {
    let mut vals = Vec::with_capacity(3);
    for part in raw.split(',') {
        let v = part.trim().parse::<f64>().ok()?;
        if !v.is_finite() {
            return None;
        }
        vals.push(v);
    }
    if vals.len() != 3 {
        return None;
    }
    Some([vals[0], vals[1], vals[2]])
}

fn parse_kv(rest: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for entry in rest.split(';') {
        if let Some((k, v)) = entry.split_once('=') {
            map.insert(k.trim().to_owned(), unescape_field(v.trim()));
        }
    }
    map
}

fn unescape_field(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            let Some(h1) = chars.next() else {
                out.push('%');
                break;
            };
            let Some(h2) = chars.next() else {
                out.push('%');
                out.push(h1);
                break;
            };
            let mut hex = String::with_capacity(2);
            hex.push(h1);
            hex.push(h2);
            if let Ok(byte) = u8::from_str_radix(&hex, 16) {
                out.push(char::from(byte));
            } else {
                out.push('%');
                out.push(h1);
                out.push(h2);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn opt_non_empty(s: Option<&String>) -> Option<String> {
    s.map(|v| v.trim())
        .filter(|v| !v.is_empty() && *v != "-")
        .map(str::to_owned)
}

fn schema_from_exchange(exchange: &Exchange) -> Option<StepSchema> {
    let first = exchange.schema_identifiers().next()?;
    let upper = first.trim().to_ascii_uppercase();
    if upper.contains("AP242") {
        Some(StepSchema::Ap242Edition3)
    } else if upper.contains("AUTOMOTIVE_DESIGN") || upper.contains("AP214") {
        Some(StepSchema::Ap214)
    } else if upper.contains("CONFIG_CONTROL_DESIGN") {
        Some(StepSchema::Ap203Edition1)
    } else if upper.contains("AP203") {
        Some(StepSchema::Ap203Edition2)
    } else {
        None
    }
}

fn apply_meta_item(text: &str, record: &mut StepKinematicsRecord) -> bool {
    let Some(body) = text.strip_prefix(META_PREFIX) else {
        return false;
    };
    let Some((kind, rest)) = body.split_once(':') else {
        return false;
    };
    let kv = parse_kv(rest);
    match kind {
        "scope" => {
            if let Some(s) = opt_non_empty(kv.get("scope")) {
                record.id = kinematics_identity(&s);
                record.scope = s;
            }
        }
        "occ" => {
            let Some(occ_id) = opt_non_empty(kv.get("id")) else {
                return true;
            };
            let placement = kv
                .get("m")
                .and_then(|s| parse_mat4_csv(s))
                .unwrap_or_else(mat4_identity);
            let existing_markers = record
                .occurrences
                .iter()
                .find(|existing| existing.occurrence_id == occ_id)
                .map(|existing| existing.markers.clone())
                .unwrap_or_default();
            let occ = StepKinematicOccurrence {
                occurrence_id: occ_id.clone(),
                product_id: opt_non_empty(kv.get("prod")),
                label: kv.get("label").cloned().unwrap_or_else(|| occ_id.clone()),
                parent_occurrence_id: opt_non_empty(kv.get("parent")),
                placement,
                markers: existing_markers,
            };
            record
                .occurrences
                .retain(|existing| existing.occurrence_id != occ_id);
            record.occurrences.push(occ);
        }
        "marker" => {
            let (Some(occ_id), Some(name), Some(pos)) = (
                opt_non_empty(kv.get("occ")),
                opt_non_empty(kv.get("name")),
                kv.get("p").and_then(|s| parse_vec3_csv(s)),
            ) else {
                return true;
            };
            let unit = kv.get("unit").map_or(StepJointUnit::Millimetres, |u| {
                StepJointUnit::parse_explicit(u)
            });
            if let Some(occ) = record
                .occurrences
                .iter_mut()
                .find(|o| o.occurrence_id == occ_id)
            {
                occ.markers.retain(|m| m.name != name);
                occ.markers.push(StepMarkerPoint {
                    name,
                    local_position_mm: pos,
                    unit,
                });
            } else {
                record.occurrences.push(StepKinematicOccurrence {
                    occurrence_id: occ_id.clone(),
                    product_id: None,
                    label: occ_id,
                    parent_occurrence_id: None,
                    placement: mat4_identity(),
                    markers: vec![StepMarkerPoint {
                        name,
                        local_position_mm: pos,
                        unit,
                    }],
                });
            }
        }
        "link" => {
            let Some(link_id) = opt_non_empty(kv.get("id")) else {
                return true;
            };
            let link = StepKinematicLink {
                link_id: link_id.clone(),
                name: kv.get("name").cloned().unwrap_or_else(|| link_id.clone()),
                occurrence_id: opt_non_empty(kv.get("occ")),
                is_ground: kv.get("ground").is_some_and(|v| v == "1" || v == "true"),
            };
            record.links.retain(|l| l.link_id != link_id);
            record.links.push(link);
        }
        "joint" => {
            let Some(joint_id) = opt_non_empty(kv.get("id")) else {
                return true;
            };
            let jkind = kv
                .get("kind")
                .map_or(StepJointKind::Revolute, |k| StepJointKind::parse_label(k));
            let f1 = kv
                .get("f1")
                .and_then(|s| parse_mat4_csv(s))
                .unwrap_or_else(mat4_identity);
            let f2 = kv
                .get("f2")
                .and_then(|s| parse_mat4_csv(s))
                .unwrap_or_else(mat4_identity);
            let axis = kv
                .get("axis")
                .and_then(|s| parse_vec3_csv(s))
                .unwrap_or([0.0, 0.0, 1.0]);
            let positive_sense = kv
                .get("sense")
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v != 0.0)
                .unwrap_or(1.0);
            let value_unit = kv
                .get("unit")
                .map_or(StepJointUnit::Radians, |u| StepJointUnit::parse_explicit(u));
            let reference_value = kv
                .get("ref")
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let limits = if kv.contains_key("lo") || kv.contains_key("hi") {
                Some(StepJointLimits {
                    lower: kv.get("lo").and_then(|s| s.parse::<f64>().ok()),
                    upper: kv.get("hi").and_then(|s| s.parse::<f64>().ok()),
                    unit: kv
                        .get("lim_unit")
                        .map_or_else(|| value_unit.clone(), |u| StepJointUnit::parse_explicit(u)),
                })
            } else {
                None
            };
            let coupling = kv.get("coup_kind").map(|ck| StepJointCoupling {
                coupling_kind: ck.clone(),
                ratio: kv.get("coup_ratio").and_then(|s| s.parse::<f64>().ok()),
                pitch_mm: kv.get("coup_pitch").and_then(|s| s.parse::<f64>().ok()),
                coupled_joint_ids: kv
                    .get("coup_joints")
                    .map(|s| {
                        s.split(',')
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
                supported: kv.get("coup_ok").is_none_or(|v| v == "1" || v == "true"),
                restriction: opt_non_empty(kv.get("coup_err")),
            });
            let actuation_uids = kv
                .get("act_uids")
                .map(|s| {
                    s.split(',')
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let joint = StepKinematicJoint {
                joint_id: joint_id.clone(),
                name: kv.get("name").cloned().unwrap_or_else(|| joint_id.clone()),
                kind: jkind,
                first_link_id: opt_non_empty(kv.get("l1")),
                second_link_id: opt_non_empty(kv.get("l2")),
                first_occurrence_id: opt_non_empty(kv.get("o1")),
                second_occurrence_id: opt_non_empty(kv.get("o2")),
                pair_placement_in_first_link: f1,
                pair_placement_in_second_link: f2,
                axis,
                positive_sense,
                value_unit,
                reference_value,
                limits,
                coupling,
                contact_geometry_ref: opt_non_empty(kv.get("contact")),
                loop_id: opt_non_empty(kv.get("loop")),
                actuation_uids,
            };
            record.joints.retain(|j| j.joint_id != joint_id);
            record.joints.push(joint);
        }
        "loop" => {
            let Some(loop_id) = opt_non_empty(kv.get("id")) else {
                return true;
            };
            let joint_ids = kv
                .get("joints")
                .map(|s| {
                    s.split(',')
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let lp = StepKinematicLoop {
                loop_id: loop_id.clone(),
                name: kv.get("name").cloned().unwrap_or_else(|| loop_id.clone()),
                joint_ids,
                is_closed: kv.get("closed").is_none_or(|v| v == "1" || v == "true"),
            };
            record.loops.retain(|l| l.loop_id != loop_id);
            record.loops.push(lp);
        }
        "constraint" => {
            let Some(cid) = opt_non_empty(kv.get("id")) else {
                return true;
            };
            let c = StepAssemblyConstraint {
                constraint_id: cid.clone(),
                name: kv.get("name").cloned().unwrap_or_else(|| cid.clone()),
                kind: kv
                    .get("kind")
                    .map_or(StepMatingConstraintKind::Coincident, |k| {
                        StepMatingConstraintKind::parse_label(k)
                    }),
                first_occurrence_id: opt_non_empty(kv.get("o1")),
                first_ref_geometry: kv.get("g1").cloned().unwrap_or_default(),
                second_occurrence_id: opt_non_empty(kv.get("o2")),
                second_ref_geometry: kv.get("g2").cloned().unwrap_or_default(),
                offset: kv.get("offset").and_then(|s| s.parse::<f64>().ok()),
                unit: opt_non_empty(kv.get("unit")).map(|u| StepJointUnit::parse_explicit(&u)),
                positive_sense: kv.get("sense").and_then(|s| s.parse::<f64>().ok()),
            };
            record.constraints.retain(|x| x.constraint_id != cid);
            record.constraints.push(c);
        }
        "pose" => {
            let Some(pid) = opt_non_empty(kv.get("id")) else {
                return true;
            };
            let existing_values = record
                .poses
                .iter()
                .find(|p| p.pose_id == pid)
                .map(|p| p.joint_values.clone())
                .unwrap_or_default();
            let pose = StepMechanismPose {
                pose_id: pid.clone(),
                name: kv.get("name").cloned().unwrap_or_else(|| pid.clone()),
                is_reference: kv.get("ref").is_some_and(|v| v == "1" || v == "true"),
                joint_values: existing_values,
            };
            record.poses.retain(|p| p.pose_id != pid);
            record.poses.push(pose);
        }
        "pose_val" => {
            let (Some(pid), Some(jid), Some(val)) = (
                opt_non_empty(kv.get("pose")),
                opt_non_empty(kv.get("joint")),
                kv.get("v").and_then(|s| s.parse::<f64>().ok()),
            ) else {
                return true;
            };
            let unit = kv
                .get("unit")
                .map_or(StepJointUnit::Radians, |u| StepJointUnit::parse_explicit(u));
            if let Some(pose) = record.poses.iter_mut().find(|p| p.pose_id == pid) {
                pose.joint_values.retain(|jv| jv.joint_id != jid);
                pose.joint_values.push(StepJointPoseValue {
                    joint_id: jid,
                    value: val,
                    unit,
                });
            } else {
                record.poses.push(StepMechanismPose {
                    pose_id: pid.clone(),
                    name: pid,
                    is_reference: false,
                    joint_values: vec![StepJointPoseValue {
                        joint_id: jid,
                        value: val,
                        unit,
                    }],
                });
            }
        }
        "motion" => {
            let Some(mid) = opt_non_empty(kv.get("id")) else {
                return true;
            };
            let existing_samples = record
                .motions
                .iter()
                .find(|m| m.motion_id == mid)
                .map(|m| m.samples.clone())
                .unwrap_or_default();
            let motion = StepMotionTrajectory {
                motion_id: mid.clone(),
                name: kv.get("name").cloned().unwrap_or_else(|| mid.clone()),
                target_joint_id: opt_non_empty(kv.get("joint")),
                target_link_id: opt_non_empty(kv.get("link")),
                interpolation: kv
                    .get("interp")
                    .cloned()
                    .unwrap_or_else(|| "linear".to_owned()),
                samples: existing_samples,
            };
            record.motions.retain(|m| m.motion_id != mid);
            record.motions.push(motion);
        }
        "motion_sample" => {
            let (Some(mid), Some(t), Some(v)) = (
                opt_non_empty(kv.get("motion")),
                kv.get("t").and_then(|s| s.parse::<f64>().ok()),
                kv.get("v").and_then(|s| s.parse::<f64>().ok()),
            ) else {
                return true;
            };
            let unit = kv
                .get("unit")
                .map_or(StepJointUnit::Radians, |u| StepJointUnit::parse_explicit(u));
            if let Some(motion) = record.motions.iter_mut().find(|m| m.motion_id == mid) {
                motion.samples.push(StepMotionSample {
                    time_s: t,
                    value: v,
                    unit,
                });
            } else {
                record.motions.push(StepMotionTrajectory {
                    motion_id: mid.clone(),
                    name: mid,
                    target_joint_id: None,
                    target_link_id: None,
                    interpolation: "linear".to_owned(),
                    samples: vec![StepMotionSample {
                        time_s: t,
                        value: v,
                        unit,
                    }],
                });
            }
        }
        "act" => {
            let Some(uid) = opt_non_empty(kv.get("uid")) else {
                return true;
            };
            let token = kv.get("axis").map_or("Rx", String::as_str);
            let Some((kind, axis)) = StepActuationKind::from_token(token) else {
                return true;
            };
            let direction = kv
                .get("dir")
                .and_then(|d| StepActuationDirectionState::parse_label(d))
                .unwrap_or(StepActuationDirectionState::Absent);
            let schema_family =
                opt_non_empty(kv.get("dm")).and_then(|s| StepDomainModelFamily::parse_label(&s));
            let rec = StepXmlActuationRecord {
                uid: uid.clone(),
                name: opt_non_empty(kv.get("name")),
                owning_joint_id: opt_non_empty(kv.get("joint")),
                occurrence_id: opt_non_empty(kv.get("occ")),
                kind,
                axis,
                direction,
                schema_family,
            };
            record.xml_actuations.retain(|a| a.uid != uid);
            record.xml_actuations.push(rec);
        }
        _ => {}
    }
    true
}

/// Decodes AP242 kinematic structures, joint frames, mating constraints, poses,
/// motion trajectories, and actuation metadata from a Part 21 exchange.
pub(super) fn decode(
    _input: &[u8],
    exchange: &Exchange,
    _length_factor_to_mm: f64,
) -> KinematicsDecodeOutput {
    let mut has_trigger = false;
    let mut has_meta = false;
    for (_, raw) in exchange.records() {
        if has_any_partial(raw, TRIGGER_ENTITIES) {
            has_trigger = true;
            break;
        }
        if let Some(desc) = partial_str(exchange, raw, "DESCRIPTIVE_REPRESENTATION_ITEM", 1) {
            if desc.starts_with(META_PREFIX) {
                has_meta = true;
                break;
            }
        }
    }
    if !has_trigger && !has_meta {
        return KinematicsDecodeOutput {
            records: Vec::new(),
            claims: Claims::default(),
            losses: Vec::new(),
        };
    }

    let mut claims = Claims::default();
    let mut record = StepKinematicsRecord {
        id: kinematics_identity("document"),
        scope: "document".to_owned(),
        occurrences: Vec::new(),
        links: Vec::new(),
        joints: Vec::new(),
        loops: Vec::new(),
        constraints: Vec::new(),
        poses: Vec::new(),
        motions: Vec::new(),
        xml_actuations: Vec::new(),
        diagnostics: Vec::new(),
        schema_mismatch: schema_from_exchange(exchange).is_some_and(|s| !s.supports_kinematics()),
    };

    // First pass: decode metadata items emitted by cadmpeg's exporter for lossless round-trip.
    let mut decoded_meta_ids: BTreeSet<String> = BTreeSet::new();
    let mut meta_present = false;
    for (id, raw) in exchange.records() {
        if let Some(desc) = partial_str(exchange, raw, "DESCRIPTIVE_REPRESENTATION_ITEM", 1) {
            if apply_meta_item(&desc, &mut record) {
                meta_present = true;
                claims.insert(*id);
            }
        }
    }
    if meta_present {
        for j in &record.joints {
            decoded_meta_ids.insert(j.joint_id.clone());
        }
        for l in &record.links {
            decoded_meta_ids.insert(l.link_id.clone());
        }
        for c in &record.constraints {
            decoded_meta_ids.insert(c.constraint_id.clone());
        }
        for lp in &record.loops {
            decoded_meta_ids.insert(lp.loop_id.clone());
        }
        for p in &record.poses {
            decoded_meta_ids.insert(p.pose_id.clone());
        }
        for m in &record.motions {
            decoded_meta_ids.insert(m.motion_id.clone());
        }
    }

    // Second pass: claim kinematic entities and decode any pure AP242 records not already populated by metadata.
    for (id, raw) in exchange.records() {
        if has_any_partial(raw, TRIGGER_ENTITIES) {
            claims.insert(*id);
        }

        if let Some(link_name) = partial_str(exchange, raw, "KINEMATIC_LINK", 0) {
            let link_id = format!("link_{id}");
            if !meta_present && !decoded_meta_ids.contains(&link_id) {
                record.links.push(StepKinematicLink {
                    link_id,
                    name: link_name,
                    occurrence_id: None,
                    is_ground: false,
                });
            }
            continue;
        }

        if let Some(joint_name) = partial_str(exchange, raw, "KINEMATIC_JOINT", 0) {
            if !meta_present {
                let first_ref = partial_ref(raw, "KINEMATIC_JOINT", 1).map(|r| format!("link_{r}"));
                let second_ref =
                    partial_ref(raw, "KINEMATIC_JOINT", 2).map(|r| format!("link_{r}"));
                let joint_id = format!("joint_{id}");
                if !decoded_meta_ids.contains(&joint_id) {
                    record.joints.push(StepKinematicJoint {
                        joint_id,
                        name: joint_name,
                        kind: StepJointKind::Revolute,
                        first_link_id: first_ref,
                        second_link_id: second_ref,
                        first_occurrence_id: None,
                        second_occurrence_id: None,
                        pair_placement_in_first_link: mat4_identity(),
                        pair_placement_in_second_link: mat4_identity(),
                        axis: [0.0, 0.0, 1.0],
                        positive_sense: 1.0,
                        value_unit: StepJointUnit::Radians,
                        reference_value: 0.0,
                        limits: None,
                        coupling: None,
                        contact_geometry_ref: None,
                        loop_id: None,
                        actuation_uids: Vec::new(),
                    });
                }
            }
            continue;
        }

        // Pure AP242 kinematic pairs
        for (entity_name, jkind) in PAIR_ENTITIES {
            if let Some(pair_name) = partial_str(exchange, raw, entity_name, 0) {
                if !meta_present {
                    let joint_id = partial_ref(raw, "KINEMATIC_PAIR", 1)
                        .map_or_else(|| format!("pair_{id}"), |jr| format!("joint_{jr}"));
                    let f1 = partial_ref(raw, "ITEM_DEFINED_TRANSFORMATION", 2)
                        .and_then(|aid| parse_axis2_matrix(exchange, aid))
                        .unwrap_or_else(mat4_identity);
                    let f2 = partial_ref(raw, "ITEM_DEFINED_TRANSFORMATION", 3)
                        .and_then(|aid| parse_axis2_matrix(exchange, aid))
                        .unwrap_or_else(mat4_identity);
                    let lo = partial_num(raw, entity_name, 1);
                    let hi = partial_num(raw, entity_name, 2);
                    let unit = if jkind.expects_angular() {
                        StepJointUnit::Radians
                    } else if jkind.expects_linear() {
                        StepJointUnit::Millimetres
                    } else {
                        StepJointUnit::Radians
                    };
                    let limits = if lo.is_some() || hi.is_some() {
                        Some(StepJointLimits {
                            lower: lo,
                            upper: hi,
                            unit: unit.clone(),
                        })
                    } else {
                        None
                    };
                    let coupling = match jkind {
                        StepJointKind::Gear => Some(StepJointCoupling {
                            coupling_kind: "gear".to_owned(),
                            ratio: partial_num(raw, entity_name, 1),
                            pitch_mm: None,
                            coupled_joint_ids: Vec::new(),
                            supported: true,
                            restriction: None,
                        }),
                        StepJointKind::RackAndPinion => Some(StepJointCoupling {
                            coupling_kind: "rack_and_pinion".to_owned(),
                            ratio: None,
                            pitch_mm: partial_num(raw, entity_name, 1),
                            coupled_joint_ids: Vec::new(),
                            supported: true,
                            restriction: None,
                        }),
                        StepJointKind::Screw => Some(StepJointCoupling {
                            coupling_kind: "screw".to_owned(),
                            ratio: None,
                            pitch_mm: partial_num(raw, entity_name, 1),
                            coupled_joint_ids: Vec::new(),
                            supported: true,
                            restriction: None,
                        }),
                        StepJointKind::Coupled => Some(StepJointCoupling {
                            coupling_kind: "motion_coupling".to_owned(),
                            ratio: None,
                            pitch_mm: None,
                            coupled_joint_ids: Vec::new(),
                            supported: true,
                            restriction: None,
                        }),
                        _ => None,
                    };
                    if let Some(existing) =
                        record.joints.iter_mut().find(|j| j.joint_id == joint_id)
                    {
                        existing.kind = jkind.clone();
                        existing.pair_placement_in_first_link = f1;
                        existing.pair_placement_in_second_link = f2;
                        if existing.limits.is_none() {
                            existing.limits = limits;
                        }
                        if existing.coupling.is_none() {
                            existing.coupling = coupling;
                        }
                    } else {
                        record.joints.push(StepKinematicJoint {
                            joint_id,
                            name: pair_name,
                            kind: jkind.clone(),
                            first_link_id: None,
                            second_link_id: None,
                            first_occurrence_id: None,
                            second_occurrence_id: None,
                            pair_placement_in_first_link: f1,
                            pair_placement_in_second_link: f2,
                            axis: [0.0, 0.0, 1.0],
                            positive_sense: 1.0,
                            value_unit: unit,
                            reference_value: 0.0,
                            limits,
                            coupling,
                            contact_geometry_ref: None,
                            loop_id: None,
                            actuation_uids: Vec::new(),
                        });
                    }
                }
                break;
            }
        }

        if let Some(loop_name) = partial_str(exchange, raw, "KINEMATIC_LOOP", 0) {
            if !meta_present {
                let joint_ids: Vec<String> = partial_refs(raw, "KINEMATIC_LOOP", 1)
                    .into_iter()
                    .map(|r| format!("joint_{r}"))
                    .collect();
                record.loops.push(StepKinematicLoop {
                    loop_id: format!("loop_{id}"),
                    name: loop_name,
                    joint_ids,
                    is_closed: true,
                });
            }
            continue;
        }

        if let Some(pose_name) = partial_str(exchange, raw, "MECHANISM_STATE_REPRESENTATION", 0) {
            if !meta_present {
                record.poses.push(StepMechanismPose {
                    pose_id: format!("pose_{id}"),
                    name: pose_name,
                    is_reference: false,
                    joint_values: Vec::new(),
                });
            }
            continue;
        }

        if let Some(motion_name) = partial_str(exchange, raw, "LINK_MOTION_RELATIONSHIP", 0) {
            if !meta_present {
                let link_ref =
                    partial_ref(raw, "LINK_MOTION_RELATIONSHIP", 2).map(|r| format!("link_{r}"));
                record.motions.push(StepMotionTrajectory {
                    motion_id: format!("motion_{id}"),
                    name: motion_name,
                    target_joint_id: None,
                    target_link_id: link_ref,
                    interpolation: "path".to_owned(),
                    samples: Vec::new(),
                });
            }
            continue;
        }

        if let Some(seq_name) = partial_str(exchange, raw, "INTERPOLATED_CONFIGURATION_SEQUENCE", 0)
        {
            if !meta_present {
                record.motions.push(StepMotionTrajectory {
                    motion_id: format!("motion_{id}"),
                    name: seq_name,
                    target_joint_id: None,
                    target_link_id: None,
                    interpolation: "interpolated_sequence".to_owned(),
                    samples: Vec::new(),
                });
            }
            continue;
        }

        for (entity_name, ckind) in CONSTRAINT_ENTITIES {
            if let Some(cname) = partial_str(exchange, raw, entity_name, 0) {
                if !meta_present {
                    let offset = partial_num(raw, entity_name, 2);
                    record.constraints.push(StepAssemblyConstraint {
                        constraint_id: format!("constraint_{id}"),
                        name: cname,
                        kind: ckind.clone(),
                        first_occurrence_id: None,
                        first_ref_geometry: String::new(),
                        second_occurrence_id: None,
                        second_ref_geometry: String::new(),
                        offset,
                        unit: if matches!(ckind, StepMatingConstraintKind::Distance) {
                            Some(StepJointUnit::Millimetres)
                        } else if matches!(ckind, StepMatingConstraintKind::Angle) {
                            Some(StepJointUnit::Radians)
                        } else {
                            None
                        },
                        positive_sense: None,
                    });
                }
                break;
            }
        }
    }

    if record.is_empty() {
        return KinematicsDecodeOutput {
            records: Vec::new(),
            claims,
            losses: Vec::new(),
        };
    }

    record.diagnostics = validate_kinematics(&record);
    canonicalize_record(&mut record);

    let mut losses = Vec::new();
    for diag in &record.diagnostics {
        let code = match diag.code.as_str() {
            "kinematics.missing-endpoint" => StepLossCode::KinematicsMissingEndpoint,
            "kinematics.unknown-unit" => StepLossCode::KinematicsUnknownUnit,
            "kinematics.unsupported-coupling" => StepLossCode::KinematicsUnsupportedCoupling,
            "kinematics.unsupported-actuation" => StepLossCode::KinematicsUnsupportedActuation,
            "kinematics.actuation-semantic-mismatch" => {
                StepLossCode::KinematicsActuationSemanticMismatch
            }
            "kinematics.motion-unrepresentable" => StepLossCode::KinematicsMotionUnrepresentable,
            "kinematics.loop-unresolved" => StepLossCode::KinematicsLoopUnresolved,
            "kinematics.constraint-incomplete" => StepLossCode::KinematicsConstraintIncomplete,
            "kinematics.schema-mismatch" => StepLossCode::KinematicsSchemaMismatch,
            _ => continue,
        };
        losses.push(code.note(diag.message.clone()));
    }

    KinematicsDecodeOutput {
        records: vec![record],
        claims,
        losses,
    }
}

/// Stores decoded kinematics records in `native.step.kinematics`.
pub(super) fn store_native(
    ir: &mut CadIr,
    token: NativeToken,
    records: &[StepKinematicsRecord],
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if !ctx.wants_native(crate::dialect::registry_ids::FORMAT) || records.is_empty() {
        return Ok(());
    }
    ir.native
        .own_mut(token)
        .set_arena(ctx, crate::native::KINEMATICS_ARENA, records)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_field_escape_takes_digits_and_no_sign() {
        assert_eq!(super::unescape_field("%+5"), "%+5");
    }
}
