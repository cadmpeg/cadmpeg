// SPDX-License-Identifier: Apache-2.0
//! Primitive feature-local to document-model frame admission.

use super::property;
use crate::attachment::SUPPORT_NAMES;
use crate::native::{stored_property, ObjectRecord, PropertyRecord};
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
    if SUPPORT_NAMES
        .iter()
        .all(|name| property(owned, name).is_some())
    {
        return None;
    }
    if let Some(mode) = property(owned, "MapMode") {
        if !crate::attachment::map_mode_value(mode).is_ok_and(|mode| mode.0 <= 5) {
            return None;
        }
    } else if SUPPORT_NAMES
        .iter()
        .any(|name| property(owned, name).is_some_and(|p| p.links().iter().any(Option::is_some)))
    {
        return None;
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
