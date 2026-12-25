// SPDX-License-Identifier: Apache-2.0
//! Drops the faces and bodies that the IGES writer cannot encode, with the
//! records that only they use, and writes the rest (CADIR §3.3, §3.4).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{without_faces_and_bodies, NamedOutside};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::body_reach::{BodyIndex, UsedRecord};
use cadmpeg_ir::CadIr;

use super::Synthesis;
use crate::loss::IgesLossCode;

/// A failed write and the records whose removal the failure asks for.
#[derive(Debug)]
pub(super) struct Unwritten {
    pub(super) error: CodecError,
    pub(super) records: BTreeSet<String>,
    /// The failures of further faces that the same step found. Each stands
    /// whether or not the records of the others go.
    pub(super) also: Vec<Self>,
    /// Whether the faces failed as trimmed surfaces, each on its own. The
    /// faces of a shell pass other checks when too few of them are left to
    /// share an edge.
    pub(super) unjoined: bool,
}

impl From<CodecError> for Unwritten {
    fn from(error: CodecError) -> Self {
        Self::of(error, BTreeSet::new())
    }
}

impl Unwritten {
    /// The one failure `error`, which asks for the removal of `records`.
    pub(super) fn of(error: CodecError, records: BTreeSet<String>) -> Self {
        Self {
            error,
            records,
            also: Vec::new(),
            unjoined: false,
        }
    }

    /// The first of `failures` with the others; `None` where there is none.
    pub(super) fn together(failures: Vec<Self>) -> Option<Self> {
        let mut failures = failures.into_iter();
        let mut first = failures.next()?;
        first.also.extend(failures);
        Some(first)
    }

    /// Names `id` when no inner step named a record.
    pub(super) fn or_naming(mut self, id: &str) -> Self {
        if self.records.is_empty() {
            self.records.insert(id.to_owned());
        }
        self
    }
}

/// Runs the step that writes the record `id`. A failure that names no record
/// names `id`.
pub(super) fn named<T>(
    id: &str,
    step: impl FnOnce() -> Result<T, Unwritten>,
) -> Result<T, Unwritten> {
    step().map_err(|unwritten| unwritten.or_naming(id))
}

/// The failure of the record `id`.
pub(super) fn naming(id: &str) -> impl FnOnce(CodecError) -> Unwritten + '_ {
    move |error| Unwritten::from(error).or_naming(id)
}

/// An error that no smaller output avoids.
pub(super) fn ends_the_write(error: &CodecError) -> bool {
    matches!(
        error,
        CodecError::ResourceLimit(_) | CodecError::UnsupportedTarget(_)
    )
}

/// Synthesizes `ir`, with each open shell that `version` does not define
/// written as unjoined trimmed surfaces. Each time the write fails, drops the
/// faces, else the bodies, that use a record the failure names, else the
/// curves and surfaces it names that no face or body uses, and synthesizes
/// again; when the failure names none, writes the empty file. The faces that
/// one step refuses go together, each with its own reason.
pub(super) fn synthesize_dropping(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    version: crate::IgesVersion,
) -> Result<Synthesis, CodecError> {
    let mut document = Cow::Borrowed(ir);
    let mut dropped = Vec::new();
    let mut split_bodies = BTreeMap::new();
    // Each turn changes only the geometry of `document`.
    let mut outside = None;
    loop {
        if let Some((unjoined, mut notes, mut sources)) =
            super::unjoined::unjoined_open_shells(&document, version)
        {
            dropped.append(&mut notes);
            split_bodies.append(&mut sources);
            document = Cow::Owned(unjoined);
        }
        let unwritten = match super::synthesize(ctx, token, &document, version) {
            Ok(mut synthesis) => {
                dropped.append(&mut synthesis.losses);
                synthesis.losses = dropped;
                synthesis.split_bodies = split_bodies;
                return Ok(synthesis);
            }
            Err(unwritten) if ends_the_write(&unwritten.error) => return Err(unwritten.error),
            Err(unwritten) => unwritten,
        };
        let mut further = unwritten.also.len();
        let (mut culprits, mut notes) = Culprits::of(&document, &unwritten, further);
        if culprits.faces.is_empty() && culprits.bodies.is_empty() {
            let Some((smaller, mut notes)) = without_free_carriers(&document, &unwritten) else {
                return empty_file(ctx, token, &document, version, &unwritten.error, dropped);
            };
            dropped.append(&mut notes);
            document = Cow::Owned(smaller);
            continue;
        }
        let mut smaller = culprits.dropped_from(&document, &mut outside)?;
        // The trimmed surfaces of a document without B-rep topology pass other
        // checks, so no face that is checked there goes with the others here.
        while !unwritten.unjoined && further > 0 && !super::has_brep_topology(&smaller) {
            further /= 2;
            (culprits, notes) = Culprits::of(&document, &unwritten, further);
            smaller = culprits.dropped_from(&document, &mut outside)?;
        }
        if smaller.geometry.faces.len() == document.geometry.faces.len()
            && smaller.geometry.bodies.len() == document.geometry.bodies.len()
        {
            return empty_file(ctx, token, &document, version, &unwritten.error, dropped);
        }
        dropped.append(&mut notes);
        document = Cow::Owned(smaller);
    }
}

/// `ir` without the curves and surfaces that `unwritten` names, which no face
/// or body uses, and without the constructions that define them, with a loss
/// for each; `None` where `unwritten` names no curve and no surface.
fn without_free_carriers(ir: &CadIr, unwritten: &Unwritten) -> Option<(CadIr, Vec<LossNote>)> {
    let named = |id: &str| unwritten.records.contains(id);
    let geometry = &ir.geometry;
    let curves = geometry
        .curves
        .iter()
        .filter(|curve| named(curve.id.as_str()));
    let surfaces = geometry
        .surfaces
        .iter()
        .filter(|surface| named(surface.id.as_str()));
    let notes = curves
        .clone()
        .map(|curve| curve.id.as_str())
        .chain(surfaces.clone().map(|surface| surface.id.as_str()))
        .map(|id| {
            IgesLossCode::WriterFreeGeometryOmitted.note(format!(
                "free record {id} was not written: {}",
                unwritten.error
            ))
        })
        .collect::<Vec<_>>();
    if notes.is_empty() {
        return None;
    }
    let curve_constructions = curves
        .filter_map(|curve| curve.geometry.procedural_construction())
        .collect::<BTreeSet<_>>();
    let surface_constructions = surfaces
        .filter_map(|surface| surface.geometry.procedural_construction())
        .collect::<BTreeSet<_>>();
    let mut smaller = ir.clone();
    smaller
        .geometry
        .curves
        .retain(|curve| !named(curve.id.as_str()));
    smaller
        .geometry
        .surfaces
        .retain(|surface| !named(surface.id.as_str()));
    smaller
        .geometry
        .procedural_curves
        .retain(|construction| !curve_constructions.contains(&construction.id));
    smaller
        .geometry
        .procedural_surfaces
        .retain(|construction| !surface_constructions.contains(&construction.id));
    Some((smaller, notes))
}

/// The last step: every body goes, with each record that no body uses, and
/// the file holds what remains outside the geometry.
fn empty_file(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    version: crate::IgesVersion,
    error: &CodecError,
    mut dropped: Vec<LossNote>,
) -> Result<Synthesis, CodecError> {
    let mut empty = ir.clone();
    empty.geometry = cadmpeg_ir::document::Topology::default();
    let mut synthesis =
        super::synthesize(ctx, token, &empty, version).map_err(|unwritten| unwritten.error)?;
    dropped.extend(ir.geometry.bodies.iter().map(|body| {
        IgesLossCode::WriterBodyOmitted.note(format!(
            "body {} was not written, with its topology and the records only it uses: {error}",
            body.id
        ))
    }));
    dropped.extend(free_records(ir).into_iter().map(|id| {
        IgesLossCode::WriterFreeGeometryOmitted
            .note(format!("free record {id} was not written: {error}"))
    }));
    dropped.append(&mut synthesis.losses);
    synthesis.losses = dropped;
    Ok(synthesis)
}

/// The geometry records that no body uses, sorted.
fn free_records(ir: &CadIr) -> BTreeSet<&str> {
    let uses = Uses::new(ir);
    let geometry = &ir.geometry;
    geometry
        .points
        .iter()
        .map(|record| record.id.as_str())
        .chain(geometry.curves.iter().map(|record| record.id.as_str()))
        .chain(geometry.surfaces.iter().map(|record| record.id.as_str()))
        .chain(geometry.pcurves.iter().map(|record| record.id.as_str()))
        .chain(geometry.vertices.iter().map(|record| record.id.as_str()))
        .chain(geometry.edges.iter().map(|record| record.id.as_str()))
        .chain(geometry.coedges.iter().map(|record| record.id.as_str()))
        .chain(geometry.loops.iter().map(|record| record.id.as_str()))
        .chain(geometry.faces.iter().map(|record| record.id.as_str()))
        .chain(geometry.shells.iter().map(|record| record.id.as_str()))
        .chain(geometry.regions.iter().map(|record| record.id.as_str()))
        .filter(|id| !uses.bodies.contains_key(id))
        .collect()
}

/// The faces or bodies that one failed write needs.
struct Culprits {
    faces: BTreeSet<String>,
    bodies: BTreeSet<String>,
}

impl Culprits {
    /// What the failure `unwritten` and the first `further` of the others it
    /// found ask to drop, with a loss for each record. A face that two failures
    /// ask for goes with the reason of the first.
    fn of(ir: &CadIr, unwritten: &Unwritten, further: usize) -> (Self, Vec<LossNote>) {
        let uses = Uses::new(ir);
        let mut culprits = Self::named(&uses, &unwritten.records);
        let mut notes = culprits.losses(&unwritten.error).collect::<Vec<_>>();
        if !culprits.faces.is_empty() {
            for other in unwritten.also.iter().take(further) {
                let mut others = Self::named(&uses, &other.records);
                others.faces.retain(|face| !culprits.faces.contains(face));
                others.bodies.clear();
                notes.extend(others.losses(&other.error));
                culprits.faces.append(&mut others.faces);
            }
        }
        (culprits, notes)
    }

    /// `ir` without these faces and bodies.
    fn dropped_from(
        &self,
        ir: &CadIr,
        outside: &mut Option<NamedOutside>,
    ) -> Result<CadIr, CodecError> {
        without_faces_and_bodies(
            ir,
            &self.faces.iter().map(String::as_str).collect(),
            &self.bodies.iter().map(String::as_str).collect(),
            outside,
        )
    }

    /// The faces that use a named record, else the bodies that use one.
    fn named(uses: &Uses<'_>, records: &BTreeSet<String>) -> Self {
        let users = |map: &BTreeMap<&str, BTreeSet<&str>>| {
            records
                .iter()
                .filter_map(|id| map.get(id.as_str()))
                .flatten()
                .map(|user| (*user).to_owned())
                .collect::<BTreeSet<_>>()
        };
        let faces = users(&uses.faces);
        let bodies = if faces.is_empty() {
            users(&uses.bodies)
        } else {
            BTreeSet::new()
        };
        Self { faces, bodies }
    }

    fn losses(&self, error: &CodecError) -> impl Iterator<Item = LossNote> + '_ {
        let error = error.to_string();
        let faces = self.faces.iter().map({
            let error = error.clone();
            move |face| {
                IgesLossCode::WriterFaceOmitted.note(format!(
                    "face {face} was not written, with the records only it uses: {error}"
                ))
            }
        });
        let bodies = self.bodies.iter().map(move |body| {
            IgesLossCode::WriterBodyOmitted.note(format!(
                "body {body} was not written, with its topology and the records only it uses: {error}"
            ))
        });
        faces.chain(bodies)
    }
}

/// The faces of `ir` that use the record `id`.
pub(super) fn face_users(ir: &CadIr, id: &str) -> BTreeSet<String> {
    Uses::new(ir)
        .faces
        .get(id)
        .into_iter()
        .flatten()
        .map(|face| (*face).to_owned())
        .collect()
}

/// For each record id, the faces and the bodies that use it ([`BodyIndex`]).
struct Uses<'ir> {
    faces: BTreeMap<&'ir str, BTreeSet<&'ir str>>,
    bodies: BTreeMap<&'ir str, BTreeSet<&'ir str>>,
}

impl<'ir> Uses<'ir> {
    fn new(ir: &'ir CadIr) -> Self {
        fn users<'ir>(
            index: &BodyIndex<'ir>,
            starts: impl Iterator<Item = UsedRecord<'ir>>,
        ) -> BTreeMap<&'ir str, BTreeSet<&'ir str>> {
            let mut users = BTreeMap::<_, BTreeSet<_>>::new();
            for start in starts {
                index.walk(start, |record| {
                    users
                        .entry(record.as_str())
                        .or_default()
                        .insert(start.as_str())
                });
            }
            users
        }
        let geometry = &ir.geometry;
        let index = BodyIndex::new(geometry);
        let faces = geometry.faces.iter();
        let bodies = geometry.bodies.iter();
        Self {
            faces: users(&index, faces.map(|face| UsedRecord::Face(&face.id))),
            bodies: users(&index, bodies.map(|body| UsedRecord::Body(&body.id))),
        }
    }
}

#[cfg(test)]
mod tests;
