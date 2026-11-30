use super::{BTreeMap, BodyId, BodyOperand, BodyWriterHistory, Definition, FeatureId};

/// Identity namespace used to prove that two Boolean selections are disjoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FeatureBodyIdentity {
    Segment(u32),
    OffsetStore(String),
}

pub(super) fn offset_store_identity(data_block: &str) -> Option<&str> {
    data_block
        .strip_prefix("nx:om-data-blocks-")
        .and_then(|data_block| data_block.split_once(":block#"))
        .map(|(store, _)| store)
}

pub(super) enum FeatureBodySelection {
    Native(String),
    Local {
        bodies: Vec<String>,
        native: String,
        identity_keys: Vec<FeatureBodyIdentity>,
    },
    Resolved {
        bodies: Vec<(String, BodyId)>,
        native: String,
        identity_keys: Vec<FeatureBodyIdentity>,
    },
}

impl FeatureBodySelection {
    pub(super) fn into_operand(self) -> BodyOperand {
        match self {
            Self::Native(native) => BodyOperand::Native(native),
            Self::Local { bodies, native, .. } => BodyOperand::local(bodies, native),
            Self::Resolved { bodies, native, .. } => BodyOperand::resolved(bodies, native),
        }
    }

    fn into_native(self) -> BodyOperand {
        let (Self::Native(native) | Self::Local { native, .. } | Self::Resolved { native, .. }) =
            self;
        BodyOperand::Native(native)
    }
}

/// The record of the body object a segment alias root names.
fn body_object(root: u32) -> String {
    format!("nx:om-body-object#{root}")
}

/// The records and current bodies of `roots`, where each root names one
/// current body and no two name the same one.
fn resolved_bodies(
    roots: &[u32],
    bodies_by_object_index: &BTreeMap<u32, Vec<BodyId>>,
) -> Option<Vec<(String, BodyId)>> {
    let mut resolved = Vec::<(String, BodyId)>::new();
    for root in roots {
        let [body] = bodies_by_object_index.get(root)?.as_slice() else {
            return None;
        };
        if resolved.iter().any(|(_, known)| known == body) {
            return None;
        }
        resolved.push((body_object(*root), body.clone()));
    }
    Some(resolved)
}

/// Resolve a complete object-index selection only when every alias root owns one
/// decoded body image. Retain the complete feature-input-local identities when
/// current topology cannot represent a consumed historical body. An offset-store
/// selection uses the exact data-block identities from its feature-history
/// section. A complete operation-local offset-store map takes precedence over
/// a segment alias with the same integer; mixed namespace coverage remains
/// native.
pub(super) fn feature_body_selection(
    object_indices: &[u32],
    body_alias_roots: &BTreeMap<u32, u32>,
    bodies_by_object_index: &BTreeMap<u32, Vec<BodyId>>,
    native: String,
) -> FeatureBodySelection {
    feature_body_selection_with_offset_blocks(
        object_indices,
        body_alias_roots,
        &BTreeMap::new(),
        bodies_by_object_index,
        native,
    )
}

pub(super) fn feature_body_selection_with_offset_blocks(
    object_indices: &[u32],
    body_alias_roots: &BTreeMap<u32, u32>,
    offset_store_body_blocks: &BTreeMap<u32, String>,
    bodies_by_object_index: &BTreeMap<u32, Vec<BodyId>>,
    native: String,
) -> FeatureBodySelection {
    let mut roots = Vec::new();
    let mut offset_blocks: Vec<&String> = Vec::new();
    for index in object_indices {
        match (
            body_alias_roots.get(index),
            offset_store_body_blocks.get(index),
        ) {
            (Some(_), Some(data_block)) => {
                if !offset_blocks.contains(&data_block) {
                    offset_blocks.push(data_block);
                }
            }
            (Some(root), None) => {
                if !roots.contains(root) {
                    roots.push(*root);
                }
            }
            (None, Some(data_block)) => {
                if !offset_blocks.contains(&data_block) {
                    offset_blocks.push(data_block);
                }
            }
            (None, None) => {
                return FeatureBodySelection::Native(native);
            }
        }
    }
    if !roots.is_empty() && !offset_blocks.is_empty() {
        return FeatureBodySelection::Native(native);
    }
    let offset_store = offset_blocks
        .first()
        .and_then(|block| offset_store_identity(block));
    if !offset_blocks.is_empty()
        && (offset_store.is_none()
            || offset_blocks
                .iter()
                .any(|block| offset_store_identity(block) != offset_store))
    {
        return FeatureBodySelection::Native(native);
    }
    if !offset_blocks.is_empty() {
        let mut bodies = Vec::new();
        let mut identity_keys = Vec::new();
        for block in offset_blocks {
            bodies.push(block.clone());
            identity_keys.push(FeatureBodyIdentity::OffsetStore(block.clone()));
        }
        return FeatureBodySelection::Local {
            bodies,
            native,
            identity_keys,
        };
    }
    let identity_keys = roots
        .iter()
        .copied()
        .map(FeatureBodyIdentity::Segment)
        .collect();
    match resolved_bodies(&roots, bodies_by_object_index) {
        Some(bodies) => FeatureBodySelection::Resolved {
            bodies,
            native,
            identity_keys,
        },
        None => FeatureBodySelection::Local {
            bodies: roots.into_iter().map(body_object).collect(),
            native,
            identity_keys,
        },
    }
}

/// Resolve one complete body set when possible. Otherwise retain every exact
/// input-local object identity. A body set needs no cross-role disjointness
/// proof, so an identity outside the segment alias table remains its own root.
pub(super) fn feature_body_set_selection(
    object_indices: &[u32],
    body_alias_roots: &BTreeMap<u32, u32>,
    bodies_by_object_index: &BTreeMap<u32, Vec<BodyId>>,
    native: String,
) -> BodyOperand {
    let mut roots = Vec::new();
    for index in object_indices {
        let root = body_alias_roots.get(index).copied().unwrap_or(*index);
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    match resolved_bodies(&roots, bodies_by_object_index) {
        Some(bodies) => BodyOperand::resolved(bodies, native),
        None => BodyOperand::local(roots.into_iter().map(body_object).collect(), native),
    }
}

pub(super) fn atomic_disjoint_body_selections(
    left: FeatureBodySelection,
    right: FeatureBodySelection,
) -> (BodyOperand, BodyOperand) {
    let complete = match (&left, &right) {
        (
            FeatureBodySelection::Local {
                identity_keys: left,
                ..
            }
            | FeatureBodySelection::Resolved {
                identity_keys: left,
                ..
            },
            FeatureBodySelection::Local {
                identity_keys: right,
                ..
            }
            | FeatureBodySelection::Resolved {
                identity_keys: right,
                ..
            },
        ) => {
            let same_namespace =
                left.first()
                    .zip(right.first())
                    .is_none_or(|(left, right)| match (left, right) {
                        (FeatureBodyIdentity::Segment(_), FeatureBodyIdentity::Segment(_)) => true,
                        (
                            FeatureBodyIdentity::OffsetStore(left),
                            FeatureBodyIdentity::OffsetStore(right),
                        ) => offset_store_identity(left) == offset_store_identity(right),
                        _ => false,
                    });
            same_namespace && !left.iter().any(|key| right.contains(key))
        }
        _ => false,
    };
    if complete {
        (left.into_operand(), right.into_operand())
    } else {
        (left.into_native(), right.into_native())
    }
}

/// Resolve one Boolean participant through the namespace selected by the
/// complete Boolean definition. Native integer identity is used only when the
/// definition did not establish one exact offset-store selection.
pub(super) fn boolean_participant_writer<'a>(
    operand: &BodyOperand,
    object_index: u32,
    offset_store_body_blocks: Option<&BTreeMap<u32, String>>,
    body_alias_roots: &BTreeMap<u32, u32>,
    history: &'a BodyWriterHistory,
) -> Option<&'a FeatureId> {
    let offset_store_selection = matches!(
        operand,
        BodyOperand::Local { bodies, .. }
            if !bodies.is_empty()
                && bodies
                    .iter()
                    .all(|body| offset_store_identity(body).is_some())
    );
    if offset_store_selection {
        return offset_store_body_blocks
            .and_then(|blocks| blocks.get(&object_index))
            .and_then(|data_block| history.offset_store_writer(data_block));
    }
    history.native_writer(
        body_alias_roots
            .get(&object_index)
            .copied()
            .unwrap_or(object_index),
    )
}

/// Register a Boolean's target in the namespace established by its complete
/// target selection. An offset-store target must not create a native writer
/// for the same integer object index.
pub(super) fn boolean_target_writer(
    definition: &Definition,
    native_body: u32,
) -> (Option<u32>, Option<&str>) {
    if let Definition::Combine {
        target: BodyOperand::Local { bodies, .. },
        ..
    } = definition
    {
        if let [body] = bodies.as_slice() {
            if offset_store_identity(body).is_some() {
                return (None, Some(body.as_str()));
            }
        }
    }
    (Some(native_body), None)
}

pub(super) fn boolean_target_output(definition: Option<&Definition>) -> Option<&BodyId> {
    match definition? {
        Definition::Combine {
            target: BodyOperand::Resolved { bodies, .. },
            ..
        } => bodies.first().map(|(_, body)| body),
        _ => None,
    }
}
