// SPDX-License-Identifier: Apache-2.0
//! The geometry a writer of another codec writes where the document holds
//! partial topology (§3.4, Content the target cannot hold).
//!
//! A partial face is not written. A region that is marked, or that holds a
//! marked shell or a partial face, is written as its stated shells and never
//! as a solid. [`without_partial_topology`] gives a writer that writes only
//! complete topology the document in that form: each partial face, its
//! loops, and their coedges are left out; every radial ring that ran through
//! a coedge left out closes past it; a carrier, edge, vertex, point, or
//! pcurve that only the records left out referenced is left out with them;
//! every mark is cleared, a marked region listing all of its stated shells;
//! and a solid body that holds such a region becomes a sheet body, which a
//! writer writes as shells.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::partial_topology_omitted;
use crate::brep::Topology;
use crate::design::selection::{MemberOrder, PickDomain, PickResolution, Picked, Picks, Selection};
use crate::design::walk::{Visit, Walk};
use crate::document::CadIr;
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, RegionId, ShellId};
use crate::process::operation::{GeometrySource, ToolAxisControl};
use crate::process::stock::{StockRule, Wcs, WcsOrientation, WcsOrigin};
use crate::process::technology::TabPlacement;
use crate::queries::carrier_use::UseCounts;
use crate::report::loss::LossNote;
use crate::schema::rewrite::typed::RewriteIdentities;
use crate::schema::EntitySchema;
use crate::topology::{radial_rings, Body, BodyKind, Coedge, Face, Loop, Region, Shell};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

type FastSet<T> = HashSet<T, FastBuildHasher>;

/// Calls `$callback` with the arenas whose records are left out where only
/// removed records referenced them.
macro_rules! carrier_arenas {
    ($callback:ident) => {
        $callback!(
            edges,
            vertices,
            points,
            curves,
            surfaces,
            pcurves,
            procedural_surfaces,
            procedural_curves
        )
    };
}

macro_rules! names {
    ($($arena:ident),*) => { [$(stringify!($arena)),*] };
}

const CARRIER_ARENAS: [&str; 8] = carrier_arenas!(names);

/// `ir` with its partial topology in the form a writer of another codec
/// writes, and the `export:face.partial` and `export:solid.partial` losses
/// that name what it leaves out, `form` saying what the writer writes for a
/// partial region. `None` where every face, shell, region, and body is
/// complete.
///
/// # Errors
///
/// Returns a malformed error where the design does not serialize, and the
/// nesting refusal of `ctx`.
pub fn without_partial_topology(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    format: &str,
    form: &str,
) -> Result<Option<(CadIr, Vec<LossNote>)>, CodecError> {
    let geometry = &ir.geometry;
    let lists = geometry.child_lists();
    let partial_faces: BTreeSet<&str> = geometry
        .faces
        .iter()
        .filter(|face| face.loops.is_partial())
        .map(|face| face.id.as_str())
        .collect();
    let partial_bodies: BTreeSet<&str> = geometry
        .regions
        .iter()
        .filter(|region| lists.complete_shells(region).is_none())
        .map(|region| region.body.as_str())
        .collect();
    if partial_faces.is_empty() && partial_bodies.is_empty() {
        return Ok(None);
    }
    let losses = partial_topology_omitted(format, geometry, form);

    let mut out = ir.clone();
    let written = &mut out.geometry;
    let left_out = take_faces(written, |face| partial_faces.contains(face.id.as_str()));
    for region in &mut written.regions {
        if region.unstated.take().is_some() {
            let stated: Vec<ShellId> = region.stated_shells().cloned().collect();
            region.set_shells(stated);
        }
    }
    for shell in &mut written.shells {
        shell.unstated = None;
    }
    for body in &mut written.bodies {
        body.unstated = None;
        if body.kind == BodyKind::Solid && partial_bodies.contains(body.id.as_str()) {
            body.kind = BodyKind::Sheet;
        }
    }
    drop_unreferenced(ctx, &mut out, &left_out, &mut None)?;
    Ok(Some((out, losses)))
}

/// The topology that [`leave_out`] takes out of a geometry, and the owners
/// that it opens.
#[derive(Debug, Default, cadmpeg_derive::New)]
pub struct LeftOut {
    /// The bodies left out.
    pub bodies: Vec<Body>,
    /// The regions left out.
    pub regions: Vec<Region>,
    /// The shells left out.
    pub shells: Vec<Shell>,
    /// The faces left out.
    pub faces: Vec<Face>,
    /// The loops of the faces left out.
    pub loops: Vec<Loop>,
    /// The coedges of the loops left out.
    pub coedges: Vec<Coedge>,
    /// The shells that lost a face and stay.
    pub opened_shells: BTreeSet<ShellId>,
    /// The bodies that lost a face and stay.
    pub opened_bodies: BTreeSet<BodyId>,
}

impl LeftOut {
    /// The identity of each record left out.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        let Self {
            bodies,
            regions,
            shells,
            faces,
            loops,
            coedges,
            opened_shells: _,
            opened_bodies: _,
        } = self;
        (bodies.iter().map(|row| row.id.as_str()))
            .chain(regions.iter().map(|row| row.id.as_str()))
            .chain(shells.iter().map(|row| row.id.as_str()))
            .chain(faces.iter().map(|row| row.id.as_str()))
            .chain(loops.iter().map(|row| row.id.as_str()))
            .chain(coedges.iter().map(|row| row.id.as_str()))
    }
}

/// Takes the faces for which `faces` holds and the bodies for which `bodies`
/// holds out of `geometry` (§3.4, Content the target cannot hold): each face
/// with its loops and their coedges, and each body with its regions, their
/// shells, and those shells' faces. Every radial ring that ran through a
/// coedge taken out closes past it. A shell left with no face, wire edge, or
/// free vertex is taken out, then a region left with no shell, then a body
/// left with no region.
///
/// An opened shell stays one shell also where its faces no longer connect
/// ([`crate::topology::shell_components`] splits it), an opened body keeps
/// its kind, and the carriers, edges, and vertices that nothing uses now stay.
pub fn leave_out(
    geometry: &mut Topology,
    faces: impl Fn(&Face) -> bool,
    bodies: impl Fn(&Body) -> bool,
) -> LeftOut {
    let bodies: Vec<Body> = geometry
        .bodies
        .extract_if(.., |body| bodies(body))
        .collect();
    let gone: FastSet<&str> = bodies.iter().map(|body| body.id.as_str()).collect();
    let mut regions: Vec<Region> = geometry
        .regions
        .extract_if(.., |region| gone.contains(region.body.as_str()))
        .collect();
    let gone: FastSet<&str> = regions.iter().map(|region| region.id.as_str()).collect();
    let mut shells: Vec<Shell> = geometry
        .shells
        .extract_if(.., |shell| gone.contains(shell.region.as_str()))
        .collect();
    let gone: FastSet<&str> = shells.iter().map(|shell| shell.id.as_str()).collect();
    let mut left_out = take_faces(geometry, |face| {
        faces(face) || gone.contains(face.shell.as_str())
    });

    let mut opened_shells: BTreeSet<ShellId> = left_out
        .faces
        .iter()
        .map(|face| &face.shell)
        .filter(|shell| !gone.contains(shell.as_str()))
        .cloned()
        .collect();
    let opened_regions: BTreeSet<RegionId> = geometry
        .shells
        .iter()
        .filter(|shell| opened_shells.contains(&shell.id))
        .map(|shell| shell.region.clone())
        .collect();
    let faced: FastSet<&str> = geometry
        .faces
        .iter()
        .map(|face| face.shell.as_str())
        .collect();
    let emptied: Vec<Shell> = geometry
        .shells
        .extract_if(.., |shell| {
            opened_shells.contains(&shell.id)
                && !faced.contains(shell.id.as_str())
                && shell.members.is_empty()
        })
        .collect();
    for shell in &emptied {
        opened_shells.remove(&shell.id);
    }
    if !emptied.is_empty() {
        let emptied: FastSet<&str> = emptied.iter().map(|shell| shell.id.as_str()).collect();
        for region in &mut geometry.regions {
            region.retain_stated_shells(|shell| !emptied.contains(shell.as_str()));
        }
    }
    shells.extend(emptied);

    let mut opened_bodies: BTreeSet<BodyId> = geometry
        .regions
        .iter()
        .filter(|region| opened_regions.contains(&region.id))
        .map(|region| region.body.clone())
        .collect();
    regions.extend(geometry.regions.extract_if(.., |region| {
        opened_regions.contains(&region.id) && region.stated_shells().next().is_none()
    }));
    let held: FastSet<&str> = geometry
        .regions
        .iter()
        .map(|region| region.body.as_str())
        .collect();
    let emptied: Vec<Body> = geometry
        .bodies
        .extract_if(.., |body| {
            opened_bodies.contains(&body.id) && !held.contains(body.id.as_str())
        })
        .collect();
    for body in &emptied {
        opened_bodies.remove(&body.id);
    }
    left_out.bodies = bodies;
    left_out.bodies.extend(emptied);
    left_out.regions = regions;
    left_out.shells = shells;
    left_out.opened_shells = opened_shells;
    left_out.opened_bodies = opened_bodies;
    left_out
}

fn take_faces(geometry: &mut Topology, out: impl Fn(&Face) -> bool) -> LeftOut {
    let faces: Vec<Face> = geometry.faces.extract_if(.., |face| out(face)).collect();
    let gone: FastSet<&str> = faces.iter().map(|face| face.id.as_str()).collect();
    let loops: Vec<Loop> = geometry
        .loops
        .extract_if(.., |loop_| gone.contains(loop_.face.as_str()))
        .collect();
    let gone: FastSet<&str> = loops.iter().map(|loop_| loop_.id.as_str()).collect();
    let coedges: Vec<Coedge> = geometry
        .coedges
        .extract_if(.., |coedge| gone.contains(coedge.owner_loop.as_str()))
        .collect();
    radial_rings::close(
        &mut geometry.coedges,
        coedges
            .iter()
            .map(|coedge| (coedge.id.as_str(), &coedge.radial_next)),
    );
    LeftOut {
        faces,
        loops,
        coedges,
        ..LeftOut::default()
    }
}

/// `ir` without the faces `faces` and the bodies `bodies`, as a writer writes
/// a document from which it drops them, by the rules of [`leave_out`]. A solid
/// body that loses a face becomes a sheet body, which a writer writes as
/// shells. A carrier, edge, vertex, point, or pcurve that only the records left
/// out referenced is left out with them.
///
/// `outside` is filled where it is `None`. A caller that drops in turns from
/// documents that differ only in their geometry passes one `outside` to every
/// turn; any other caller passes `None`.
///
/// # Errors
///
/// Returns a malformed error where the design does not serialize, and the
/// nesting refusal of `ctx`.
pub fn without_faces_and_bodies(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    faces: &BTreeSet<&str>,
    bodies: &BTreeSet<&str>,
    outside: &mut Option<NamedOutside>,
) -> Result<CadIr, CodecError> {
    let mut out = ir.clone();
    let left_out = leave_out(
        &mut out.geometry,
        |face| faces.contains(face.id.as_str()),
        |body| bodies.contains(body.id.as_str()),
    );
    for body in &mut out.geometry.bodies {
        if body.kind == BodyKind::Solid && left_out.opened_bodies.contains(&body.id) {
            body.kind = BodyKind::Sheet;
        }
    }
    drop_unreferenced(ctx, &mut out, &left_out, outside)?;
    Ok(out)
}

/// The names that the records outside the geometry use.
#[derive(Debug)]
pub struct NamedOutside(HashSet<String, FastBuildHasher>);

impl NamedOutside {
    fn of(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<Self, CodecError> {
        let mut named = HashSet::default();
        let mut insert = |name: &str| {
            if !named.contains(name) {
                named.insert(name.to_owned());
            }
        };
        let mut add = |name: &str| -> Result<(), CodecError> {
            insert(name);
            Ok(())
        };
        macro_rules! model {
            ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
                $(if stringify!($home) != "geometry" {
                    for record in &ir.$home.$field {
                        record.visit_references(ctx, &mut add)?;
                    }
                })*
            };
        }
        crate::document::arena_registry!(model);
        let mut picks = PickEntityRefs(&mut insert);
        let design = &ir.design;
        macro_rules! walk_design {
            ($($arena:ident),*) => {$(
                for record in &design.$arena {
                    record.walk(ctx, &mut picks)?;
                }
            )*};
        }
        walk_design!(
            scopes,
            containers,
            features,
            sketches,
            sketch_entities,
            sketch_constraints,
            spatial_sketches,
            spatial_sketch_entities,
            spatial_sketch_constraints,
            sheet_metal_rules,
            parameters,
            programs,
            configurations,
            arrangements,
            publications
        );
        for (_, _, definition) in design.overridden_feature_definitions() {
            definition.walk(ctx, &mut picks)?;
        }
        for entity in design.names.entries().keys() {
            picks.0(entity.id());
        }
        let deltas = design
            .evaluations
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref())
            .map(|content| &content.delta)
            .chain(
                ir.process
                    .states
                    .iter()
                    .filter_map(|state| state.content.as_ref())
                    .map(|content| &content.delta),
            );
        for delta in deltas {
            delta.records.visit_identity_references(ctx, &mut |id| {
                picks.0(id);
                Ok(())
            })?;
            for entity in delta.names.keys() {
                picks.0(entity.id());
            }
            for removed in &delta.removed {
                picks.0(removed.id());
            }
        }
        for setup in &ir.process.setups {
            if let Some(fixtures) = &setup.fixtures {
                picks.selection(fixtures)?;
            }
            for workpiece in &setup.workpieces {
                picks.selection(&workpiece.workpiece)?;
            }
            if let Some(stock) = &setup.stock {
                match &stock.value {
                    Some(StockRule::Solid { selection, .. }) => picks.selection(selection)?,
                    Some(StockRule::RelativeCylinder(cyl)) => {
                        if let Some(axis) = &cyl.axis {
                            axis.construction.walk(ctx, &mut picks)?;
                        }
                    }
                    _ => {}
                }
            }
            visit_wcs(ctx, &setup.wcs, &mut picks)?;
        }
        for operation in &ir.process.operations {
            for geometry in &operation.geometry {
                match &geometry.source {
                    GeometrySource::Selection(selections) => {
                        for selection in selections {
                            picks.selection(&selection.selection)?;
                        }
                    }
                    GeometrySource::Points(points) => {
                        for point in points {
                            point.construction.walk(ctx, &mut picks)?;
                        }
                    }
                    GeometrySource::Direction(direction) => {
                        direction.construction.walk(ctx, &mut picks)?;
                    }
                    GeometrySource::Axis(axis) => axis.construction.walk(ctx, &mut picks)?,
                    GeometrySource::Profile(profile) => {
                        profile.plane.walk(ctx, &mut picks)?;
                        for curve in &profile.curves {
                            if let Some(source) = &curve.source {
                                picks.selection(source)?;
                            }
                        }
                    }
                }
            }
            if let Some(tool_frame) = &operation.tool_frame {
                visit_wcs(ctx, tool_frame, &mut picks)?;
            }
            match &operation.tool_axis {
                Some(ToolAxisControl::InPlane { plane }) => picks.selection(&plane.selection)?,
                Some(ToolAxisControl::ThroughLine { line }) => picks.selection(&line.selection)?,
                Some(
                    ToolAxisControl::NormalToSurface { surfaces }
                    | ToolAxisControl::AlongRuling { surfaces },
                ) => picks.selection(&surfaces.selection)?,
                Some(ToolAxisControl::Native(_)) | None => {}
            }
            if let Some(tabs) = &operation.technology.tabs {
                if let TabPlacement::AtPoints(points) = &tabs.placement {
                    for point in points {
                        point.construction.walk(ctx, &mut picks)?;
                    }
                }
            }
        }
        for codec in ir.native.0.keys() {
            if let Ok(stubs) = ir.native_unknowns(codec.as_str()) {
                for stub in stubs {
                    for link in &stub.links {
                        insert(link.as_str());
                    }
                }
            }
        }
        Ok(Self(named))
    }
}

fn visit_wcs(
    ctx: &DecodeContext<'_>,
    wcs: &Wcs,
    picks: &mut PickEntityRefs<'_>,
) -> Result<(), CodecError> {
    match wcs.orientation.as_ref().and_then(|c| c.value.as_ref()) {
        Some(WcsOrientation::Frame(frame)) => frame.construction.walk(ctx, picks)?,
        Some(WcsOrientation::Axes {
            primary, secondary, ..
        }) => {
            primary.direction.construction.walk(ctx, picks)?;
            secondary.direction.construction.walk(ctx, picks)?;
        }
        Some(WcsOrientation::Model | WcsOrientation::Native(_)) | None => {}
    }
    if let Some(WcsOrigin::Point(point)) = wcs.origin.as_ref().and_then(|c| c.value.as_ref()) {
        point.construction.walk(ctx, picks)?;
    }
    Ok(())
}

struct PickEntityRefs<'a>(&'a mut dyn FnMut(&str));

impl PickEntityRefs<'_> {
    fn visit_picked(&mut self, pick: &Picked) {
        for entity in pick.resolved.iter().flatten() {
            (self.0)(entity.id());
        }
        if let Some(PickResolution::Unresolved(unresolved)) = &pick.resolution {
            for entity in unresolved.candidates.iter().flatten() {
                (self.0)(entity.id());
            }
        }
        if let Some(PickDomain::Limits { start, end }) = &pick.domain {
            for limit in start.iter().chain(end) {
                self.visit_picked(limit);
            }
        }
    }
}

impl<'a> Visit<'a> for PickEntityRefs<'_> {
    fn selection<O: MemberOrder>(&mut self, selection: &'a Selection<O>) -> Result<(), CodecError> {
        match &selection.picks {
            Picks::Unread => {}
            Picks::Named(members) => {
                for pick in members.as_slice() {
                    self.visit_picked(pick);
                }
            }
            Picks::Rule {
                terms,
                excluded,
                resolved,
            } => {
                for term in terms.iter().chain(excluded) {
                    for pick in term.seeds.as_slice() {
                        self.visit_picked(pick);
                    }
                }
                if let Some(resolved) = resolved {
                    for pick in resolved.as_slice() {
                        self.visit_picked(pick);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Leaves out of `out` each record of a carrier arena that only `left_out`
/// referenced, and in turn each that only records left out referenced.
/// Fills `outside` from `out` where it is `None`.
fn drop_unreferenced(
    ctx: &DecodeContext<'_>,
    out: &mut CadIr,
    left_out: &LeftOut,
    outside: &mut Option<NamedOutside>,
) -> Result<(), CodecError> {
    let geometry = &out.geometry;
    let mut slots: HashMap<&str, usize, FastBuildHasher> = HashMap::default();
    let mut unused = Vec::new();
    macro_rules! number {
        ($($arena:ident),*) => {$(
            for record in &geometry.$arena {
                slots.insert(record.id.as_str(), unused.len());
                unused.push(0);
            }
        )*};
    }
    carrier_arenas!(number);
    let mut first = BTreeSet::new();
    macro_rules! begin {
        ($($arena:ident),*) => {$(
            for record in &left_out.$arena {
                record.visit_references(ctx, &mut |id| {
                    first.extend(slots.get(id));
                    Ok(())
                })?;
            }
        )*};
    }
    begin!(bodies, regions, shells, faces, loops, coedges);
    if first.is_empty() {
        return Ok(());
    }

    let mut uses = UseCounts::new(unused);
    macro_rules! hold {
        ($($arena:ident),*) => {$(
            for record in &geometry.$arena {
                uses.record(|add| {
                    record.visit_references(ctx, &mut |id| {
                        if let Some(&slot) = slots.get(id) {
                            add(slot);
                        }
                        Ok(())
                    })
                })?;
            }
        )*};
    }
    carrier_arenas!(hold);
    let mut add = |id: &str| -> Result<(), CodecError> {
        if let Some(&slot) = slots.get(id) {
            uses.add(slot);
        }
        Ok(())
    };
    macro_rules! hold_topology {
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
            $(if stringify!($home) == "geometry" && !CARRIER_ARENAS.contains(&stringify!($field)) {
                for record in &out.$home.$field {
                    record.visit_references(ctx, &mut add)?;
                }
            })*
        };
    }
    crate::document::arena_registry!(hold_topology);
    let named = match outside {
        Some(named) => named,
        None => outside.insert(NamedOutside::of(ctx, out)?),
    };
    for name in &named.0 {
        add(name)?;
    }

    let mut dropped: FastSet<usize> = FastSet::default();
    uses.release(first.into_iter().collect(), |slot, _| {
        dropped.insert(slot);
    });
    let mut slot = 0..;
    macro_rules! retain {
        ($($arena:ident),*) => {$(
            out.geometry
                .$arena
                .retain(|_| slot.next().is_none_or(|slot| !dropped.contains(&slot)));
        )*};
    }
    carrier_arenas!(retain);
    Ok(())
}

#[cfg(test)]
mod tests;
