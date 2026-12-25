// SPDX-License-Identifier: Apache-2.0
//! The rolling balls that the charts of a written model name.
//!
//! The parameters of a chart follow the tangents that its supports state
//! (`parasolid.md` §6.3). A cached blend is written as its cache, which is a
//! fit. The points of a chart on the blend need not lie on that fit, so the
//! reader finds other tangents there, or none, and the chart would read back
//! with other parameters. Such a chart names the blend itself, as a
//! `BLEND_SURF` beside the cache. The face keeps the cache.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimit};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    CurveGeometry, ProceduralSurface, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{ProceduralCurveId, ProceduralSurfaceId, SurfaceId};

use super::super::construction::SurfaceRecord;
use super::super::transmit::intersection::{
    chart, holds_chart, written_blend, ChartIndex, FoundSteps,
};

/// `ir` with a cacheless copy of each cached blend that a chart needs, and
/// with that copy as the support of the chart. A chart that the reader finds
/// on the caches keeps them, and so does a chart that no copy brings back.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when a support evaluation refuses to continue.
pub(super) fn with_ball_supports<'a>(
    ir: Cow<'a, CadIr>,
    found: &FoundSteps,
) -> Result<Cow<'a, CadIr>, ResourceLimit> {
    let refused = {
        let mut balls = Balls::new(&ir);
        let on_balls: BTreeSet<_> = ir
            .geometry
            .procedural_curves
            .iter()
            .filter(|curve| {
                supports(curve.definition()).any(|support| balls.copy(support).is_some())
            })
            .map(|curve| curve.id.clone())
            .collect();
        if on_balls.is_empty() {
            return Ok(ir);
        }
        let charted = charts(&ir, &on_balls, found)?;
        &on_balls - &charted
    };
    if refused.is_empty() {
        return Ok(ir);
    }
    let kept = charts(&on_copies(&ir, &refused), &refused, found)?;
    if kept.is_empty() {
        return Ok(ir);
    }
    let written = on_copies(&ir, &kept);
    Ok(Cow::Owned(written))
}

/// The support surfaces of an intersection.
fn supports(definition: &ProceduralCurveDefinition) -> impl Iterator<Item = &SurfaceId> {
    let sides = match definition {
        ProceduralCurveDefinition::Intersection { context, .. } => Some(context.sides()),
        _ => None,
    };
    sides
        .into_iter()
        .flatten()
        .filter_map(|side| side.surface.as_ref())
}

/// The intersections among `asked` whose chart the reader finds again in `ir`
/// when each cached surface is written as its cache. A curve that holds no
/// chart counts as found.
fn charts(
    ir: &CadIr,
    asked: &BTreeSet<ProceduralCurveId>,
    steps: &FoundSteps,
) -> Result<BTreeSet<ProceduralCurveId>, ResourceLimit> {
    let mut evaluated = ir.clone();
    for surface in &mut evaluated.geometry.surfaces {
        if let SurfaceGeometry::Procedural {
            cache: Some(cache), ..
        } = &surface.geometry
        {
            surface.geometry = SurfaceGeometry::Solved(cache.clone());
        }
    }
    let index = ChartIndex::evaluated_on(ir, &evaluated).sharing(steps);
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut found = BTreeSet::new();
    for curve in &ir.geometry.curves {
        let CurveGeometry::Procedural { construction, .. } = &curve.geometry else {
            continue;
        };
        if asked.contains(construction)
            && (!holds_chart(&index, &curve.geometry)
                || chart(&index, &curve.geometry, &context)?.is_some())
        {
            found.insert(construction.clone());
        }
    }
    Ok(found)
}

/// `ir` with the copies that the intersections `curves` need, as their
/// supports.
fn on_copies(ir: &CadIr, curves: &BTreeSet<ProceduralCurveId>) -> CadIr {
    let mut written = ir.clone();
    let mut balls = Balls::new(ir);
    for curve in &mut written.geometry.procedural_curves {
        if !curves.contains(&curve.id) {
            continue;
        }
        let Some(context) = curve.intersection_context_mut() else {
            continue;
        };
        for side in 0..2 {
            let copy = context.sides()[side]
                .surface
                .as_ref()
                .and_then(|support| balls.copy(support));
            if copy.is_some() {
                context.set_surface(side, copy);
            }
        }
    }
    let (surfaces, constructions) = balls.copies;
    written.geometry.surfaces.extend(surfaces);
    written.geometry.procedural_surfaces.extend(constructions);
    written
}

/// The cacheless copies of the cached blends of one model, and of the blends
/// and offsets on them.
struct Balls<'a> {
    index: ChartIndex<'a>,
    surfaces: BTreeMap<&'a SurfaceId, &'a Surface>,
    constructions: BTreeMap<&'a ProceduralSurfaceId, &'a ProceduralSurface>,
    /// The copy of each surface asked for. A surface on its own support chain
    /// has none.
    found: BTreeMap<SurfaceId, Option<SurfaceId>>,
    copies: (Vec<Surface>, Vec<ProceduralSurface>),
}

impl<'a> Balls<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let model = &ir.geometry;
        Self {
            index: ChartIndex::new(ir),
            surfaces: model
                .surfaces
                .iter()
                .map(|surface| (&surface.id, surface))
                .collect(),
            constructions: model
                .procedural_surfaces
                .iter()
                .map(|construction| (&construction.id, construction))
                .collect(),
            found: BTreeMap::new(),
            copies: (Vec::new(), Vec::new()),
        }
    }

    /// The copy of `id`. `None` when no cached blend lies at or below it, or
    /// when no record states the copy.
    fn copy(&mut self, id: &SurfaceId) -> Option<SurfaceId> {
        if let Some(found) = self.found.get(id) {
            return found.clone();
        }
        self.found.insert(id.clone(), None);
        let copy = self.copied(id);
        self.found.insert(id.clone(), copy.clone());
        copy
    }

    fn copied(&mut self, id: &SurfaceId) -> Option<SurfaceId> {
        let surface = *self.surfaces.get(id)?;
        let SurfaceGeometry::Procedural {
            construction,
            cache,
        } = &surface.geometry
        else {
            return None;
        };
        let construction = *self.constructions.get(construction)?;
        let mut definition = construction.definition().clone();
        match (
            SurfaceRecord::of(construction.definition()).ok()?,
            &mut definition,
        ) {
            (
                SurfaceRecord::Blend {
                    supports,
                    signed_radius,
                    ..
                },
                ProceduralSurfaceDefinition::Blend(blend),
            ) => {
                // The record takes the sign of the radius from the first side.
                if supports[0].reversed != signed_radius.is_sign_negative()
                    || !written_blend(&self.index, construction.definition())
                {
                    return None;
                }
                let copies = supports.map(|support| self.copy(&support.surface));
                if cache.is_none() && copies.iter().all(Option::is_none) {
                    return None;
                }
                let mut sides = supports.map(Clone::clone);
                for (side, copy) in sides.iter_mut().zip(copies) {
                    if let Some(copy) = copy {
                        side.surface = copy;
                    }
                }
                blend.set_supports(sides.map(Some));
            }
            (SurfaceRecord::Offset(_), ProceduralSurfaceDefinition::Offset(offset)) => {
                let copy = self.copy(offset.support())?;
                offset.set_support(copy);
            }
            _ => return None,
        }
        definition.set_cache_fit_tolerance(None).ok()?;
        let id = SurfaceId::mint(format!("{id}/ball")).ok()?;
        let construction = ProceduralSurfaceId::mint(format!("{}/ball", construction.id)).ok()?;
        if self.surfaces.contains_key(&id) || self.constructions.contains_key(&construction) {
            return None;
        }
        self.copies.0.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            source_object: None,
        });
        self.copies
            .1
            .push(ProceduralSurface::new(construction, definition, None));
        Some(id)
    }
}
