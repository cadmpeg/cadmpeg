// SPDX-License-Identifier: Apache-2.0
//! The operation forms needed to validate a feature's dependencies.

use super::selection::Picked;

#[derive(Debug)]
pub(super) enum End {
    Blind,
    ThroughAll,
    Datum,
    Face(Picked),
}

#[derive(Debug)]
pub(super) enum Operation {
    StoredGeometry,
    Variable,
    Sketch,
    OffsetPlane,
    Extrude { end: End },
    Revolve,
    Sweep,
    Helix,
    Fillet { edges: Picked },
    Chamfer { edges: Picked },
    Shell,
    Hole,
    Cut,
    Native,
}
