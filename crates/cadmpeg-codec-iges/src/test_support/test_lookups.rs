// SPDX-License-Identifier: Apache-2.0
//! Lookups in the neutral topology of a decode. Each one panics when the model
//! does not hold what it names.

use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::topology::{Coedge, Face, Loop, LoopBoundaryRole};
use cadmpeg_ir::CadIr;

#[track_caller]
pub(crate) fn curve_by_id<'a>(ir: &'a CadIr, id: &str) -> &'a Curve {
    ir.geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == id)
        .unwrap_or_else(|| panic!("no curve {id}"))
}

#[track_caller]
pub(crate) fn face_by_id<'a>(ir: &'a CadIr, id: &str) -> &'a Face {
    ir.geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == id)
        .unwrap_or_else(|| panic!("no face {id}"))
}

#[track_caller]
pub(crate) fn coedge_by_id<'a>(ir: &'a CadIr, id: &str) -> &'a Coedge {
    ir.geometry
        .coedges
        .iter()
        .find(|coedge| coedge.id.as_str() == id)
        .unwrap_or_else(|| panic!("no coedge {id}"))
}

/// The first loop that `face` states.
#[track_caller]
pub(crate) fn first_loop<'a>(ir: &'a CadIr, face: &Face) -> &'a Loop {
    ir.geometry
        .loops
        .iter()
        .find(|loop_| Some(&loop_.id) == face.loops.stated().next())
        .unwrap_or_else(|| panic!("no first loop of {}", face.id.as_str()))
}

/// The first coedge of `loop_`.
#[track_caller]
pub(crate) fn first_coedge<'a>(ir: &'a CadIr, loop_: &Loop) -> &'a Coedge {
    ir.geometry
        .coedges
        .iter()
        .find(|coedge| coedge.id == loop_.coedges()[0])
        .unwrap_or_else(|| panic!("no first coedge of {}", loop_.id.as_str()))
}

/// The role that the face of `loop_` gives it.
pub(crate) fn loop_role(ir: &CadIr, loop_: &Loop) -> LoopBoundaryRole {
    ir.geometry
        .faces
        .iter()
        .find(|face| face.id == loop_.face)
        .map(|face| face.loop_role(&loop_.id))
        .unwrap_or_default()
}
