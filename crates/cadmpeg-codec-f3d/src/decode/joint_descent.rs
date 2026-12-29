// SPDX-License-Identifier: Apache-2.0
//! Joint occurrence-path descent rebinding across standalone and merged assemblies.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::native::NativeToken;
use std::collections::BTreeMap;

use crate::loss::F3dLossCode;
use crate::tree::operand_keys::{
    carrier_key, insert_key, reference_key, KeyedChildren, KeyedOccurrences, OperandKeys,
};
use cadmpeg_f3d_native::records::feature::scope_joint::{JointForm, OperandContainer, ScopeJoint};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JointRebind {
    All,
    CompleteScopes,
}

pub(crate) fn bind_standalone_joints(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    joints: &mut Vec<ScopeJoint>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    rebind_joint_descent(
        ctx,
        token,
        ir,
        joints,
        (
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
        ),
        JointRebind::CompleteScopes,
        losses,
    )
}

pub(crate) fn rebind_joint_descent(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    joints: &mut Vec<ScopeJoint>,
    (member_roots, linked_assets): (
        &BTreeMap<OccurrenceId, OccurrenceId>,
        &BTreeMap<OccurrenceId, String>,
    ),
    mode: JointRebind,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    if joints.is_empty() {
        return Ok(());
    }
    let Some(namespace) = ir.native.own(token) else {
        return Ok(());
    };
    let component_occurrences =
        cadmpeg_f3d_native::native::iter_component_occurrences(ctx, namespace)
            .collect::<Result<Vec<_>, _>>()?;
    let carriers = component_occurrences
        .iter()
        .map(carrier_key)
        .map(|(id, key)| (id.to_owned(), key.to_owned()))
        .collect::<BTreeMap<_, _>>();
    let references = cadmpeg_f3d_native::native::iter_xref_references(ctx, namespace)
        .collect::<Result<Vec<_>, _>>()?;
    let external = references
        .iter()
        .filter_map(reference_key)
        .map(|(id, key)| (id.to_owned(), key.to_owned()))
        .collect::<BTreeMap<_, _>>();
    let mut inserts = Vec::new();
    let mut groups = std::collections::BTreeSet::new();
    let types = cadmpeg_f3d_native::native::iter_design_types(ctx, namespace)
        .collect::<Result<Vec<_>, _>>()?;
    let mut complete_scopes = CompleteJointScopes::new(&types);
    for scope in cadmpeg_f3d_native::native::iter_parameter_scopes(ctx, namespace) {
        let scope = scope?;
        if insert_key(&scope).is_some() {
            inserts.push(scope.clone());
        }
        if crate::design::assembly::rigid_as_built_scope(&scope) {
            groups.insert(scope.id.clone());
        }
        complete_scopes.add(scope);
    }
    let keys = OperandKeys::new(&component_occurrences, &references, &inserts)
        .among(&ir.model.occurrences);
    let parents = crate::tree::parent_ids(&ir.model.product_definitions, &ir.model.occurrences);
    let mut children = KeyedChildren::new();
    add_joint_children(
        &mut children,
        &ir.model.occurrences,
        &parents,
        &carriers,
        member_roots,
    );
    let mut complete_children = children.clone();
    add_joint_children(
        &mut complete_children,
        &ir.model.occurrences,
        &parents,
        &external,
        member_roots,
    );
    let mut root_keys = RootKeys::default();
    for occurrence in &ir.model.occurrences {
        let Some(native) = occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
        else {
            continue;
        };
        let settled = keys.settled_member_key(native);
        if let Some(key) = settled {
            root_keys
                .settled
                .insert(occurrence.id.clone(), key.to_ascii_lowercase());
        }
        if let Some(key) = settled.or_else(|| keys.key(native)) {
            root_keys
                .all
                .insert(occurrence.id.clone(), key.to_ascii_lowercase());
        }
    }
    let group_keys = RootKeys {
        settled: root_keys.settled.clone(),
        all: root_keys.settled.clone(),
    };
    let inserted = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .is_some_and(|native| keys.is_inserted(native.as_str()))
        })
        .map(|occurrence| &occurrence.id)
        .collect();
    let mut yielded = std::collections::BTreeSet::new();
    for joint in joints.iter_mut() {
        let binding_prefix = format!("joint {}: linked assembly member", joint.id);
        losses.retain(|note| {
            note.code != F3dLossCode::AssemblyLinkedMemberUnjoined.kind()
                || !note.message.contains(&binding_prefix)
        });
        let root_keys = if groups.contains(&joint.scope) {
            &group_keys
        } else {
            &root_keys
        };
        for connector in &mut joint.connectors {
            if bind_linked_operand(
                &mut connector.operand,
                joint.id.as_str(),
                linked_assets,
                root_keys,
                &complete_children,
                losses,
            ) {
                yielded.insert(joint.id.clone());
            }
        }
    }
    rebind_joints(
        &mut JointRows {
            occurrences: &ir.model.occurrences,
            groups: &groups,
            inserted: &inserted,
            yielded: &yielded,
            joints,
        },
        &children,
        &complete_children,
        &complete_scopes.ids,
        mode,
        losses,
    );
    Ok(())
}

/// The occurrence keys of the linked members. The settled keys select first, and
/// the keys that yield only where the settled keys select no one member.
#[derive(Default)]
pub(crate) struct RootKeys {
    pub(crate) settled: BTreeMap<OccurrenceId, String>,
    pub(crate) all: BTreeMap<OccurrenceId, String>,
}

/// Binds an external operand to the linked member that it names, and returns
/// whether only a key that yields selects the member.
pub(crate) fn bind_linked_operand(
    operand: &mut cadmpeg_f3d_native::records::feature::scope_joint::Operand,
    joint: &str,
    assets: &std::collections::BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>,
    root_keys: &RootKeys,
    children: &KeyedOccurrences<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> bool {
    let OperandContainer::External {
        document: Some(document),
    } = &operand.container
    else {
        return false;
    };
    let select = |root_keys: &BTreeMap<OccurrenceId, String>| {
        let keyed = assets.iter().any(|(root, asset)| {
            asset.eq_ignore_ascii_case(document.as_str()) && root_keys.contains_key(root)
        });
        let mut candidates = std::collections::BTreeSet::new();
        for (root, asset) in assets {
            if !asset.eq_ignore_ascii_case(document.as_str()) {
                continue;
            }
            if keyed
                && !root_keys
                    .get(root)
                    .is_some_and(|key| key.eq_ignore_ascii_case(&operand.object))
            {
                continue;
            }
            let descent = children.descend(root, &operand.subelements);
            if descent.consumed == operand.subelements.len() {
                candidates.insert(descent.occurrence.clone());
            }
        }
        candidates
    };
    let mut candidates = select(&root_keys.settled);
    let yields = candidates.len() != 1;
    if yields {
        candidates = select(&root_keys.all);
    }
    if candidates.len() == 1 {
        if let Some(occurrence) = candidates.into_iter().next() {
            operand.container = OperandContainer::Occurrence {
                occurrence,
                occurrence_path: Vec::new(),
            };
            operand.subelements.clear();
        }
        yields
    } else {
        losses.push(F3dLossCode::AssemblyLinkedMemberUnjoined.note(
            format!("joint {joint}: linked assembly member has no unique source occurrence under a decoded insertion; its asset and occurrence keys stay unjoined"),
        ));
        false
    }
}

struct CompleteJointScopes<'t> {
    types: &'t [cadmpeg_f3d_native::records::entity_header::SegmentType],
    types_by_stream:
        std::collections::HashMap<String, crate::design::decode::meta::StreamTypes<'t>>,
    ids: std::collections::BTreeSet<String>,
}

impl<'t> CompleteJointScopes<'t> {
    fn new(types: &'t [cadmpeg_f3d_native::records::entity_header::SegmentType]) -> Self {
        Self {
            types,
            types_by_stream: std::collections::HashMap::new(),
            ids: std::collections::BTreeSet::new(),
        }
    }

    fn add(&mut self, scope: cadmpeg_f3d_native::records::feature::scope::DesignParameterScope) {
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&scope.id) else {
            return;
        };
        let types = self.types;
        let stream_types = self
            .types_by_stream
            .entry(stream.to_owned())
            .or_insert_with(|| {
                cadmpeg_f3d_native::ids::stream_entry_name(stream)
                    .map(|entry| crate::design::decode::meta::stream_types_by_entity(types, &entry))
                    .unwrap_or_default()
            });
        if crate::design::decode::scopes::assembly_v3::joint_binds_after_merge(&scope, stream_types)
        {
            self.ids.insert(scope.id);
        }
    }
}

fn add_joint_children<'o>(
    children: &mut KeyedOccurrences<'o>,
    occurrences: &'o [cadmpeg_ir::products::Occurrence],
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    keys: &BTreeMap<String, String>,
    member_roots: &BTreeMap<OccurrenceId, OccurrenceId>,
) {
    for occurrence in occurrences {
        let Some(key) = occurrence
            .native_ref
            .as_ref()
            .and_then(|id| keys.get(id.as_str()))
        else {
            continue;
        };
        let Some(mut parent) = parents.get(&occurrence.id) else {
            continue;
        };
        for _ in 0..=member_roots.len() {
            children.insert(parent.clone(), key, &occurrence.id);
            let Some(outer) = member_roots.get(parent) else {
                break;
            };
            parent = outer;
        }
    }
}

pub(crate) struct JointRows<'a> {
    pub(crate) occurrences: &'a [cadmpeg_ir::products::Occurrence],
    /// The scopes of the rigid groups. A key of an insert keeps none of their joints.
    pub(crate) groups: &'a std::collections::BTreeSet<String>,
    /// The occurrences whose key an insert gives.
    pub(crate) inserted: &'a std::collections::BTreeSet<&'a OccurrenceId>,
    /// The joints with a linked member that only a key that yields selects.
    pub(crate) yielded: &'a std::collections::BTreeSet<cadmpeg_ir::products::JointId>,
    pub(crate) joints: &'a mut Vec<ScopeJoint>,
}

pub(crate) fn rebind_joints(
    model: &mut JointRows<'_>,
    children: &KeyedOccurrences<'_>,
    complete_children: &KeyedOccurrences<'_>,
    complete_scopes: &std::collections::BTreeSet<String>,
    mode: JointRebind,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let instances = model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.id)
        .collect::<std::collections::BTreeSet<_>>();
    let mut refused = std::collections::BTreeSet::new();
    let none = std::collections::BTreeSet::new();
    for joint in model.joints.iter_mut() {
        let joint_id = joint.id.clone();
        let inserted = if model.groups.contains(&joint.scope) {
            &none
        } else {
            model.inserted
        };
        if complete_scopes.contains(&joint.scope) && !joint.has_native_connector() {
            if !retain_complete_joint(
                joint,
                complete_children,
                &instances,
                (inserted, model.yielded.contains(&joint_id)),
                mode,
                losses,
            ) {
                refused.insert(joint_id.clone());
            }
            continue;
        }
        if mode == JointRebind::CompleteScopes {
            continue;
        }
        for connector in &mut joint.connectors {
            let operand = &mut connector.operand;
            let OperandContainer::Occurrence {
                occurrence,
                occurrence_path,
            } = &operand.container
            else {
                continue;
            };
            if !occurrence_path.is_empty() {
                continue;
            }
            let descent = children.descend(occurrence, &operand.subelements);
            if let Some(key) = descent.ambiguous {
                losses.push(F3dLossCode::AssemblyOperandDescentAmbiguous.note(format!(
                    "joint {joint_id}: operand descent key {key} selects multiple merged child occurrences; the operand is unchanged"
                )));
            } else if descent.consumed != 0 {
                let consumed = descent.consumed;
                operand.container = OperandContainer::Occurrence {
                    occurrence: descent.occurrence.clone(),
                    occurrence_path: Vec::new(),
                };
                operand.subelements.drain(..consumed);
            }
        }
    }
    model.joints.retain(|joint| !refused.contains(&joint.id));
    omit_unbound_motion_links(model.joints, &mut refused, losses);
}

pub(crate) fn omit_unbound_motion_links(
    joints: &mut Vec<ScopeJoint>,
    omitted: &mut std::collections::BTreeSet<cadmpeg_ir::products::JointId>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    if omitted.is_empty() {
        return;
    }
    joints.retain(|joint| {
        if matches!(
            &joint.form,
            JointForm::Gears { joints, .. } | JointForm::RackPinion { joints, .. }
                if joints.iter().any(|target| omitted.contains(target))
        ) {
            omitted.insert(joint.id.clone());
            losses.push(F3dLossCode::AssemblyJointUnprojected.note(format!(
                "MotionLink joint {} stays native because a coupled joint was omitted",
                joint.id
            )));
            return false;
        }
        true
    });
}

pub(crate) fn retain_complete_joint(
    joint: &mut ScopeJoint,
    children: &KeyedOccurrences<'_>,
    instances: &std::collections::BTreeSet<&cadmpeg_ir::ids::OccurrenceId>,
    (inserted, member_yields): (&std::collections::BTreeSet<&OccurrenceId>, bool),
    mode: JointRebind,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> bool {
    let mut descended = joint.clone();
    if complete_joint_descent(&mut descended, children, instances) {
        *joint = descended;
        return true;
    }
    let nested_in_insert = stops_inside_insert(joint, inserted);
    if mode == JointRebind::CompleteScopes || nested_in_insert {
        let mut nested = joint.clone();
        if nest_residual_descent(&mut nested, children, instances) {
            losses.push(F3dLossCode::AssemblyOperandNestedPathRetained.note(format!(
                "joint {}: the occurrence path continues inside an unmerged inserted document; the remaining keys stay a nested occurrence path",
                joint.id
            )));
            *joint = nested;
            return true;
        }
    }
    if mode == JointRebind::CompleteScopes
        || (member_yields || names_insert(joint, inserted) || has_external_operand(joint))
            && has_qualified_operands(joint, instances)
    {
        losses.push(F3dLossCode::AssemblyJointSourceBindingAssumed.note(format!(
            "joint {}: the timeline feature uses the decoded joint with unresolved source operand identities; their document and occurrence bindings are assumed",
            joint.id
        )));
        return true;
    }
    losses.push(F3dLossCode::AssemblyOperandDescentUnresolved.note(format!(
        "joint {}: the complete occurrence path has no unique merged insertion instance; the joint stays native", joint.id
    )));
    false
}

fn stops_inside_insert(
    joint: &ScopeJoint,
    inserted: &std::collections::BTreeSet<&OccurrenceId>,
) -> bool {
    joint.connectors.iter().any(|connector| {
        matches!(
            &connector.operand.container,
            OperandContainer::Occurrence { occurrence, .. }
                if inserted.contains(occurrence) && !connector.operand.subelements.is_empty()
        )
    })
}

fn names_insert(joint: &ScopeJoint, inserted: &std::collections::BTreeSet<&OccurrenceId>) -> bool {
    joint.connectors.iter().any(|connector| {
        matches!(
            &connector.operand.container,
            OperandContainer::Occurrence { occurrence, .. } if inserted.contains(occurrence)
        )
    })
}

fn has_external_operand(joint: &ScopeJoint) -> bool {
    joint.connectors.iter().any(|connector| {
        matches!(
            connector.operand.container,
            OperandContainer::External { .. }
        )
    })
}

fn has_qualified_operands(
    joint: &ScopeJoint,
    instances: &std::collections::BTreeSet<&cadmpeg_ir::ids::OccurrenceId>,
) -> bool {
    joint
        .connectors
        .iter()
        .all(|connector| match &connector.operand.container {
            OperandContainer::Root => true,
            OperandContainer::Occurrence { occurrence, .. } => instances.contains(occurrence),
            OperandContainer::External { document } => document.is_some(),
        })
}

fn descend_occurrence_operands(
    joint: &mut ScopeJoint,
    instances: &std::collections::BTreeSet<&cadmpeg_ir::ids::OccurrenceId>,
    descend: impl Fn(
        &cadmpeg_ir::ids::OccurrenceId,
        &[String],
    ) -> Option<(cadmpeg_ir::ids::OccurrenceId, usize)>,
) -> bool {
    for connector in &mut joint.connectors {
        let operand = &mut connector.operand;
        let OperandContainer::Occurrence {
            occurrence,
            occurrence_path,
        } = &operand.container
        else {
            if !matches!(operand.container, OperandContainer::Root)
                || !operand.subelements.is_empty()
            {
                return false;
            }
            continue;
        };
        if !instances.contains(occurrence) || !occurrence_path.is_empty() {
            return false;
        }
        let Some((selected, consumed)) = descend(occurrence, &operand.subelements) else {
            return false;
        };
        operand.container = OperandContainer::Occurrence {
            occurrence: selected,
            occurrence_path: operand.subelements.split_off(consumed),
        };
        operand.subelements.clear();
    }
    true
}

fn nest_residual_descent(
    joint: &mut ScopeJoint,
    children: &KeyedOccurrences<'_>,
    instances: &std::collections::BTreeSet<&cadmpeg_ir::ids::OccurrenceId>,
) -> bool {
    descend_occurrence_operands(joint, instances, |occurrence, keys| {
        let descent = children.descend(occurrence, keys);
        (descent.ambiguous.is_none() && !children.has_children(descent.occurrence))
            .then(|| (descent.occurrence.clone(), descent.consumed))
    })
}

fn complete_joint_descent(
    joint: &mut ScopeJoint,
    children: &KeyedOccurrences<'_>,
    instances: &std::collections::BTreeSet<&cadmpeg_ir::ids::OccurrenceId>,
) -> bool {
    descend_occurrence_operands(joint, instances, |occurrence, keys| {
        let descent = children.descend(occurrence, keys);
        (descent.consumed == keys.len()).then(|| (descent.occurrence.clone(), descent.consumed))
    })
}

#[cfg(test)]
mod tests {
    use super::omit_unbound_motion_links;
    use cadmpeg_f3d_native::records::feature::scope_joint::{
        Connector, JointForm, Operand, ScopeJoint,
    };
    use cadmpeg_ir::products::JointId;
    use cadmpeg_ir::transform::Transform;
    use std::collections::BTreeSet;

    fn jid(name: &str) -> JointId {
        JointId::mint(format!("f3d:model:joint#{name}")).unwrap()
    }

    fn coupling(name: &str, target: JointId) -> ScopeJoint {
        let conn = Connector {
            operand: Operand::root("r".into()),
            frame: Transform::identity(),
            member_root: None,
            origin: None,
        };
        ScopeJoint {
            id: jid(name),
            scope: "s".into(),
            form: JointForm::Gears {
                joints: [jid("anchor"), target],
                ratio: cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
                reverse: false,
            },
            connectors: [conn.clone(), conn],
            sense: None,
            refused: false,
        }
    }

    #[test]
    fn omit_unbound_motion_links_propagates_to_earlier_coupling() {
        let c = jid("c");
        let b = coupling("b", c.clone());
        let a = coupling("a", b.id.clone());
        let mut joints = vec![a, b];
        let mut omitted = BTreeSet::from([c]);
        let mut losses = Vec::new();
        omit_unbound_motion_links(&mut joints, &mut omitted, &mut losses);
        assert!(
            joints.is_empty(),
            "earlier coupling a referencing omitted b must also be dropped: {joints:?}"
        );
    }
}
