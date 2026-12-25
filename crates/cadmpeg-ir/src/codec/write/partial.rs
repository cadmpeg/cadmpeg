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

use serde_json::Value as Json;

use super::partial_topology_omitted;
use crate::document::{CadIr, Topology};
use crate::geometry::carrier_use::UseCounts;
use crate::ids::{BodyId, RegionId, ShellId};
use crate::index::FastBuildHasher;
use crate::report::loss::LossNote;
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
#[derive(Debug, Default)]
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
        let mut add = |name: &str| -> Result<(), CodecError> {
            if !named.contains(name) {
                named.insert(name.to_owned());
            }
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
        // The records of these homes state no typed references.
        for home in [
            to_json(&ir.design)?,
            to_json(&ir.process)?,
            to_json(&ir.native)?,
        ] {
            visit_strings(&home, &mut add)?;
        }
        Ok(Self(named))
    }
}

/// Leaves out of `out` each record of a carrier arena that only `left_out`
/// referenced, and in turn each that only records left out referenced. A
/// carrier and its construction leave together, and stay together where
/// another record names either.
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
    // A use of a construction is a use of the carrier it defines, which alone
    // holds the construction.
    let curves = (geometry.curves.iter()).filter_map(|row| {
        Some((
            row.id.as_str(),
            row.geometry.procedural_construction()?.as_str(),
        ))
    });
    let surfaces = (geometry.surfaces.iter()).filter_map(|row| {
        Some((
            row.id.as_str(),
            row.geometry.procedural_construction()?.as_str(),
        ))
    });
    let pairs: Vec<(&str, usize, usize)> = curves
        .chain(surfaces)
        .filter_map(|(carrier, construction)| {
            Some((
                construction,
                *slots.get(construction)?,
                *slots.get(carrier)?,
            ))
        })
        .collect();
    let mut carrier_of: HashMap<usize, usize, FastBuildHasher> = HashMap::default();
    let mut construction_of: HashMap<usize, usize, FastBuildHasher> = HashMap::default();
    for (name, construction, carrier) in pairs {
        slots.insert(name, carrier);
        carrier_of.insert(construction, carrier);
        construction_of.insert(carrier, construction);
    }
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
    let mut own = 0..;
    macro_rules! hold {
        ($($arena:ident),*) => {$(
            for (record, own) in geometry.$arena.iter().zip(&mut own) {
                let pair = carrier_of.get(&own).copied().unwrap_or(own);
                uses.record(|add| {
                    if let Some(&construction) = construction_of.get(&own) {
                        add(construction);
                    }
                    record.visit_references(ctx, &mut |id| {
                        if let Some(&slot) = slots.get(id).filter(|slot| **slot != pair) {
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

fn to_json<T: serde::Serialize>(record: &T) -> Result<Json, CodecError> {
    cadmpeg_core::serde_erase::to_json_value(record).map_err(CodecError::malformed)
}

/// Visits every string a JSON value holds.
fn visit_strings(
    value: &Json,
    visit: &mut impl FnMut(&str) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    match value {
        Json::String(text) => visit(text),
        Json::Array(items) => items.iter().try_for_each(|item| visit_strings(item, visit)),
        Json::Object(fields) => (fields.values()).try_for_each(|item| visit_strings(item, visit)),
        Json::Null | Json::Bool(_) | Json::Number(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests;
