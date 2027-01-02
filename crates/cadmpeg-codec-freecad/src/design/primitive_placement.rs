// SPDX-License-Identifier: Apache-2.0
//! Primitive feature-local to document-model frame admission.

use crate::attachment::attachment_support;
use crate::native::names_support;
use crate::native::{property, stored_property, ObjectRecord, PropertyRecord};
use crate::product::ParentMap;
use cadmpeg_ir::transform::Transform;
use std::collections::{HashMap, HashSet};

pub(crate) fn resolve(
    object: &ObjectRecord,
    parents: &ParentMap<'_>,
    properties: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Option<Transform> {
    let owned = properties
        .get(object.id().as_str())
        .map_or(&[][..], Vec::as_slice);
    match crate::attachment::effective_map_mode_value(|name| property(owned, name)) {
        Some(Ok(mode)) if mode.0 <= crate::attachment::FLAT_FACE.0 => {}
        Some(_) => return None,
        None if attachment_support(&object.type_name, |name| property(owned, name))
            .is_some_and(|chosen| names_support(chosen.property)) =>
        {
            return None;
        }
        None => {}
    }
    let mut frame = read_frame(owned)?;
    let mut current = object.id().as_str();
    let mut seen = HashSet::new();
    while seen.insert(current) {
        let Some(parent) = parents.coordinate(current) else {
            return Some(frame);
        };
        let owned = properties.get(parent).map_or(&[][..], Vec::as_slice);
        let parent_frame = read_frame(owned)?;
        let Ok(composed) = parent_frame.compose(frame) else {
            return None;
        };
        frame = composed;
        current = parent;
    }
    None
}

fn read_frame(properties: &[&PropertyRecord]) -> Option<Transform> {
    stored_property(properties, "Placement")
        .and_then(crate::placement::placement_matrix_unreported)
        .map(crate::native::frame::FiniteFrame::transform)
}
