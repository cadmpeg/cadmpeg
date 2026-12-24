// SPDX-License-Identifier: Apache-2.0
//! Joint occurrence-path descent rebinding across standalone and merged assemblies.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::native::NativeToken;
use std::collections::BTreeMap;

use crate::loss::F3dLossCode;
use crate::records::feature::scope_joint::{JointForm, OperandContainer, ScopeJoint};
use crate::records::xref::XrefReference;

/// Which joints of a document `rebind_joint_descent` rewrites.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JointRebind {
    /// Every joint: complete scopes by their full occurrence path, others by
    /// their leading descent keys.
    All,
    /// Only joints of complete scopes, which bind after decode. A standalone
    /// document has no merged members, so other joints keep their operands.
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
    use crate::records::feature::assembly_features::DesignComponentOccurrence;

    if joints.is_empty() {
        return Ok(());
    }
    let Some(namespace) = ir.native.own(token) else {
        return Ok(());
    };
    let carriers = namespace
        .arena_iter_as_for_decode::<DesignComponentOccurrence>(ctx, "design_component_occurrences")
        .map(|carrier| {
            carrier.map(|carrier| (carrier.id, carrier.occurrence_guid.as_str().to_owned()))
        })
        .collect::<Result<std::collections::BTreeMap<_, _>, _>>()?;
    let references = namespace
        .arena_iter_as_for_decode::<XrefReference>(ctx, "xref_references")
        .collect::<Result<Vec<_>, _>>()?;
    let external = references
        .iter()
        .filter_map(|reference| {
            let source = reference.placement_source.as_ref()?;
            let guid = source.occurrence_guid.as_ref()?;
            Some((reference.id.clone(), guid.as_str().to_owned()))
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut insertion_keys = external.clone();
    let types = namespace
        .arena_iter_as_for_decode::<crate::records::entity_header::SegmentType>(ctx, "design_types")
        .collect::<Result<Vec<_>, _>>()?;
    let mut complete_scopes = CompleteJointScopes::new(&types);
    for scope in namespace
        .arena_iter_as_for_decode::<crate::records::feature::scope::DesignParameterScope>(
            ctx,
            "design_parameter_scopes",
        )
    {
        let scope = scope?;
        if let Some(construction) = scope.component_insert_construction() {
            if let (Some(key), Some(stream)) = (
                &construction.occurrence_key,
                crate::ids::native_stream(&scope.id),
            ) {
                insertion_keys.insert(scope.id.clone(), key.value.as_str().to_owned());
                if let Some(reference) =
                    crate::xref::component_insert_reference(&references, stream, construction)
                {
                    insertion_keys.insert(reference.id.clone(), key.value.as_str().to_owned());
                }
            }
        }
        complete_scopes.add(scope);
    }
    let children = joint_children(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        &carriers,
        member_roots,
        None,
    );
    let complete_children = joint_children(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        &external,
        member_roots,
        Some(children.clone()),
    );
    let root_keys = ir
        .model
        .occurrences
        .iter()
        .filter_map(|occurrence| {
            let native = occurrence.native_ref.as_ref()?.as_str();
            let key = insertion_keys
                .get(native)
                .or_else(|| carriers.get(native))?;
            Some((occurrence.id.clone(), key.to_ascii_lowercase()))
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    for joint in joints.iter_mut() {
        let binding_prefix = format!("joint {}: linked assembly member", joint.id);
        losses.retain(|note| {
            note.code != F3dLossCode::AssemblyLinkedMemberUnjoined.kind()
                || !note.message.contains(&binding_prefix)
        });
        for connector in &mut joint.connectors {
            bind_linked_operand(
                &mut connector.operand,
                joint.id.as_str(),
                linked_assets,
                &root_keys,
                &complete_children,
                losses,
            );
        }
    }
    rebind_joints(
        &mut JointRows {
            occurrences: &ir.model.occurrences,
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

pub(crate) fn bind_linked_operand(
    operand: &mut crate::records::feature::scope_joint::Operand,
    joint: &str,
    assets: &std::collections::BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>,
    root_keys: &std::collections::BTreeMap<cadmpeg_ir::ids::OccurrenceId, String>,
    children: &JointChildren<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let OperandContainer::External {
        document: Some(document),
    } = &operand.container
    else {
        return;
    };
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
        let mut selected = root;
        let mut complete = true;
        for key in &operand.subelements {
            match children.get(&(selected.clone(), key.to_ascii_lowercase())) {
                Some(Some(child)) => selected = child,
                _ => {
                    complete = false;
                    break;
                }
            }
        }
        if complete {
            candidates.insert(selected.clone());
        }
    }
    if candidates.len() == 1 {
        if let Some(occurrence) = candidates.into_iter().next() {
            operand.container = OperandContainer::Occurrence {
                occurrence,
                occurrence_path: Vec::new(),
            };
            operand.subelements.clear();
        }
    } else {
        losses.push(F3dLossCode::AssemblyLinkedMemberUnjoined.note(
            format!("joint {joint}: linked assembly member has no unique source occurrence under a decoded insertion; its asset and occurrence keys stay unjoined"),
        ));
    }
}

/// The scopes whose joints bind after decode.
struct CompleteJointScopes<'t> {
    types: &'t [crate::records::entity_header::SegmentType],
    types_by_stream:
        std::collections::HashMap<String, std::collections::HashMap<u64, (&'t str, u32)>>,
    ids: std::collections::BTreeSet<String>,
}

impl<'t> CompleteJointScopes<'t> {
    fn new(types: &'t [crate::records::entity_header::SegmentType]) -> Self {
        Self {
            types,
            types_by_stream: std::collections::HashMap::new(),
            ids: std::collections::BTreeSet::new(),
        }
    }

    fn add(&mut self, scope: crate::records::feature::scope::DesignParameterScope) {
        let Some(stream) = crate::ids::native_stream(&scope.id) else {
            return;
        };
        let types = self.types;
        let stream_types = self
            .types_by_stream
            .entry(stream.to_owned())
            .or_insert_with(|| {
                stream
                    .strip_prefix("f3d:")
                    .and_then(crate::ids::decode_identity_key_component)
                    .map(|entry| crate::design::decode::meta::stream_types_by_entity(types, &entry))
                    .unwrap_or_default()
            });
        if crate::design::decode::scopes::assembly_v3::joint_binds_after_merge(&scope, stream_types)
        {
            self.ids.insert(scope.id);
        }
    }
}

/// Map each `(parent, lowercased key)` to the child occurrence whose native
/// record `keys` names, through every member root above the parent. A key
/// shared by two children of one parent maps to `None`.
fn joint_children<'o>(
    definitions: &[cadmpeg_ir::products::ProductDefinition],
    occurrences: &'o [cadmpeg_ir::products::Occurrence],
    keys: &std::collections::BTreeMap<String, String>,
    member_roots: &std::collections::BTreeMap<
        cadmpeg_ir::ids::OccurrenceId,
        cadmpeg_ir::ids::OccurrenceId,
    >,
    base: Option<JointChildren<'o>>,
) -> JointChildren<'o> {
    let parents = crate::tree::parent_ids(definitions, occurrences);
    let mut children = base.unwrap_or_default();
    for occurrence in occurrences {
        let Some(key) = occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .and_then(|id| keys.get(id))
        else {
            continue;
        };
        let Some(parent) = parents.get(&occurrence.id) else {
            continue;
        };
        let mut parent = parent;
        for _ in 0..=member_roots.len() {
            children
                .entry((parent.clone(), key.to_ascii_lowercase()))
                .and_modify(|selected| *selected = None)
                .or_insert(Some(&occurrence.id));
            let Some(outer) = member_roots.get(parent) else {
                break;
            };
            parent = outer;
        }
    }
    children
}

/// The rows that joint rebinding reads and rewrites.
pub(crate) struct JointRows<'a> {
    pub(crate) occurrences: &'a [cadmpeg_ir::products::Occurrence],
    pub(crate) joints: &'a mut Vec<ScopeJoint>,
}

pub(crate) fn rebind_joints(
    model: &mut JointRows<'_>,
    children: &JointChildren<'_>,
    complete_children: &JointChildren<'_>,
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
    for joint in model.joints.iter_mut() {
        let joint_id = joint.id.clone();
        if complete_scopes.contains(&joint.scope) && !joint.has_native_connector() {
            if !retain_complete_joint(joint, complete_children, &instances, mode, losses) {
                refused.insert(joint_id.clone());
            }
            continue;
        }
        if mode == JointRebind::CompleteScopes {
            continue;
        }
        for connector in &mut joint.connectors {
            let operand = &mut connector.operand;
            // An operand that already names a nested document path is not
            // rebound: its path is relative to the current container.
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
            let mut selected = occurrence;
            let mut consumed = 0;
            let mut ambiguous = false;
            for key in &operand.subelements {
                match children.get(&(selected.clone(), key.to_ascii_lowercase())) {
                    Some(Some(child)) => {
                        selected = child;
                        consumed += 1;
                    }
                    Some(None) => {
                        ambiguous = true;
                        losses.push(F3dLossCode::AssemblyOperandDescentAmbiguous.note(format!(
                            "joint {joint_id}: operand descent key {key} selects multiple merged child occurrences; the operand is unchanged"
                        )));
                        break;
                    }
                    None => break,
                }
            }
            if consumed != 0 && !ambiguous {
                operand.container = OperandContainer::Occurrence {
                    occurrence: selected.clone(),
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

pub(crate) type JointChildren<'a> = std::collections::BTreeMap<
    (cadmpeg_ir::ids::OccurrenceId, String),
    Option<&'a cadmpeg_ir::ids::OccurrenceId>,
>;

pub(crate) fn retain_complete_joint(
    joint: &mut ScopeJoint,
    children: &JointChildren<'_>,
    instances: &std::collections::BTreeSet<&cadmpeg_ir::ids::OccurrenceId>,
    mode: JointRebind,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> bool {
    let mut descended = joint.clone();
    if complete_joint_descent(&mut descended, children, instances) {
        *joint = descended;
        return true;
    }
    if mode == JointRebind::CompleteScopes {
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
    if mode == JointRebind::CompleteScopes || has_qualified_external_operands(joint, instances) {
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

fn has_qualified_external_operands(
    joint: &ScopeJoint,
    instances: &std::collections::BTreeSet<&cadmpeg_ir::ids::OccurrenceId>,
) -> bool {
    let mut external = false;
    joint
        .connectors
        .iter()
        .all(|connector| match &connector.operand.container {
            OperandContainer::Root => true,
            OperandContainer::Occurrence { occurrence, .. } => instances.contains(occurrence),
            OperandContainer::External { document } => {
                external = true;
                document.is_some()
            }
        })
        && external
}

/// Move each occurrence operand to the occurrence that `descend` selects from
/// its keyed subelements. `descend` also returns the count of the keys that it
/// consumed; the remaining keys become the nested occurrence path.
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

/// Descend each occurrence operand through keyed children to an occurrence
/// that has none, and keep its remaining keys as the nested occurrence path
/// inside that occurrence's document.
fn nest_residual_descent(
    joint: &mut ScopeJoint,
    children: &JointChildren<'_>,
    instances: &std::collections::BTreeSet<&cadmpeg_ir::ids::OccurrenceId>,
) -> bool {
    descend_occurrence_operands(joint, instances, |occurrence, keys| {
        let mut selected = occurrence;
        let mut consumed = 0;
        for key in keys {
            match children.get(&(selected.clone(), key.to_ascii_lowercase())) {
                Some(Some(child)) => {
                    selected = child;
                    consumed += 1;
                }
                Some(None) => return None,
                None => break,
            }
        }
        if children.keys().any(|(parent, _)| parent == selected) {
            return None;
        }
        Some((selected.clone(), consumed))
    })
}

fn complete_joint_descent(
    joint: &mut ScopeJoint,
    children: &JointChildren<'_>,
    instances: &std::collections::BTreeSet<&cadmpeg_ir::ids::OccurrenceId>,
) -> bool {
    descend_occurrence_operands(joint, instances, |occurrence, keys| {
        let selected = keys.iter().try_fold(occurrence, |selected, key| {
            children
                .get(&(selected.clone(), key.to_ascii_lowercase()))
                .copied()
                .flatten()
        })?;
        Some((selected.clone(), keys.len()))
    })
}
