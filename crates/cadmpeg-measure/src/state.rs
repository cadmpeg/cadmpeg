// SPDX-License-Identifier: Apache-2.0
//! Measurement of a resolved design state.

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::CadIr;

use crate::report::BodyBox;
use crate::session::{body_boxes, MeasureError};

/// The document that measures `records`, the records of a resolved state of
/// `ir`: the records as its current geometry, under the tolerances of `ir`.
/// Every other part is empty.
///
/// [`Measurer`](crate::Measurer) reads the state's body, face, edge and
/// surface quantities from it, volumes included. The product structure and
/// the display state of `ir` are absent: no occurrence is selectable, a
/// selection of instances places each body once by its own transform, and a
/// body row's `visible` rests on the body record alone.
///
/// The call moves `records` and copies no part of the design of `ir`.
/// [`ResolvedStateView::into_records`](cadmpeg_ir::design::edit::state_view::ResolvedStateView::into_records)
/// gives the records of a state.
#[must_use]
pub fn state_document(ir: &CadIr, records: Topology) -> CadIr {
    let mut document = CadIr::empty();
    document.tolerances = ir.tolerances;
    document.geometry = records;
    document
}

/// The box of each body of `records`, the records of a resolved state of
/// `ir`, in the order of `records.bodies`, in millimetres.
///
/// The pass, its allowance, the readings and the errors are those of
/// [`body_boxes`], over [`state_document`]. The result has one entry for each
/// body the state holds.
///
/// Each box is in the space of the state's records with the state's
/// [`Body::transform`](cadmpeg_ir::topology::Body::transform) applied. An
/// occurrence placement moves no box, and neither does an entry of
/// [`ResolvedStateView::poses`](cadmpeg_ir::design::edit::state_view::ResolvedStateView::poses),
/// which replaces an occurrence placement. A reader that compares placed
/// instances composes those placements itself.
pub fn state_body_boxes(ir: &CadIr, records: Topology) -> Result<Vec<BodyBox>, MeasureError> {
    body_boxes(&state_document(ir, records))
}
