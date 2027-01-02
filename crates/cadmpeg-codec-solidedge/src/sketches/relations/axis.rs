// SPDX-License-Identifier: Apache-2.0
//! The line of a topology proxy that an axis follows
//! (`docs/formats/solidedge.md` §5.5, §6.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, PlanarCurve};
use cadmpeg_ir::math::Point2;

use super::{origin_proxy, projected, Keypoints, ProjectedRelations, RelationCtx, SketchContext};
use crate::feature_list::ListedIndex;
use crate::psm::{Cluster, TypeTable};

/// Reads the proxies that the axes of steps name.
pub(crate) struct ProxyReader<'a, 'c> {
    pub(crate) ctx: &'a DecodeContext<'c>,
    pub(crate) cluster: &'a Cluster<'c>,
    pub(crate) types: &'a TypeTable,
    pub(crate) listed_index: ListedIndex<'a>,
}

/// The line that a proxy holds in the coordinates of a sketch, and the operand
/// that states it.
pub(crate) struct ProxyLine {
    pub(crate) ends: [Point2; 2],
    pub(crate) operand: Operand<Planar>,
    /// The larger distance in millimetres of the two ends from the reference
    /// plane that the proxy names, where that plane resolves.
    pub(crate) from_plane: Option<f64>,
    /// Whether the proxy has the tag of an older save (§5.5).
    pub(crate) older_tag: bool,
}

impl ProxyReader<'_, '_> {
    /// The line of `proxy`, which the feature object `step` uses in `sketch`.
    /// `None` where the proxy does not hold one curve or the curve is no line.
    pub(crate) fn line(
        &self,
        step: u32,
        sketch: &SketchId,
        frame: &FrameValue,
        proxy: u32,
    ) -> Option<ProxyLine> {
        let context = SketchContext {
            profile: step,
            user_object: step,
            sketch: sketch.clone(),
            frame: frame.clone(),
            curves: BTreeMap::new(),
            construction: BTreeSet::new(),
            cw_arcs: BTreeSet::new(),
            points: BTreeSet::new(),
            members: Vec::new(),
            extra_unread: Vec::new(),
        };
        let rctx = RelationCtx {
            ctx: self.ctx,
            cluster: self.cluster,
            types: self.types,
            listed_index: &self.listed_index,
            sketch: &context,
            source_profile: step,
            keypoints: &mut Keypoints::new(step, sketch.clone(), BTreeSet::new()),
            out: &mut ProjectedRelations::default(),
        };
        let read = projected::resolve(&rctx, proxy)?;
        let PlanarCurve::Line { start, end } = read.curve else {
            return None;
        };
        let ends = [start.get(), end.get()];
        let plane = origin_proxy::resolve_ref_plane_line(
            self.cluster,
            self.types,
            &self.listed_index,
            step,
            frame,
            proxy,
        );
        let from_plane = plane.map(|plane| {
            let [start, end] = ends.map(|end| plane.signed_distance((end.u, end.v)).abs());
            start.max(end)
        });
        Some(ProxyLine {
            ends,
            from_plane,
            operand: read.operand,
            older_tag: read.older_tag,
        })
    }
}
