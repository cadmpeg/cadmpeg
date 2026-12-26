// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::ops::shared::JointMotion;

use crate::design::components::paths::LocalOccurrencePaths;
use crate::record_ids::neutral_assembly_joint_id;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion;
use cadmpeg_f3d_native::records::feature::motion_link::{LinkedRatio, ROTATE_Z, SLIDE_Z};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::feature::scope_joint::{JointForm, ScopeJoint, ScopeMotion};

pub(super) fn project<'a>(
    scopes: &'a [DesignParameterScope],
    motions: &[DesignJointMotion],
    paths: &LocalOccurrencePaths,
    joints: &mut BTreeMap<String, ScopeJoint>,
) -> (Vec<&'a str>, Vec<&'a str>) {
    let links = scopes.iter().filter_map(|scope| match scope.payload() {
        DesignScopePayload::MotionLink(Some(link)) => Some((scope, link)),
        _ => None,
    });
    let mut links = links.peekable();
    if links.peek().is_none() {
        return (Vec::new(), Vec::new());
    }

    let mut freedoms = HashMap::new();
    for motion in motions {
        if let Some(stream) = native_stream(&motion.id) {
            cadmpeg_core::decode::insert_unique_with(
                &mut freedoms,
                (stream, motion.joint_record_index),
                || match motion.freedoms.as_slice() {
                    [freedom] => Some(freedom.value),
                    _ => None,
                },
            );
        }
    }
    let mut joint_scopes = HashMap::new();
    for scope in scopes {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(joint_index) = super::separate_joint::joint_record(scope) else {
            continue;
        };
        if let Some(Some(freedom)) = freedoms.get(&(stream, joint_index)) {
            cadmpeg_core::decode::insert_unique(
                &mut joint_scopes,
                (stream, joint_index),
                (scope, *freedom),
            );
        }
    }

    let mut projected = Vec::new();
    let mut refused = Vec::new();
    for (scope, link) in links {
        let coupling = || {
            let stream = native_stream(&scope.id)?;
            let linked = |index, driven| {
                let (source, freedom) = (*joint_scopes.get(&(stream, index))?)?;
                let joint = joints.get(neutral_assembly_joint_id(source).as_str())?;
                let JointForm::Motion(ScopeMotion { kind, .. }) = &joint.form else {
                    return None;
                };
                let moves = matches!(
                    (driven, kind),
                    (ROTATE_Z, JointMotion::Revolute { .. })
                        | (SLIDE_Z, JointMotion::Slider { .. })
                );
                if freedom != driven || !moves {
                    return None;
                }
                if joint.connectors.iter().any(|connector| {
                    !paths.has_projected_joint_operand(&connector.operand.container)
                }) {
                    return None;
                }
                Some((joint.id.clone(), joint.connectors[0].clone()))
            };
            let ratio = link.ratio()?;
            let (first, second) = match ratio {
                LinkedRatio::RackPinion { pinion: 1, .. } => (1, 0),
                _ => (0, 1),
            };
            let (first_id, first_connector) = linked(link.joints[first], link.freedoms[first])?;
            let (second_id, second_connector) = linked(link.joints[second], link.freedoms[second])?;
            let id = neutral_assembly_joint_id(scope);
            if first_id == second_id || joints.contains_key(id.as_str()) {
                return None;
            }
            Some(ScopeJoint {
                id,
                scope: scope.id.clone(),
                form: match ratio {
                    LinkedRatio::Rotations(ratio) => JointForm::Gears {
                        ratio,
                        joints: [first_id, second_id],
                    },
                    LinkedRatio::RackPinion { ratio, .. } => JointForm::RackPinion {
                        ratio,
                        joints: [first_id, second_id],
                    },
                },
                connectors: [first_connector, second_connector],
                sense: None,
                refused: false,
            })
        };
        if let Some(joint) = coupling() {
            joints.insert(joint.id.as_str().to_owned(), joint);
            projected.push(scope.id.as_str());
        } else {
            refused.push(scope.id.as_str());
        }
    }
    (projected, refused)
}

#[cfg(test)]
mod tests;
