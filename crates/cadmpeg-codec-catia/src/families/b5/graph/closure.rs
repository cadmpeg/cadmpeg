// SPDX-License-Identifier: Apache-2.0
//! Geometry records that surfaces need from every object run of a stream.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

use super::B5Record;
use crate::families::object_frames::{object_stream_frames, object_stream_run_ranges, ObjectFrame};

/// The surface records that a set of faces names, with every geometry record
/// that they reference.
pub(in crate::families) struct SurfaceClosure {
    /// Each requested tag and the surface that it names.
    pub(in crate::families) bindings: Vec<(u32, u32)>,
    /// The frames of the records, in stream order.
    pub(in crate::families) bytes: Vec<u8>,
}

/// Collect the geometry records of the surfaces and faces that `tags` name.
///
/// A record can reference a record of another object run. An id that two
/// frames state with different bytes names no record.
pub(in crate::families) fn surface_closure(
    stream: &[u8],
    tags: &HashSet<u32>,
) -> Option<SurfaceClosure> {
    let mut frames = HashMap::<u32, Option<ObjectFrame>>::new();
    let mut faces = Vec::new();
    for Range { start, end } in object_stream_run_ranges(stream) {
        for mut frame in object_stream_frames(&stream[start..end]) {
            frame.start += start;
            frame.end += start;
            if frame.family == 0xb5 && frame.class == 0x5f && tags.contains(&frame.object_id) {
                faces.push(frame);
            }
            if !is_surface_geometry(frame) {
                continue;
            }
            frames
                .entry(frame.object_id)
                .and_modify(|stored| {
                    if stored.is_some_and(|stored| {
                        stream[stored.start..stored.end] != stream[frame.start..frame.end]
                    }) {
                        *stored = None;
                    }
                })
                .or_insert(Some(frame));
        }
    }
    let mut bindings = super::face_surface_references_from_frames(stream, &faces);
    bindings.extend(tags.iter().map(|&tag| (tag, tag)));
    bindings.retain(|(_, surface)| frames.get(surface).is_some_and(Option::is_some));
    bindings.sort_unstable();
    bindings.dedup();
    let mut open = bindings
        .iter()
        .map(|&(_, surface)| surface)
        .collect::<Vec<_>>();
    let mut reached = HashSet::new();
    let mut ranges = BTreeSet::new();
    while let Some(object_id) = open.pop() {
        if !reached.insert(object_id) {
            continue;
        }
        let Some(frame) = frames.get(&object_id).copied().flatten() else {
            continue;
        };
        let Some(record) = super::record_from_frame(stream, &frame) else {
            continue;
        };
        ranges.insert((frame.start, frame.end));
        open.extend(references(&record));
    }
    let mut bytes = Vec::new();
    for (start, end) in ranges {
        bytes.extend_from_slice(&stream[start..end]);
    }
    (!bindings.is_empty()).then_some(SurfaceClosure { bindings, bytes })
}

fn is_surface_geometry(frame: ObjectFrame) -> bool {
    super::is_targeted_geometry_class(frame.family, frame.class)
        || frame.family == 0xb5 && frame.class == 0x3d
}

fn references(record: &B5Record) -> Vec<u32> {
    super::surface_alias_target(record).map_or_else(
        || super::record_references(record).collect(),
        |target| vec![target],
    )
}
