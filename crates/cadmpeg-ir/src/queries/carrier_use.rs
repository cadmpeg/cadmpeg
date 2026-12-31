// SPDX-License-Identifier: Apache-2.0
//! What uses a carrier, the carriers that nothing reaches, and the removal of
//! the carriers that nothing uses.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::appearance::AppearanceTarget;
use crate::brep::Topology;
use crate::document::CadIr;
use crate::geometry::pcurve::Pcurve;
use crate::geometry::{
    Curve, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
};
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, Identity};
use crate::index::identities::BorrowedIdentities;
use crate::native::unknown::UnknownRecord;
use crate::pmi::PmiDefinition;
use crate::presentation::PresentationItem;
use crate::queries::body_reach::{
    composite_segments, stated_support, BodyIndex, ReachedIds, UsedRecord,
};
use crate::schema::rewrite::typed::RewriteIdentities;
use crate::schema::EntitySchema;

#[derive(Clone, Copy)]
pub enum CarrierUse<'a> {
    Surface(&'a str),
    Curve(&'a str),
    Pcurve(&'a str),
    Point(&'a str),
}

pub(crate) fn visit_uses<'a>(
    ir: &'a CadIr,
    geometry: &'a Topology,
    mut visit: impl FnMut(CarrierUse<'a>),
) {
    for face in &geometry.faces {
        visit(CarrierUse::Surface(face.surface.as_str()));
    }
    for edge in &geometry.edges {
        if let Some(curve) = edge.curve() {
            visit(CarrierUse::Curve(curve.as_str()));
        }
    }
    for coedge in &geometry.coedges {
        if let Some(use_) = &coedge.use_curve {
            visit(CarrierUse::Curve(use_.curve.as_str()));
        }
        for use_ in &coedge.pcurves {
            visit(CarrierUse::Pcurve(use_.pcurve.as_str()));
        }
    }
    for loop_ in &geometry.loops {
        for use_ in loop_.vertex_pcurves() {
            visit(CarrierUse::Pcurve(use_.pcurve.as_str()));
        }
    }
    for vertex in &geometry.vertices {
        visit(CarrierUse::Point(vertex.point.as_str()));
    }
    for binding in &ir.model.appearance_bindings {
        match &binding.target.entity {
            AppearanceTarget::Surface(id) => visit(CarrierUse::Surface(id.as_str())),
            AppearanceTarget::Curve(id) => visit(CarrierUse::Curve(id.as_str())),
            AppearanceTarget::Point(id) => visit(CarrierUse::Point(id.as_str())),
            _ => {}
        }
    }
    for annotation in &ir.model.pmi {
        if let PmiDefinition::Presentation(presentation) = &annotation.definition {
            for curve in &presentation.curves {
                visit(CarrierUse::Curve(curve.as_str()));
            }
        }
    }
    for layer in &ir.model.presentation_layers {
        for item in &layer.items {
            match &item.entity {
                PresentationItem::Surface { surface } => {
                    visit(CarrierUse::Surface(surface.as_str()));
                }
                PresentationItem::Curve { curve } => visit(CarrierUse::Curve(curve.as_str())),
                PresentationItem::Point { point } => visit(CarrierUse::Point(point.as_str())),
                _ => {}
            }
        }
    }
}

/// A surface, a curve, or a construction of one.
#[derive(Debug, Clone, Copy)]
pub enum Carrier<'a> {
    /// A surface.
    Surface(&'a Surface),
    /// A curve.
    Curve(&'a Curve),
    /// The construction of a surface.
    ProceduralSurface(&'a ProceduralSurface),
    /// The construction of a curve.
    ProceduralCurve(&'a ProceduralCurve),
}

impl<'a> Carrier<'a> {
    pub(crate) fn id(self) -> &'a Identity {
        match self {
            Self::Surface(row) => row.id.as_ref(),
            Self::Curve(row) => row.id.as_ref(),
            Self::ProceduralSurface(row) => row.id.as_ref(),
            Self::ProceduralCurve(row) => row.id.as_ref(),
        }
    }

    pub(crate) fn visit_references(
        self,
        ctx: &DecodeContext<'_>,
        visit: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match self {
            Self::Surface(row) => {
                if let Some(construction) = row.geometry.procedural_construction() {
                    visit(construction.as_str())?;
                }
                (row.geometry.solved().map(SolvedSurfaceGeometry::unplaced))
                    .map_or(Ok(()), |solved| {
                        solved.visit_identity_references(ctx, visit)
                    })
            }
            Self::Curve(row) => {
                if let Some(construction) = row.geometry.procedural_construction() {
                    visit(construction.as_str())?;
                }
                (row.geometry.solved().map(SolvedCurveGeometry::unplaced))
                    .map_or(Ok(()), |solved| {
                        solved.visit_identity_references(ctx, visit)
                    })
            }
            Self::ProceduralSurface(row) => row.definition().visit_identity_references(ctx, visit),
            Self::ProceduralCurve(row) => row.definition().visit_identity_references(ctx, visit),
        }
    }
}

/// Adds to `reached` the constructions, surfaces, curves and parameter-space
/// curves of `geometry` that the carriers in it name, through any number of
/// steps: the construction of a procedural carrier, what a construction is
/// built from, the segments of a composite curve and the support that a
/// parameter-space curve states.
///
/// # Errors
///
/// Propagates the nesting refusal of the reference walk.
pub fn reach_named_carriers<'a>(
    ctx: &DecodeContext<'_>,
    geometry: &'a Topology,
    reached: &mut ReachedIds<'a>,
) -> Result<(), CodecError> {
    #[derive(Clone, Copy)]
    enum Row<'a> {
        Carrier(Carrier<'a>),
        Pcurve(&'a Pcurve),
    }
    let rows: HashMap<&'a str, Row<'a>, FastBuildHasher> = (geometry.surfaces.iter())
        .map(Carrier::Surface)
        .chain(geometry.curves.iter().map(Carrier::Curve))
        .chain(
            geometry
                .procedural_surfaces
                .iter()
                .map(Carrier::ProceduralSurface),
        )
        .chain(
            geometry
                .procedural_curves
                .iter()
                .map(Carrier::ProceduralCurve),
        )
        .map(|carrier| (carrier.id().as_str(), Row::Carrier(carrier)))
        .chain(
            geometry
                .pcurves
                .iter()
                .map(|pcurve| (pcurve.id.as_str(), Row::Pcurve(pcurve))),
        )
        .collect();
    let mut pending: Vec<Row<'a>> = rows
        .iter()
        .filter(|(id, _)| reached.contains(*id))
        .map(|(_, row)| *row)
        .collect();
    while let Some(row) = pending.pop() {
        let mut visit = |id: &str| {
            if let Some((&id, row)) = rows.get_key_value(id) {
                if reached.insert(id) {
                    pending.push(*row);
                }
            }
            Ok(())
        };
        match row {
            Row::Carrier(carrier) => carrier.visit_references(ctx, &mut visit)?,
            Row::Pcurve(pcurve) => {
                if let Some(support) = stated_support(pcurve) {
                    visit(support.as_str())?;
                }
            }
        }
    }
    Ok(())
}

/// The identities of `bodies` and of each record of `geometry` that they use,
/// with what their carriers are built from. `index` can hold more records than
/// `geometry`.
///
/// # Errors
///
/// As [`reach_named_carriers`].
pub fn reach_bodies<'a: 'g, 'g>(
    ctx: &DecodeContext<'_>,
    index: &BodyIndex<'a>,
    geometry: &'g Topology,
    bodies: impl IntoIterator<Item = &'a BodyId>,
) -> Result<ReachedIds<'g>, CodecError> {
    let mut used = ReachedIds::default();
    for body in bodies {
        index.walk(UsedRecord::Body(body), |record| {
            used.insert(record.as_str())
        });
    }
    reach_named_carriers(ctx, geometry, &mut used)?;
    Ok(used)
}

/// The records of `geometry` that a part of its bodies uses.
pub struct BodyPart<'a> {
    /// The bodies of the part and each record that they use.
    pub used: ReachedIds<'a>,
    /// Those of `used` that no record outside `used` uses.
    pub alone: ReachedIds<'a>,
}

impl<'a> BodyPart<'a> {
    /// The part of `bodies`.
    ///
    /// # Errors
    ///
    /// As [`reach_named_carriers`].
    pub fn new(
        ctx: &DecodeContext<'_>,
        geometry: &'a Topology,
        bodies: impl IntoIterator<Item = &'a BodyId>,
    ) -> Result<Self, CodecError> {
        let index = BodyIndex::new(geometry);
        let used = reach_bodies(ctx, &index, geometry, bodies)?;
        let mut others = ReachedIds::default();
        for record in geometry.used_records() {
            if !used.contains(record.as_str()) {
                index.walk(record, |record| others.insert(record.as_str()));
            }
        }
        let surfaces = geometry.procedural_surfaces.iter().map(|at| at.id.as_str());
        let curves = geometry.procedural_curves.iter().map(|at| at.id.as_str());
        others.extend(surfaces.chain(curves).filter(|id| !used.contains(id)));
        reach_named_carriers(ctx, geometry, &mut others)?;
        let alone = used.difference(&others).copied().collect();
        Ok(Self { used, alone })
    }
}

pub(crate) fn visit_supports(
    ctx: &DecodeContext<'_>,
    geometry: &Topology,
    visit: &mut dyn FnMut(&str) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    for segment in (geometry.curves.iter())
        .filter_map(|curve| composite_segments(&curve.geometry))
        .flat_map(|segments| segments.iter())
    {
        visit(segment.curve.as_str())?;
    }
    for surface in &geometry.procedural_surfaces {
        surface.visit_references(ctx, visit)?;
    }
    for curve in &geometry.procedural_curves {
        curve.visit_references(ctx, visit)?;
    }
    for pcurve in &geometry.pcurves {
        pcurve.visit_references(ctx, visit)?;
    }
    Ok(())
}

/// The uses of the records of a list, each known by its slot in the list, and
/// the uses that each record of the list holds of the others.
pub(crate) struct UseCounts {
    counts: Vec<usize>,
    /// The record at `n` holds the uses `held[ends[n - 1]..ends[n]]`.
    held: Vec<usize>,
    ends: Vec<usize>,
}

impl UseCounts {
    /// No use yet, from one zero for each record of the list.
    pub(crate) fn new(counts: Vec<usize>) -> Self {
        Self {
            ends: Vec::with_capacity(counts.len()),
            held: Vec::new(),
            counts,
        }
    }

    /// Adds the uses that the next record of the list holds, which `visit`
    /// gives. The records come in the order of the list.
    pub(crate) fn record<E>(
        &mut self,
        visit: impl FnOnce(&mut dyn FnMut(usize)) -> Result<(), E>,
    ) -> Result<(), E> {
        visit(&mut |slot| {
            self.counts[slot] += 1;
            self.held.push(slot);
        })?;
        self.ends.push(self.held.len());
        Ok(())
    }

    /// Adds a use that a record outside the list holds.
    pub(crate) fn add(&mut self, slot: usize) {
        self.counts[slot] += 1;
    }

    /// Gives each record of `first` that nothing uses, and then each one that
    /// only the records given used, to `released`, with the record that held
    /// its last use.
    pub(crate) fn release(
        mut self,
        first: Vec<usize>,
        mut released: impl FnMut(usize, Option<usize>),
    ) {
        let mut pending: Vec<(usize, Option<usize>)> = first
            .into_iter()
            .filter(|slot| self.counts[*slot] == 0)
            .map(|slot| (slot, None))
            .collect();
        while let Some((slot, freed_by)) = pending.pop() {
            released(slot, freed_by);
            let start = slot
                .checked_sub(1)
                .map_or(0, |previous| self.ends[previous]);
            for &used in &self.held[start..self.ends[slot]] {
                self.counts[used] -= 1;
                if self.counts[used] == 0 {
                    pending.push((used, Some(slot)));
                }
            }
        }
    }
}

/// The arena of a carrier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarrierArena {
    /// `surfaces`.
    Surfaces,
    /// `curves`.
    Curves,
    /// `procedural_surfaces`.
    ProceduralSurfaces,
    /// `procedural_curves`.
    ProceduralCurves,
}

/// A carrier that [`drop_unused_carriers`] removed.
#[derive(Debug, Clone, PartialEq, Eq, cadmpeg_derive::New)]
pub struct DroppedCarrier {
    /// The arena it was in.
    pub arena: CarrierArena,
    /// Its identity.
    pub id: Identity,
    /// The carrier removed before it that held its last use. `None` where the
    /// model had no use of it.
    pub freed_by: Option<Identity>,
}

/// Removes from `ir` each surface, curve, and construction for which `starts`
/// holds and which nothing uses, and then each one that only removed ones used,
/// in the order of their removal. A use is a reference by a face, an edge, a
/// coedge, a carrier, a construction, an appearance binding, or a presentation
/// layer, or a link of a record of `unknowns`. A source object is not a use.
///
/// # Errors
///
/// Propagates the nesting refusal of the reference walk.
pub fn drop_unused_carriers(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    unknowns: &[UnknownRecord],
    starts: impl Fn(Carrier<'_>) -> bool,
) -> Result<Vec<DroppedCarrier>, CodecError> {
    let geometry = &ir.geometry;
    let (surfaces, curves) = (geometry.surfaces.len(), geometry.curves.len());
    let (procedural_surfaces, procedural_curves) = (
        geometry.procedural_surfaces.len(),
        geometry.procedural_curves.len(),
    );
    let total = surfaces + curves + procedural_surfaces + procedural_curves;
    let mut keep = ctx.alloc_filled(total, true, "carriers in use")?;
    let mut dropped = Vec::new();
    {
        let carriers = || {
            (geometry.surfaces.iter().map(Carrier::Surface))
                .chain(geometry.curves.iter().map(Carrier::Curve))
                .chain(
                    geometry
                        .procedural_surfaces
                        .iter()
                        .map(Carrier::ProceduralSurface),
                )
                .chain(
                    geometry
                        .procedural_curves
                        .iter()
                        .map(Carrier::ProceduralCurve),
                )
        };
        let slots: HashMap<&str, usize, FastBuildHasher> = carriers()
            .enumerate()
            .map(|(slot, carrier)| (carrier.id().as_str(), slot))
            .collect();
        let mut uses = UseCounts::new(ctx.alloc_filled(total, 0_usize, "carrier uses")?);
        for carrier in carriers() {
            uses.record(|add| {
                carrier.visit_references(ctx, &mut |id| {
                    if let Some(&slot) = slots.get(id) {
                        add(slot);
                    }
                    Ok(())
                })
            })?;
        }
        let mut add = |id: &str| {
            if let Some(&slot) = slots.get(id) {
                uses.add(slot);
            }
        };
        visit_uses(ir, geometry, |use_| match use_ {
            CarrierUse::Surface(id) | CarrierUse::Curve(id) => add(id),
            CarrierUse::Pcurve(_) | CarrierUse::Point(_) => {}
        });
        for link in unknowns.iter().flat_map(UnknownRecord::links) {
            add(link);
        }

        let records: Vec<Carrier<'_>> = carriers().collect();
        let first = (records.iter().enumerate())
            .filter(|(_, carrier)| starts(**carrier))
            .map(|(slot, _)| slot)
            .collect();
        uses.release(first, |slot, freed_by| {
            keep[slot] = false;
            dropped.push(DroppedCarrier {
                freed_by: freed_by.map(|slot| records[slot].id().clone()),
                ..DroppedCarrier::new(
                    match records[slot] {
                        Carrier::Surface(_) => CarrierArena::Surfaces,
                        Carrier::Curve(_) => CarrierArena::Curves,
                        Carrier::ProceduralSurface(_) => CarrierArena::ProceduralSurfaces,
                        Carrier::ProceduralCurve(_) => CarrierArena::ProceduralCurves,
                    },
                    records[slot].id().clone(),
                )
            });
        });
    }
    if dropped.is_empty() {
        return Ok(dropped);
    }
    let mut keep = keep.into_iter();
    let mut kept = || keep.next().unwrap_or(true);
    ir.geometry.surfaces.retain(|_| kept());
    ir.geometry.curves.retain(|_| kept());
    ir.geometry.procedural_surfaces.retain(|_| kept());
    ir.geometry.procedural_curves.retain(|_| kept());
    Ok(dropped)
}

pub(crate) fn unreached_carriers(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<std::collections::BTreeSet<String>, CodecError> {
    if ir.fragment {
        return Ok(std::collections::BTreeSet::new());
    }
    Ok(unreached(
        ctx,
        crate::document::native_view::NativeView::new(ir, None),
        &ir.geometry,
    )?
    .into_iter()
    .map(|carrier| {
        let (CarrierUse::Surface(id)
        | CarrierUse::Curve(id)
        | CarrierUse::Pcurve(id)
        | CarrierUse::Point(id)) = carrier;
        id.to_owned()
    })
    .collect())
}

struct ReachedCarriers<'a> {
    carriers: BorrowedIdentities<'a, ReachedCarrier<'a>>,
    pending_curves: Vec<&'a Curve>,
    pending_pcurves: Vec<&'a Pcurve>,
}

struct ReachedCarrier<'a> {
    reached: bool,
    curve: Option<&'a Curve>,
    pcurve: Option<&'a Pcurve>,
}

impl<'a> ReachedCarriers<'a> {
    fn add(
        &mut self,
        id: &'a str,
        curve: Option<&'a Curve>,
        pcurve: Option<&'a Pcurve>,
        reached: bool,
    ) {
        self.carriers.insert(
            id,
            ReachedCarrier {
                reached: false,
                curve,
                pcurve,
            },
        );
        if reached {
            self.reach(id);
        }
    }

    fn reach(&mut self, id: &str) {
        if let Some(carrier) = self.carriers.get_mut(id) {
            if !carrier.reached {
                carrier.reached = true;
                self.pending_curves.extend(carrier.curve);
                self.pending_pcurves.extend(carrier.pcurve);
            }
        }
    }

    fn is_reached(&self, id: &str) -> bool {
        self.carriers.get(id).is_some_and(|carrier| carrier.reached)
    }
}

/// The surfaces, curves, pcurves, and points of `geometry` that nothing
/// reaches, in that order, each in arena order.
pub fn unreached<'a>(
    ctx: &DecodeContext<'_>,
    view: crate::document::native_view::NativeView<'_>,
    geometry: &'a crate::brep::Topology,
) -> Result<Vec<CarrierUse<'a>>, CodecError> {
    let mut carriers = ReachedCarriers {
        carriers: BorrowedIdentities::new(),
        pending_curves: Vec::new(),
        pending_pcurves: Vec::new(),
    };
    for surface in &geometry.surfaces {
        carriers.add(
            surface.id.as_str(),
            None,
            None,
            surface.source_object.is_some(),
        );
    }
    for curve in &geometry.curves {
        let reached = curve.source_object.is_some();
        carriers.add(curve.id.as_str(), Some(curve), None, reached);
    }
    view.for_each(|_, arena, records| {
        if arena == "unknowns" {
            for record in records.records() {
                for link in record.links() {
                    carriers.reach(link.as_ref());
                }
            }
        }
    });
    for pcurve in &geometry.pcurves {
        carriers.add(pcurve.id.as_str(), None, Some(pcurve), false);
    }
    for point in &geometry.points {
        carriers.add(point.id.as_str(), None, None, point.source_object.is_some());
    }
    visit_uses(view.ir, geometry, |use_| {
        let (CarrierUse::Surface(id)
        | CarrierUse::Curve(id)
        | CarrierUse::Pcurve(id)
        | CarrierUse::Point(id)) = use_;
        carriers.reach(id);
    });
    let owners = BorrowedIdentities::build(|add| {
        for surface in &geometry.surfaces {
            if let Some(construction) = surface.geometry.procedural_construction() {
                add(construction.as_str(), surface.id.as_str());
            }
        }
        for curve in &geometry.curves {
            if let Some(construction) = curve.geometry.procedural_construction() {
                add(construction.as_str(), curve.id.as_str());
            }
        }
    });
    let constructions = (geometry
        .procedural_surfaces
        .iter()
        .map(Carrier::ProceduralSurface))
    .chain(
        geometry
            .procedural_curves
            .iter()
            .map(Carrier::ProceduralCurve),
    );
    for construction in constructions {
        if let Some(owner) = owners.get_unique(construction.id().as_str()) {
            carriers.reach(owner);
        }
        construction.visit_references(ctx, &mut |id| {
            carriers.reach(id);
            Ok(())
        })?;
    }
    while let Some(curve) = carriers.pending_curves.pop() {
        Carrier::Curve(curve).visit_references(ctx, &mut |id| {
            carriers.reach(id);
            Ok(())
        })?;
    }
    while let Some(pcurve) = carriers.pending_pcurves.pop() {
        if let Some(support) = stated_support(pcurve) {
            carriers.reach(support.as_str());
        }
    }
    let mut unreached = Vec::new();
    macro_rules! collect_unreached {
        ($arena:ident, $use:ident) => {
            for entity in &geometry.$arena {
                let id = entity.id.as_str();
                if !carriers.is_reached(id) {
                    unreached.push(CarrierUse::$use(id));
                }
            }
        };
    }
    collect_unreached!(surfaces, Surface);
    collect_unreached!(curves, Curve);
    collect_unreached!(pcurves, Pcurve);
    collect_unreached!(points, Point);

    Ok(unreached)
}

#[cfg(test)]
mod tests;
