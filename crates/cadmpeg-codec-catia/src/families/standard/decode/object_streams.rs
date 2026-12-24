// SPDX-License-Identifier: Apache-2.0
//! The object runs of the logical streams of one file, read once for all the
//! standard populations of the file.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;

use crate::families::a5a8::records::{
    a5_freeform_curves_from_records, can_hold_freeform_curves, rolling_ball_limit_curve,
};
use crate::families::b5::graph::{face_surface_references_from_frames, object_stream_populations};
use crate::families::object_frames::{object_stream_frames, ObjectFrame};
use crate::nurbs::LaneRefusals;
use crate::wire::records::{consolidated_records_in_sources, ConsolidatedRecord, SourceExtent};

/// One object run with its frames.
pub(super) struct ObjectRun<'a> {
    pub(super) bytes: Cow<'a, [u8]>,
    pub(super) frames: Vec<ObjectFrame>,
    /// The id of each face and of the surface that it names.
    pub(super) face_surfaces: Vec<(u32, u32)>,
}

pub(super) struct ObjectStreams<'a> {
    pub(super) streams: Vec<&'a [u8]>,
    pub(super) runs: Vec<ObjectRun<'a>>,
    /// Object ids that more than one run holds.
    pub(super) repeated_ids: HashSet<u32>,
    /// Object ids whose records differ.
    pub(super) conflicting_ids: HashSet<u32>,
    /// The limit curves of the rolling-ball jets of the streams, then of the
    /// consolidated records of the file.
    pub(super) limit_curves: Vec<NurbsCurve>,
    /// What the reads of the streams refused.
    pub(super) stream_refusals: LaneRefusals,
    /// What the reads of the consolidated records refused.
    pub(super) record_refusals: LaneRefusals,
}

impl<'a> ObjectStreams<'a> {
    pub(super) fn read(
        streams: Vec<&'a [u8]>,
        data: &[u8],
        records: &[ConsolidatedRecord],
    ) -> Result<Self, CodecError> {
        let mut limit_curves = Vec::new();
        let mut stream_refusals = LaneRefusals::new();
        let mut runs = Vec::new();
        for &stream in &streams {
            if can_hold_freeform_curves(stream) {
                let whole = std::iter::once(std::iter::once(SourceExtent::whole(stream)));
                let records = consolidated_records_in_sources(stream, whole)?;
                add_limit_curves(&mut limit_curves, stream, &records, &mut stream_refusals);
            }
            for bytes in object_stream_populations(stream, &mut stream_refusals) {
                let frames = object_stream_frames(&bytes).collect::<Vec<_>>();
                let face_surfaces = face_surface_references_from_frames(&bytes, &frames);
                runs.push(ObjectRun {
                    bytes,
                    frames,
                    face_surfaces,
                });
            }
        }
        let mut record_refusals = LaneRefusals::new();
        add_limit_curves(&mut limit_curves, data, records, &mut record_refusals);
        let (repeated_ids, conflicting_ids) = shared_ids(&runs);
        Ok(Self {
            streams,
            runs,
            repeated_ids,
            conflicting_ids,
            limit_curves,
            stream_refusals,
            record_refusals,
        })
    }
}

/// The object ids that more than one run holds, and those whose records
/// differ.
fn shared_ids(runs: &[ObjectRun<'_>]) -> (HashSet<u32>, HashSet<u32>) {
    let mut objects = HashMap::<u32, (usize, &[u8])>::new();
    let mut repeated = HashSet::new();
    let mut conflicting = HashSet::new();
    for (index, run) in runs.iter().enumerate() {
        for frame in &run.frames {
            let bytes = &run.bytes[frame.start..frame.end];
            match objects.entry(frame.object_id) {
                Entry::Vacant(entry) => {
                    entry.insert((index, bytes));
                }
                Entry::Occupied(entry) => {
                    let (first_run, first) = *entry.get();
                    if first_run != index {
                        repeated.insert(frame.object_id);
                    }
                    if first != bytes {
                        conflicting.insert(frame.object_id);
                    }
                }
            }
        }
    }
    (repeated, conflicting)
}

fn add_limit_curves(
    curves: &mut Vec<NurbsCurve>,
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: &mut LaneRefusals,
) {
    for jet in a5_freeform_curves_from_records(data, records) {
        if jet.tail_flag_inferred {
            refusal.push_rolling_tail_flag_inferred(jet.pos);
        }
        for second_limit in [false, true] {
            let Some(geometry) = rolling_ball_limit_curve(&jet, second_limit, refusal) else {
                continue;
            };
            if !curves.contains(&geometry) {
                curves.push(geometry);
            }
        }
    }
}
