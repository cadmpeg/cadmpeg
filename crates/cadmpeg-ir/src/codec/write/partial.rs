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

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::Value as Json;

use super::partial_topology_omitted;
use crate::document::{CadIr, Topology};
use crate::ids::{BodyId, RegionId, ShellId};
use crate::index::FastBuildHasher;
use crate::report::loss::LossNote;
use crate::topology::{radial_rings, Body, BodyKind, Coedge, Face, Loop, Region, Shell};
use cadmpeg_core::CodecError;

type FastSet<T> = HashSet<T, FastBuildHasher>;

/// The arenas whose records are left out where only removed records
/// referenced them.
const CARRIER_ARENAS: [&str; 8] = [
    "edges",
    "vertices",
    "points",
    "curves",
    "surfaces",
    "pcurves",
    "procedural_surfaces",
    "procedural_curves",
];

/// The arenas of the constructions, and the field of each that names the
/// carrier the construction defines.
const CONSTRUCTION_ARENAS: [(&str, &str); 2] = [
    ("procedural_surfaces", "surface"),
    ("procedural_curves", "curve"),
];

/// `ir` with its partial topology in the form a writer of another codec
/// writes, and the `export:face.partial` and `export:solid.partial` losses
/// that name what it leaves out, `form` saying what the writer writes for a
/// partial region. `None` where every face, shell, region, and body is
/// complete.
///
/// # Errors
///
/// Returns a malformed error where the geometry does not serialize.
pub fn without_partial_topology(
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
    drop_unreferenced(&mut out, &left_out, &mut None)?;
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

/// Takes the faces for which `out` holds out of `geometry` with their loops
/// and coedges, and closes every radial ring that ran through one of them.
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
/// Returns a malformed error where the document does not serialize.
pub fn without_faces_and_bodies(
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
    drop_unreferenced(&mut out, &left_out, outside)?;
    Ok(out)
}

/// Every string that a document holds outside its geometry, which includes the
/// id of each geometry record that a record outside the geometry names.
#[derive(Debug)]
pub struct NamedOutside(BTreeSet<String>);

impl NamedOutside {
    /// The strings `ir` holds outside its geometry. `ir` is unchanged on
    /// return.
    fn of(ir: &mut CadIr) -> Result<Self, CodecError> {
        let geometry = std::mem::take(&mut ir.geometry);
        let outside = to_json(ir);
        ir.geometry = geometry;
        let outside = outside?;
        let mut named = Vec::new();
        strings(&outside, &mut named);
        Ok(Self(named.into_iter().map(str::to_owned).collect()))
    }
}

/// Leaves out of `out` each carrier that only `left_out` referenced, keeping
/// those a record outside the geometry names. Fills `outside` from `out` where
/// it is `None`.
fn drop_unreferenced(
    out: &mut CadIr,
    left_out: &LeftOut,
    outside: &mut Option<NamedOutside>,
) -> Result<(), CodecError> {
    let mut removed = Vec::new();
    macro_rules! record_removed {
        ($($arena:ident),*) => {$(
            for record in &left_out.$arena {
                removed.push(to_json(record)?);
            }
        )*};
    }
    record_removed!(bodies, regions, shells, faces, loops, coedges);
    let named_outside = match outside {
        Some(named) => named,
        None => outside.insert(NamedOutside::of(out)?),
    };
    remove_unreferenced(&mut out.geometry, &removed, named_outside)
}

fn to_json<T: serde::Serialize>(record: &T) -> Result<Json, CodecError> {
    cadmpeg_core::serde_erase::to_json_value(record).map_err(CodecError::malformed)
}

/// Every string a JSON value holds.
fn strings<'a>(value: &'a Json, into: &mut Vec<&'a str>) {
    match value {
        Json::String(text) => into.push(text),
        Json::Array(items) => items.iter().for_each(|item| strings(item, into)),
        Json::Object(fields) => fields.values().for_each(|item| strings(item, into)),
        Json::Null | Json::Bool(_) | Json::Number(_) => {}
    }
}

/// Leaves out each record of a carrier arena that only `removed` referenced,
/// and in turn each that only records left out referenced. A record that a
/// record outside the geometry names, in `named_outside`, stays. A construction
/// names the carrier it defines, but it does not hold it: both leave together,
/// and stay together where another record names either.
fn remove_unreferenced(
    geometry: &mut Topology,
    removed: &[Json],
    named_outside: &NamedOutside,
) -> Result<(), CodecError> {
    let value = to_json(geometry)?;
    let Json::Object(arenas) = &value else {
        return Ok(());
    };
    let mut arena_of: BTreeMap<&str, &str> = BTreeMap::new();
    let mut records: Vec<(&str, &Json)> = Vec::new();
    for (arena, items) in arenas {
        for record in items.as_array().into_iter().flatten() {
            if let Some(id) = record.get("id").and_then(Json::as_str) {
                arena_of.insert(id, arena.as_str());
                records.push((id, record));
            }
        }
    }
    // The carrier of each construction, and the construction of each carrier.
    let mut carrier_of: BTreeMap<&str, &str> = BTreeMap::new();
    let mut construction_of: BTreeMap<&str, &str> = BTreeMap::new();
    for (arena, field) in CONSTRUCTION_ARENAS {
        for record in arenas
            .get(arena)
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let text = |field: &str| record.get(field).and_then(Json::as_str);
            if let (Some(id), Some(carrier)) = (text("id"), text(field)) {
                carrier_of.insert(id, carrier);
                construction_of.insert(carrier, id);
            }
        }
    }
    let references = |record: &'_ Json, own: Option<&str>| -> BTreeSet<String> {
        let mut found = Vec::new();
        strings(record, &mut found);
        found
            .into_iter()
            .filter(|id| Some(*id) != own && arena_of.contains_key(id))
            .map(str::to_owned)
            .collect()
    };
    let mut uses: BTreeMap<String, usize> = BTreeMap::new();
    let mut outgoing: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (id, record) in &records {
        let mut targets = references(record, Some(id));
        // Neither of a pair counts as a use of the other.
        for paired in [carrier_of.get(id), construction_of.get(id)]
            .into_iter()
            .flatten()
        {
            targets.remove(*paired);
        }
        for target in &targets {
            *uses.entry(target.clone()).or_default() += 1;
        }
        outgoing.insert(id, targets);
    }
    let mut pending: Vec<String> = removed
        .iter()
        .flat_map(|record| references(record, None))
        .collect();
    let mut left_out: BTreeSet<String> = BTreeSet::new();
    while let Some(id) = pending.pop() {
        let id = match carrier_of.get(id.as_str()) {
            Some(carrier) if !left_out.contains(*carrier) => (*carrier).to_owned(),
            _ => id,
        };
        let construction = construction_of.get(id.as_str()).copied();
        let constructed = construction.is_some_and(|construction| {
            named_outside.0.contains(construction)
                || uses.get(construction).copied().unwrap_or(0) != 0
        });
        let carrier = arena_of
            .get(id.as_str())
            .is_some_and(|arena| CARRIER_ARENAS.contains(arena));
        if !carrier
            || left_out.contains(&id)
            || named_outside.0.contains(&id)
            || constructed
            || uses.get(&id).copied().unwrap_or(0) != 0
        {
            continue;
        }
        left_out.insert(id.clone());
        for target in outgoing.get(id.as_str()).into_iter().flatten() {
            if let Some(count) = uses.get_mut(target) {
                *count = count.checked_sub(1).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "{target} is referenced by fewer records than are left out"
                    ))
                })?;
            }
            pending.push(target.clone());
        }
        pending.extend(construction.map(str::to_owned));
    }
    let keep = |id: &str| !left_out.contains(id);
    geometry.edges.retain(|record| keep(record.id.as_str()));
    geometry.vertices.retain(|record| keep(record.id.as_str()));
    geometry.points.retain(|record| keep(record.id.as_str()));
    geometry.curves.retain(|record| keep(record.id.as_str()));
    geometry.surfaces.retain(|record| keep(record.id.as_str()));
    geometry.pcurves.retain(|record| keep(record.id.as_str()));
    geometry
        .procedural_surfaces
        .retain(|record| keep(record.id.as_str()));
    geometry
        .procedural_curves
        .retain(|record| keep(record.id.as_str()));
    Ok(())
}

#[cfg(test)]
mod tests;
