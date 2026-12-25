// SPDX-License-Identifier: Apache-2.0
//! Chart limits that the loops of a standard face state.

use crate::families::b2::counted_owner_tail::{ChartLimits, CountedOwnerTail};
use crate::families::b2::records::b2_counted_owner_payload;
use crate::families::consolidated::allocation::AllocationJournal;
use crate::families::consolidated::owner_closure::counted_face_references;
use crate::families::knot_lane::KnotLane;
use crate::wire::bytes::allocation_reference;
use crate::wire::records::{ConsolidatedRecord, SourceExtent};

/// Largest distance past a stored limit that does not extend the limit.
const LIMIT_EXCESS_MM: f64 = 1.0e-6;

/// The limits of the loops of one face on the axes of the native chart of its
/// surface.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families::freeform) struct LoopChart {
    loops: Vec<[ChartLimits; 2]>,
    /// The part of the chart that an offset of the surface states.
    window: Option<[[f64; 2]; 2]>,
}

impl LoopChart {
    /// Read the loops that the class-`5f` record `face` names. A loop without
    /// stated limits adds nothing.
    pub(super) fn of_face(
        data: &[u8],
        sources: &[Vec<SourceExtent>],
        journal: &AllocationJournal<'_>,
        face_index: usize,
        face: &ConsolidatedRecord,
    ) -> Option<Self> {
        let payload = face.payload_bytes(data, sources)?;
        let lane = counted_face_references(&payload)?.owner_lane;
        let mut at = lane.start;
        let mut loops = Vec::new();
        while at < lane.end {
            let owner =
                journal.resolve_reference(face_index, allocation_reference(&payload, &mut at)?)?;
            loops.extend(
                owner
                    .payload_bytes(data, sources)
                    .and_then(|payload| loop_limits(&payload)),
            );
        }
        (!loops.is_empty()).then_some(Self {
            loops,
            window: None,
        })
    }

    /// `chart` for the support of an offset that covers `window`.
    pub(super) fn with_window(chart: Option<&Self>, window: [[f64; 2]; 2]) -> Self {
        Self {
            loops: chart.map_or_else(Vec::new, |chart| chart.loops.clone()),
            window: Some(window),
        }
    }

    /// Whether every limit on `axis` counts from the first active knot.
    pub(super) fn counts_from_the_first_knot(&self, axis: usize) -> bool {
        self.loops
            .iter()
            .all(|limits| limits[axis].ordinals == [1, 1])
    }

    /// The range that the loops and the window span on `axis`. `lane` holds the
    /// knots of the axis. An axis without a lane has one span with a zero origin.
    pub(super) fn range(&self, axis: usize, lane: Option<&KnotLane>) -> Option<[f64; 2]> {
        let stated = self.loops.iter().filter_map(|limits| {
            let ChartLimits { ordinals, offsets } = limits[axis];
            match lane {
                Some(lane) => lane.limits(ordinals, offsets),
                None => (ordinals == [1, 1] && offsets[0] < offsets[1]).then_some(offsets),
            }
        });
        let window = self.window.and_then(|window| {
            let [lower, upper] = window[axis];
            let Some(lane) = lane else {
                return Some([lower, upper]);
            };
            let (first, last) = (*lane.knots.first()?, *lane.knots.last()?);
            Some([lower.clamp(first, last), upper.clamp(first, last)])
        });
        stated
            .chain(window)
            .reduce(|[low, high], [lower, upper]| [low.min(lower), high.max(upper)])
    }
}

/// The chart limits that the class-`62` loop `payload` states.
fn loop_limits(payload: &[u8]) -> Option<[ChartLimits; 2]> {
    let mut at = 1;
    for _ in b2_counted_owner_payload(payload)? {
        allocation_reference(payload, &mut at)?;
    }
    CountedOwnerTail::new(payload.get(at..)?.to_vec())?.chart_limits()
}

/// `limits` of the chart axis `axis`, extended to the loops of `chart` that
/// pass them. `lane` holds the knots of the axis.
pub(super) fn extended(
    chart: Option<&LoopChart>,
    axis: usize,
    [lower, upper]: [f64; 2],
    lane: Option<&KnotLane>,
) -> [f64; 2] {
    let Some([low, high]) = chart.and_then(|chart| chart.range(axis, lane)) else {
        return [lower, upper];
    };
    [
        if low < lower - LIMIT_EXCESS_MM {
            low
        } else {
            lower
        },
        if high > upper + LIMIT_EXCESS_MM {
            high
        } else {
            upper
        },
    ]
}
