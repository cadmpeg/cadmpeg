// SPDX-License-Identifier: Apache-2.0
//! The radius law and the start of a variable fillet of one edge, from the
//! blend face that the fillet-face record of the edge names (`alibre.md` §4.7).
//!
//! The fillet consumes the edge, so the edge is stated by the faces that
//! bounded it: the two faces beside it, cut by the planes of the two faces at
//! the ends of the blend.

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::Interpolation;
use cadmpeg_ir::design::selection::Picked;
use cadmpeg_ir::eval::blend_rails::{BlendRails, Unproven};
use cadmpeg_ir::ids::FaceId;

use crate::selections::{Blend, Selections};

/// The radius that the blend of a variable fillet proves.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Radius {
    /// How the radius runs between the ends of the edge.
    pub(crate) law: Interpolation,
    /// The corner where the edge has its first stored radius, where the two
    /// stored radii differ and the blend shows which end has which.
    pub(crate) start: Option<Picked>,
}

/// The records that bind a blend to a variable fillet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stored<'a> {
    pub(crate) fillet: &'a FeatureId,
    /// The features before the fillet.
    pub(crate) earlier: &'a [FeatureId],
    /// The topology signatures of the edges.
    pub(crate) signatures: &'a [String],
    /// The radii at attributes 3 and 4, in millimetres.
    pub(crate) radii: [f64; 2],
}

/// The radius that the blend of `stored` proves on its one edge, or why it
/// proves none. Two lengths within `resolution` of each other are equal.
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
    let start = match proven.ends {
        None => None,
        Some(shown) => {
            let agree = |[one, other]: [f64; 2]| {
                (one - stored.radii[0]).abs() <= resolution
                    && (other - stored.radii[1]).abs() <= resolution
            };
            if agree(shown) {
                Some(ends[0])
            } else if agree([shown[1], shown[0]]) {
                Some(ends[1])
            } else {
                return Ok(Err("the blend does not have the stored radii at its ends"));
            }
        }
    };
    Ok(Ok(Radius {
        law: proven.law,
        start: start.and_then(|end| selections.corner(signature, end)),
    }))
}

/// The two faces at the ends of `blend`, each of which a feature of `earlier`
/// made. A face of a later feature shows that this feature cut the blend back.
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
