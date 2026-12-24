// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::ops::shared::JointMotion;
use cadmpeg_ir::scalar::FiniteReal;

use crate::design::components::paths::LocalOccurrencePaths;
use crate::ids::native_stream;
use crate::record_ids::neutral_assembly_joint_id;
use crate::records::feature::joint_motion::DesignJointMotion;
use crate::records::feature::motion_link::ROTATE_Z;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::feature::scope_joint::{JointForm, ScopeJoint, ScopeMotion};

pub(super) fn project(
    scopes: &[DesignParameterScope],
    motions: &[DesignJointMotion],
    paths: &LocalOccurrencePaths,
    joints: &mut BTreeMap<String, ScopeJoint>,
) -> (usize, usize) {
    let links = scopes.iter().filter_map(|scope| match scope.payload() {
        DesignScopePayload::MotionLink(Some(link)) => Some((scope, link)),
        _ => None,
    });
    let mut links = links.peekable();
    if links.peek().is_none() {
        return (0, 0);
    }

    let mut rotates_about_z = HashMap::new();
    for motion in motions {
        if let Some(stream) = native_stream(&motion.id) {
            rotates_about_z
                .entry((stream, motion.joint_record_index))
                .and_modify(|valid| *valid = false)
                .or_insert(matches!(motion.freedoms.as_slice(), [axis] if axis.value == ROTATE_Z));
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
        if rotates_about_z.get(&(stream, joint_index)) == Some(&true) {
            joint_scopes
                .entry((stream, joint_index))
                .and_modify(|stored| *stored = None)
                .or_insert(Some(scope));
        }
    }

    let mut projected = 0;
    let mut refused = 0;
    for (scope, link) in links {
        let coupling = || {
            let stream = native_stream(&scope.id)?;
            let hinge = |index| {
                let source = (*joint_scopes.get(&(stream, index))?)?;
                let joint = joints.get(neutral_assembly_joint_id(source).as_str())?;
                if !matches!(
                    &joint.form,
                    JointForm::Motion(ScopeMotion {
                        kind: JointMotion::Revolute { axis: FrameAxis::Z },
                        ..
                    })
                ) {
                    return None;
                }
                if joint.connectors.iter().any(|connector| {
                    !paths.has_projected_joint_operand(&connector.operand.container)
                }) {
                    return None;
                }
                Some((joint.id.clone(), joint.connectors[0].clone()))
            };
            let [first, second] = link.joints;
            let (first_id, first_connector) = hinge(first)?;
            let (second_id, second_connector) = hinge(second)?;
            let id = neutral_assembly_joint_id(scope);
            if first_id == second_id || joints.contains_key(id.as_str()) {
                return None;
            }
            Some(ScopeJoint {
                id,
                scope: scope.id.clone(),
                form: JointForm::Gears {
                    ratio: FiniteReal::new(link.ratio()?.get())?,
                    joints: [first_id, second_id],
                },
                connectors: [first_connector, second_connector],
                sense: None,
                refused: false,
            })
        };
        if let Some(joint) = coupling() {
            joints.insert(joint.id.as_str().to_owned(), joint);
            projected += 1;
        } else {
            refused += 1;
        }
    }
    (projected, refused)
}

#[cfg(test)]
mod tests;
