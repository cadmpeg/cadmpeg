// SPDX-License-Identifier: Apache-2.0
//! The radius law and the start of a variable fillet of one edge, from the
//! blend face that the fillet-face record of the edge names (`alibre.md` §4.7).
//!
//! The fillet consumes the edge, so the edge is stated by the faces that
//! bounded it: the two faces beside it, cut by the planes of the two faces at
//! the ends of the blend.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::Interpolation;
use cadmpeg_ir::design::selection::Picked;
use cadmpeg_ir::eval::blend_rails::{BlendRails, Unproven};
use cadmpeg_ir::ids::FaceId;

use crate::selections::{Blend, Selections};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Radius {
    pub(crate) law: Interpolation,
    pub(crate) start: Option<Picked>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Stored<'a> {
    pub(crate) fillet: &'a FeatureId,
    pub(crate) earlier: &'a [FeatureId],
    pub(crate) signatures: &'a [String],
    pub(crate) radii: [f64; 2],
}

pub(crate) fn prove(
    rails: &BlendRails<'_>,
    selections: &Selections,
    stored: Stored<'_>,
    resolution: f64,
) -> Result<Result<Radius, &'static str>, ResourceLimit> {
    let [signature] = stored.signatures else {
        return Ok(Err("no record read orders the edges into a chain"));
    };
    let Some(blend) = selections.blend(signature, stored.fillet) else {
        return Ok(Err("no single face of the body is the blend of the edge"));
    };
    let ends = match blend_ends(rails, selections, &blend, stored.earlier) {
        Ok(ends) => ends,
        Err(reason) => return Ok(Err(reason)),
    };
    let edge = match rails.replaced_edge(blend.face, blend.sides, ends, resolution)? {
        Ok(edge) => edge,
        Err(unproven) => return Ok(Err(unproven.reason())),
    };
    let proven = match rails.prove(std::iter::once(blend.face), edge, resolution)? {
        Ok(proven) => proven,
        Err(unproven) => return Ok(Err(unproven.reason())),
    };
    let Some([first, last]) = proven.ends else {
        return Ok(Err(Unproven::NoBall.reason()));
    };
    let agree = |one: f64, other: f64| {
        (one - stored.radii[0]).abs() <= resolution && (other - stored.radii[1]).abs() <= resolution
    };
    let start = if agree(first, last) {
        ends[0]
    } else if agree(last, first) {
        ends[1]
    } else {
        return Ok(Err("the blend does not have the stored radii at its ends"));
    };
    Ok(Ok(Radius {
        law: proven.law,
        start: selections.corner(signature, start),
    }))
}

fn blend_ends<'a>(
    rails: &BlendRails<'a>,
    selections: &Selections,
    blend: &Blend<'_>,
    earlier: &[FeatureId],
) -> Result<[&'a FaceId; 2], &'static str> {
    let mut ends = rails.neighbors(blend.face);
    if !blend.sides.iter().all(|side| ends.remove(*side)) {
        return Err(Unproven::NoRails.reason());
    }
    let mut ends = ends.into_iter();
    let (first, last) = match (ends.next(), ends.next(), ends.next()) {
        (None, ..) => return Err(Unproven::ClosedEdge.reason()),
        (Some(first), Some(last), None) => (first, last),
        _ => return Err(Unproven::EndUnread.reason()),
    };
    let known = |end: &FaceId| {
        let maker = selections.maker(end);
        maker.is_some_and(|maker| earlier.contains(maker))
    };
    if known(first) && known(last) {
        Ok([first, last])
    } else {
        Err("no feature before the fillet made both faces at the ends of the blend")
    }
}
