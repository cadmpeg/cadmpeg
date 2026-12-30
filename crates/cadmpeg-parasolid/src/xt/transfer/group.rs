// SPDX-License-Identifier: Apache-2.0
//! GROUP records and the node kinds of their members.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, BodyId};

use super::attribute::{owner_target_for_kind, TopologyPositions};
use super::extras::PrimaryExtras;
use crate::xt::identity::{XtProfiles, XtScopeRole};
use crate::xt::node_kind::NodeKind;
use crate::xt::topology::Graph;

pub(crate) const GROUP_ATTRIBUTE: &str = "XT_GROUP";

pub(crate) const GROUP_MEMBER_ATTRIBUTE: &str = "XT_GROUP_MEMBER";

pub(crate) struct GroupFact {
    pub(crate) node_id: u32,
    pub(crate) kind: u8,
    pub(crate) pos: usize,
    pub(crate) members: Vec<(u32, Option<NodeKind>)>,
}

/// The GROUP records of one transmit stream.
pub struct StreamGroups {
    /// Global ordinal of the stream.
    pub ordinal: usize,
    pub(crate) groups: Vec<GroupFact>,
}

/// Resolves the member owner kinds of the GROUP records one stream states.
#[must_use]
pub fn stream_groups(graph: &Graph, ordinal: usize, extras: &PrimaryExtras) -> StreamGroups {
    let kinds: BTreeMap<u32, NodeKind> = graph
        .nodes()
        .map(|node| (node.xmt(), node.kind()))
        .collect();
    StreamGroups {
        ordinal,
        groups: extras
            .groups
            .iter()
            .map(|group| GroupFact {
                node_id: group.node_id,
                kind: group.kind,
                pos: group.pos,
                members: group
                    .members
                    .iter()
                    .map(|owner| (*owner, kinds.get(owner).copied()))
                    .collect(),
            })
            .collect(),
    }
}

/// Retains the GROUP records of every stream as source attributes.
///
/// `labels` names the identity label of each stream ordinal. A group yields a
/// document attribute with its node identity, type, and member count; each
/// member yields one attribute per resolved owner entity, or a document
/// attribute with the owner identity when no owner resolves. `decomposed`
/// maps each replaced compound body to its derived region bodies.
///
/// # Errors
///
/// Returns [`CodecError`] when an identity cannot be minted.
pub fn attach_groups(
    ir: &mut CadIr,
    profiles: XtProfiles<'_>,
    labels: &BTreeMap<usize, String>,
    streams: Vec<StreamGroups>,
    decomposed: &BTreeMap<BodyId, Vec<BodyId>>,
) -> Result<(), CodecError> {
    let format = profiles.identity.format();
    let mint = |key: String| {
        AttributeId::mint(key)
            .map_err(|error| CodecError::malformed(format!("XT group identity: {error}")))
    };
    let positions = TopologyPositions::default();
    let mut attributes = Vec::new();
    for stream in streams {
        let label = labels.get(&stream.ordinal).map_or("", String::as_str);
        let scope = profiles
            .identity
            .scope(XtScopeRole::Stream(stream.ordinal))?;
        for group in &stream.groups {
            let members = i64::try_from(group.members.len())
                .map_err(|_| CodecError::malformed("XT group member count exceeds i64"))?;
            attributes.push(SourceAttribute {
                values: vec![
                    Some(AttributeValue::Integer(i64::from(group.node_id))),
                    Some(AttributeValue::Integer(i64::from(group.kind))),
                    Some(AttributeValue::Integer(members)),
                ],
                ..SourceAttribute::new(
                    mint(format!("{format}:xt:group#{label}-{}", group.pos))?,
                    AttributeTarget::Document.into(),
                    GROUP_ATTRIBUTE.to_owned(),
                )
            });
            for (member_index, (owner, kind)) in group.members.iter().enumerate() {
                let targets = match kind {
                    Some(kind) => owner_target_for_kind(
                        ir, &positions, &scope, profiles, *kind, *owner, decomposed,
                    )?,
                    None => Vec::new(),
                };
                if targets.is_empty() {
                    attributes.push(SourceAttribute {
                        values: vec![
                            Some(AttributeValue::Integer(i64::from(group.node_id))),
                            Some(AttributeValue::Integer(i64::from(group.kind))),
                            Some(AttributeValue::Integer(i64::from(*owner))),
                        ],
                        ..SourceAttribute::new(
                            mint(format!(
                                "{format}:xt:group-member#{label}-{}-{member_index}",
                                group.pos
                            ))?,
                            AttributeTarget::Document.into(),
                            GROUP_MEMBER_ATTRIBUTE.to_owned(),
                        )
                    });
                    continue;
                }
                for (position, target) in targets.iter().enumerate() {
                    let key = if targets.len() == 1 {
                        format!("{member_index}")
                    } else {
                        format!("{member_index}-{position}")
                    };
                    attributes.push(SourceAttribute {
                        values: vec![
                            Some(AttributeValue::Integer(i64::from(group.node_id))),
                            Some(AttributeValue::Integer(i64::from(group.kind))),
                        ],
                        ..SourceAttribute::new(
                            mint(format!(
                                "{format}:xt:group-member#{label}-{}-{key}",
                                group.pos
                            ))?,
                            target.clone().into(),
                            GROUP_MEMBER_ATTRIBUTE.to_owned(),
                        )
                    });
                }
            }
        }
    }
    ir.model.attributes.extend(attributes);
    Ok(())
}

#[cfg(test)]
mod tests;
