// SPDX-License-Identifier: Apache-2.0
//! The feature tree of a part as one ordered timeline (§5.2).
//!
//! Each feature node of the Keywords tree is a member, in regeneration order:
//! a node's nested nodes (an absorbed sketch) precede it. A `FeatureManager`
//! folder is a `Folder` over the run of its members; the run holds the nodes
//! nested under each of its nodes, so the folder node's children are the
//! nodes of the run that no other node of the run holds. The other tree nodes
//! (annotations, lights, body folders, the equations folder) have no design
//! meaning, so neither they nor the nodes under them are members; the origin
//! is a datum feature (§6.2). A feature node under such a node is listed, so
//! that a loss names it.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::Folder;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::native::native_record_id;

use crate::classification::TreeNodeRole;
use crate::history::classify::{HistoryMetadata, HistoryRoles, PrincipalPlanes};
use crate::history::project::neutral_feature_id;
use crate::records::{self, FeatureHistory};

#[derive(Default, Clone)]
pub(super) struct Timeline {
    pub(super) features: Vec<Feature>,
    pub(super) folders: Vec<Folder>,
    pub(super) unplaced_folders: Vec<(String, String)>,
    pub(super) features_by_record: HashMap<String, FeatureId>,
    pub(super) equation_records: HashSet<String>,
    pub(super) skipped: Vec<(String, FeatureId)>,
    pub(super) grouped: HashSet<FeatureId>,
    /// The first Origin feature, and those after it, which an inserted part brings.
    pub(super) origin: Option<FeatureId>,
    pub(super) further_origins: Vec<(FeatureId, Option<String>)>,
}

enum Step<'a> {
    Enter(&'a records::Feature),
    Emit(&'a records::Feature, bool),
    CloseFolder {
        first: usize,
        feature: &'a records::Feature,
    },
}

struct NativeTree<'a> {
    roots: Vec<&'a records::Feature>,
    children: HashMap<&'a str, Vec<&'a records::Feature>>,
}

impl<'a> NativeTree<'a> {
    fn new(features: &'a [records::Feature]) -> Self {
        let mut tree = Self {
            roots: Vec::new(),
            children: HashMap::new(),
        };
        for feature in features {
            match feature.tree_parent_record_id() {
                Some(parent) => tree.children.entry(parent).or_default().push(feature),
                None => tree.roots.push(feature),
            }
        }
        tree.roots.sort_by_key(|feature| feature.ordinal);
        for children in tree.children.values_mut() {
            children.sort_by_key(|feature| feature.ordinal);
        }
        tree
    }
}

enum NodeKind {
    Skip,
    Folder,
    Origin,
    Equations,
    Feature,
}

fn node_kind(
    feature: &records::Feature,
    metadata: &HistoryMetadata<'_>,
    roles: &HistoryRoles<'_>,
) -> NodeKind {
    if metadata.contains(feature) {
        return NodeKind::Skip;
    }
    match roles.role(feature) {
        Some(TreeNodeRole::FeatureFolder) => NodeKind::Folder,
        Some(TreeNodeRole::ModelOrigin) => NodeKind::Origin,
        Some(TreeNodeRole::Equations) => NodeKind::Equations,
        Some(_) => NodeKind::Skip,
        None => NodeKind::Feature,
    }
}

pub(super) fn has_members(histories: &[FeatureHistory]) -> bool {
    histories.iter().any(|history| {
        let metadata = HistoryMetadata::new(&history.features);
        let roles = HistoryRoles::new(&history.features);
        let NativeTree { roots, children } = NativeTree::new(&history.features);
        let mut pending = roots;
        while let Some(feature) = pending.pop() {
            match node_kind(feature, &metadata, &roles) {
                NodeKind::Folder => pending.extend(
                    children
                        .get(feature.id.as_str())
                        .into_iter()
                        .flatten()
                        .copied(),
                ),
                NodeKind::Origin | NodeKind::Feature => return true,
                NodeKind::Skip | NodeKind::Equations => {}
            }
        }
        false
    })
}

pub(super) fn timeline(histories: &[FeatureHistory]) -> Result<Timeline, CodecError> {
    let mut timeline = Timeline::default();
    let mut emitted = HashSet::new();
    for history in histories {
        let metadata = HistoryMetadata::new(&history.features);
        let roles = HistoryRoles::new(&history.features);
        let principal_planes = PrincipalPlanes::new(&history.features);
        let NativeTree { roots, children } = NativeTree::new(&history.features);
        let mut stack = roots
            .iter()
            .rev()
            .map(|root| Step::Enter(root))
            .collect::<Vec<_>>();
        while let Some(step) = stack.pop() {
            match step {
                Step::Enter(feature) => {
                    let nested = children.get(feature.id.as_str());
                    let nested = nested.map(Vec::as_slice).unwrap_or_default();
                    match node_kind(feature, &metadata, &roles) {
                        NodeKind::Folder => {
                            stack.push(Step::CloseFolder {
                                first: timeline.features.len(),
                                feature,
                            });
                        }
                        NodeKind::Origin => {
                            stack.push(Step::Emit(feature, true));
                        }
                        NodeKind::Equations => {
                            timeline.equation_records.insert(feature.id.clone());
                            continue;
                        }
                        NodeKind::Skip => {
                            skip(nested, &children, &metadata, &roles, &mut timeline)?;
                            continue;
                        }
                        NodeKind::Feature => stack.push(Step::Emit(feature, false)),
                    }
                    stack.extend(nested.iter().rev().map(|child| Step::Enter(child)));
                }
                Step::Emit(feature, origin) => {
                    if !emitted.insert(feature.id.as_str()) {
                        continue;
                    }
                    let id = neutral_feature_id(&feature.id)?;
                    let name = (!feature.name.is_empty()).then(|| feature.name.clone());
                    let operation = match (&timeline.origin, origin) {
                        (_, false) => super::operation::operation(
                            feature,
                            &history.features,
                            &principal_planes,
                        ),
                        (None, true) => {
                            timeline.origin = Some(id.clone());
                            super::operation::origin()
                        }
                        (Some(first), true) => {
                            let on_first = super::operation::further_origin(first.clone());
                            timeline.further_origins.push((id.clone(), name.clone()));
                            on_first
                        }
                    };
                    timeline
                        .features_by_record
                        .insert(feature.id.clone(), id.clone());
                    timeline.features.push(Feature {
                        name,
                        suppressed: Some(Dimension::Literal(feature.suppressed)),
                        native_ref: native_record_id(feature.id.clone()),
                        ..Feature::new(id, FeatureDefinition::new(operation))
                    });
                }
                Step::CloseFolder { first, feature } => {
                    if first == timeline.features.len() {
                        if !feature.name.ends_with("___EndTag___") {
                            timeline
                                .unplaced_folders
                                .push((feature.id.clone(), feature.name.clone()));
                        }
                        continue;
                    }
                    let Some(last) = timeline.features.len().checked_sub(1_usize) else {
                        continue;
                    };
                    let index = |at: usize| {
                        u32::try_from(at).map_err(|_| {
                            CodecError::malformed("SLDPRT timeline member index exceeds u32")
                        })
                    };
                    timeline.folders.push(Folder {
                        name: (!feature.name.is_empty()).then(|| feature.name.clone()),
                        ..Folder::new(index(first)?, index(last)?)
                    });
                }
            }
        }
    }
    Ok(timeline)
}

fn skip<'a>(
    nested: &[&'a records::Feature],
    children: &HashMap<&str, Vec<&'a records::Feature>>,
    metadata: &HistoryMetadata<'_>,
    roles: &HistoryRoles<'_>,
    timeline: &mut Timeline,
) -> Result<(), CodecError> {
    let mut stack = nested.iter().rev().copied().collect::<Vec<_>>();
    while let Some(feature) = stack.pop() {
        if matches!(node_kind(feature, metadata, roles), NodeKind::Feature) {
            timeline
                .skipped
                .push((feature.id.clone(), neutral_feature_id(&feature.id)?));
        }
        if let Some(nested) = children.get(feature.id.as_str()) {
            stack.extend(nested.iter().rev().copied());
        }
    }
    Ok(())
}
