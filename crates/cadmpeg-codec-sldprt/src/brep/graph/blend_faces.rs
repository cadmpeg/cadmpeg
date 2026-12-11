// SPDX-License-Identifier: Apache-2.0
//! The cache of each rolling-ball blend face: the section fit over its spine
//! stretch, the rolling-ball fit that stands in for it, and the check that the
//! cache covers the face.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;

use super::{
    blend_boundary, blend_support_geometry, blend_vertex_allowance, face_admitted,
    face_vertex_positions, id_face, support_is_acyclic, topology, BlendStep, WalkedFace,
    BLEND_SIDE_UNRESOLVED, BLEND_VERTEX_MISS_RADIUS_FRACTION,
};
use crate::brep::blend::{BlendCarrier, BlendSupportRef};
use crate::brep::blend_fit::{self, Side};
use crate::brep::blend_surface::{self, BlendCache};
use crate::brep::index::{BlendMemo, CarrierIndex, MAX_FIT_WORKERS};
use crate::brep::replay_solves::ReplaySolves;

/// What the blend faces of one graph read.
#[derive(Clone, Copy)]
pub(super) struct BlendFaces<'a> {
    pub(super) t: &'a topology::Tables,
    pub(super) carriers: &'a CarrierIndex,
    pub(super) faces: &'a [WalkedFace],
    pub(super) emitted_face_surface_by_carrier: &'a HashMap<u32, u32>,
    pub(super) face_edges_by_surface_carrier: &'a HashMap<u32, Vec<HashSet<u32>>>,
    pub(super) edge_curve_spans: &'a HashMap<u32, (u32, Option<[f64; 2]>)>,
    pub(super) edge_endpoint_positions: &'a HashMap<u32, [Point3; 2]>,
    pub(super) closed_edge_starts: &'a HashMap<u32, Point3>,
    pub(super) edge_tolerances: &'a HashMap<EdgeId, f64>,
}

/// The cache of one blend face, and the loss that states where it misses
/// the face or why the face has none.
pub(super) struct BlendFaceCache {
    pub(super) cache: Option<BlendCache>,
    pub(super) note: Option<LossNote>,
}

impl<'a> BlendFaces<'a> {
    /// Fit the cache of each blend face on worker threads, so that `solves`
    /// holds the fits before the faces emit one after another. The forks
    /// are not committed: each face fits again on the decode, which takes
    /// the fit from `solves` with the operations it recorded.
    pub(super) fn prefit(self, ctx: &DecodeContext<'_>, solves: &ReplaySolves) {
        let Self {
            t, carriers, faces, ..
        } = self;
        let blend_faces = faces
            .iter()
            .filter(|f| {
                carriers.surface(f.surface_attr).is_none()
                    && carriers.blend(f.surface_attr).is_some()
                    && face_admitted(f, t, carriers)
            })
            .collect::<Vec<_>>();
        let workers = cadmpeg_core::parallelism().min(MAX_FIT_WORKERS);
        // A fork that gives `None` stops every later face, so only a refusal
        // gives it; a face whose supports do not resolve has no fit to hold.
        ctx.fork_each(workers, &blend_faces, |ctx, f| {
            let fit = || -> Result<(), CodecError> {
                if let Some((blend, first, second)) = self.supports(ctx, f)? {
                    self.cache(ctx, Some(solves), f, blend, [first, second])?;
                }
                Ok(())
            };
            fit().ok()
        });
    }

    /// The blend of face `f` and the carrier each of its supports resolves
    /// to, when `f` is a rolling-ball blend face whose supports resolve
    /// without a cycle.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(super) fn supports(
        self,
        ctx: &DecodeContext<'_>,
        f: &WalkedFace,
    ) -> Result<Option<(&'a BlendCarrier, u32, u32)>, CodecError> {
        let Self {
            t,
            carriers,
            face_edges_by_surface_carrier,
            ..
        } = self;
        let Some(blend) = carriers.blend(f.surface_attr) else {
            return Ok(None);
        };
        let mut face_edges = HashSet::new();
        for (_, ring) in &f.loops {
            for coedge in ring {
                if let Some(edge) = t.coedges().get(coedge).map(|coedge| coedge.refs[6]) {
                    if edge != 0 {
                        face_edges.insert(edge);
                    }
                }
            }
        }
        let vertices = face_vertex_positions(t, f);
        let spine = carriers
            .curve(blend.spine)
            .map(|spine| &spine.carrier().geometry);
        let mut resolved = [None, None];
        for (slot, support) in blend.supports.iter().enumerate() {
            let attr = match support {
                BlendSupportRef::Surface(attr) | BlendSupportRef::Pair(attr) => *attr,
            };
            resolved[slot] = if let Some(pair) = carriers.blend_support_pair(attr) {
                if carriers.curve(pair.intersection).is_none() {
                    None
                } else {
                    let members = pair.supports.map(|member| carriers.surface(member));
                    let chosen = match (spine, members) {
                        (Some(spine), [Some(first), Some(second)]) => blend_fit::pair_member(
                            ctx,
                            spine,
                            [&first.geometry, &second.geometry],
                            blend.signed_radius,
                            &vertices,
                        )?,
                        _ => None,
                    };
                    match chosen {
                        Some(member) => Some(pair.supports[member]),
                        None => {
                            let mut adjacent = pair.supports.iter().filter_map(|candidate| {
                                face_edges_by_surface_carrier
                                    .get(candidate)?
                                    .iter()
                                    .any(|edges| !face_edges.is_disjoint(edges))
                                    .then_some(*candidate)
                            });
                            match (adjacent.next(), adjacent.next()) {
                                (Some(member), None) => Some(member),
                                _ => None,
                            }
                        }
                    }
                }
            } else {
                Some(attr)
            };
        }
        let [Some(first_attr), Some(second_attr)] = resolved else {
            return Ok(None);
        };
        for attr in [first_attr, second_attr] {
            if !support_is_acyclic(ctx, attr, carriers, &mut HashSet::new())? {
                return Ok(None);
            }
        }
        Ok(Some((blend, first_attr, second_attr)))
    }

    /// The cache of blend face `f` over the supports `support_attrs`.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(super) fn cache(
        self,
        ctx: &DecodeContext<'_>,
        solves: Option<&ReplaySolves>,
        f: &WalkedFace,
        blend: &BlendCarrier,
        support_attrs: [u32; 2],
    ) -> Result<BlendFaceCache, CodecError> {
        let Self {
            t,
            carriers,
            faces,
            emitted_face_surface_by_carrier,
            edge_curve_spans,
            edge_endpoint_positions,
            closed_edge_starts,
            edge_tolerances,
            ..
        } = self;
        let mut note = None;
        let (vertices, boundary) = blend_boundary(
            ctx,
            t,
            &f.loops,
            carriers,
            edge_curve_spans,
            edge_endpoint_positions,
            closed_edge_starts,
        )?;
        let support_geometry = |attr: u32| {
            blend_support_geometry(
                ctx,
                carriers,
                t,
                faces,
                emitted_face_surface_by_carrier,
                attr,
                (f, blend.signed_radius.abs()),
            )
        };
        let mut sections = BlendStep::NotRun("the spine curve does not resolve");
        let solved = match (
            carriers.curve(blend.spine),
            support_geometry(support_attrs[0])?,
            support_geometry(support_attrs[1])?,
        ) {
            (Some(spine_carrier), Some(first_geometry), Some(second_geometry)) => {
                sections =
                    BlendStep::NoCache("no sections fit over the face's spine stretch".into());
                ReplaySolves::fit_sections(
                    solves,
                    ctx,
                    &blend_surface::BlendInputs {
                        spine: &spine_carrier.carrier().geometry,
                        supports: [first_geometry.as_ref(), second_geometry.as_ref()],
                        radius: blend.signed_radius.abs(),
                        boundary: &boundary,
                        vertices: &vertices,
                        tolerance: cadmpeg_ir::units::Tolerances::default().linear.get(),
                    },
                )?
            }
            (Some(_), None, _) => {
                sections = BlendStep::NotRun("support 0 states no solved surface");
                None
            }
            (Some(_), _, None) => {
                sections = BlendStep::NotRun("support 1 states no solved surface");
                None
            }
            (None, _, _) => None,
        };
        let (cache, off_vertex) = match solved {
            Some(solved) if solved.holds => (Some(solved.cache), None),
            Some(solved) => {
                sections = BlendStep::NoCache(
                    "its cache does not pass through every face vertex within its fit tolerance"
                        .into(),
                );
                (None, Some(solved.cache))
            }
            None => (None, None),
        };
        let mut rolling = BlendStep::NotRun("the spine curve does not resolve");
        // The kept cache and the fit tolerance it was fitted to,
        // with a fallback for blends `blend_surface::solve` leaves
        // without a cache.
        let cache = match (cache, carriers.curve(blend.spine)) {
            (Some(cache), _) => Some((cache.fit_tolerance, cache)),
            (None, Some(spine)) => {
                let blend_memo: BlendMemo<'_, '_> = std::cell::RefCell::new(HashMap::new());
                let mut sides = [None, None];
                for (slot, resolved) in support_attrs.into_iter().enumerate() {
                    let (BlendSupportRef::Surface(reference) | BlendSupportRef::Pair(reference)) =
                        blend.supports[slot];
                    sides[slot] = match carriers.support_pair_wedge(
                        ctx,
                        reference,
                        &spine.carrier().geometry,
                        &vertices,
                    )? {
                        Some(wedge) => Some(Side::Wedge(wedge)),
                        None => carriers.blend_side(ctx, resolved, &vertices, &blend_memo)?,
                    };
                }
                let fitted = match sides {
                    [Some(first), Some(second)] => match ReplaySolves::fit_rolling(
                        solves,
                        ctx,
                        &spine.carrier().geometry,
                        [first, second],
                        blend.signed_radius,
                        &vertices,
                        &carriers.solved_spines,
                    )? {
                        Ok(fit) => Some(blend_surface::BlendCache {
                            surface: fit.surface,
                            fit_tolerance: fit.fit_tolerance,
                        }),
                        Err(failure) => {
                            rolling = BlendStep::NoCache(failure.to_string());
                            None
                        }
                    },
                    [None, _] => {
                        rolling = BlendStep::NotRun(BLEND_SIDE_UNRESOLVED[0]);
                        None
                    }
                    [_, None] => {
                        rolling = BlendStep::NotRun(BLEND_SIDE_UNRESOLVED[1]);
                        None
                    }
                };
                // The cache states its largest vertex miss; a miss of
                // a sizeable share of the radius is another branch.
                let step = if fitted.is_some() {
                    &mut rolling
                } else {
                    &mut sections
                };
                match fitted.or(off_vertex) {
                    Some(mut cache) => {
                        let branch = blend.signed_radius.abs() * BLEND_VERTEX_MISS_RADIUS_FRACTION;
                        match ReplaySolves::vertex_miss(
                            solves,
                            ctx,
                            &cache,
                            &spine.carrier().geometry,
                            &vertices,
                        )? {
                            Some(miss) if miss <= branch => {
                                let fitted = cache.fit_tolerance;
                                cache.fit_tolerance = fitted.max(miss);
                                Some((fitted, cache))
                            }
                            Some(miss) => {
                                *step = BlendStep::Missed {
                                    miss,
                                    allowed: branch,
                                };
                                None
                            }
                            None => {
                                *step = BlendStep::NoCache(
                                    "the face's vertices do not invert onto the spine".into(),
                                );
                                None
                            }
                        }
                    }
                    None => None,
                }
            }
            (None, None) => None,
        };
        match (&cache, carriers.curve(blend.spine)) {
            (Some((fitted, cache)), Some(spine)) => {
                let spine = &spine.carrier().geometry;
                let allowed = (blend.signed_radius.abs()
                    * BLEND_VERTEX_MISS_RADIUS_FRACTION)
                    .min(blend_vertex_allowance(t, f, edge_tolerances) + fitted);
                if ReplaySolves::covers(solves, ctx, cache, spine, &boundary, allowed)?
                    == Some(false)
                {
                    let vertex =
                        ReplaySolves::vertex_miss(solves, ctx, cache, spine, &vertices)?
                            .unwrap_or(0.0);
                    let edge =
                        ReplaySolves::vertex_miss(solves, ctx, cache, spine, &boundary)?
                            .unwrap_or(0.0);
                    let (miss, at) = if vertex >= edge {
                        (vertex, "a face vertex")
                    } else {
                        (edge, "a point sampled on the face's edges")
                    };
                    note = Some(
                        crate::loss::SldprtLossCode::GeometryCarrierApproximated.note(format!(
                            "{}: the cache of the rolling-ball blend of radius {} mm misses {at} by {miss} mm, more than the {allowed} mm allowed (its edges' tolerance plus its fit tolerance, at most a quarter of the radius); the face keeps the cache.",
                            id_face(f.bridge_attr).as_str(),
                            blend.signed_radius.abs(),
                        )),
                    );
                }
            }
            (Some(_), None) => {}
            (None, _) => note = Some(
                crate::loss::SldprtLossCode::GeometryBlendCacheUnsolved.note(format!(
                    "{}: the rolling-ball blend of radius {} mm has no solved cache and keeps its construction alone; section solve: {sections}; rolling-ball fit: {rolling}",
                    id_face(f.bridge_attr).as_str(),
                    blend.signed_radius.abs(),
                )),
            ),
        }
        Ok(BlendFaceCache {
            cache: cache.map(|(_, cache)| cache),
            note,
        })
    }
}
