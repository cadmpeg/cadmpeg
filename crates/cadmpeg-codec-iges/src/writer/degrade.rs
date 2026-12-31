// SPDX-License-Identifier: Apache-2.0
//! Drops the faces and bodies that the IGES writer cannot encode, with the
//! records that only they use, and writes the rest (CADIR §3.3, §3.4).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{without_faces_and_bodies, NamedOutside};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::queries::body_reach::{BodyIndex, UsedRecord};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::Synthesis;
use crate::loss::IgesLossCode;

#[derive(Debug)]
pub(super) struct Unwritten {
    pub(super) error: CodecError,
    pub(super) records: BTreeSet<String>,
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
    pub(super) fn of(error: CodecError, records: BTreeSet<String>) -> Self {
        Self {
            error,
            records,
            also: Vec::new(),
            unjoined: false,
        }
    }

    pub(super) fn together(failures: Vec<Self>) -> Option<Self> {
        let mut failures = failures.into_iter();
        let mut first = failures.next()?;
        first.also.extend(failures);
        Some(first)
    }

    pub(super) fn or_naming(mut self, id: &str) -> Self {
        if self.records.is_empty() {
            self.records.insert(id.to_owned());
        }
        self
    }
}

pub(super) fn named<T>(
    id: &str,
    step: impl FnOnce() -> Result<T, Unwritten>,
) -> Result<T, Unwritten> {
    step().map_err(|unwritten| unwritten.or_naming(id))
}

pub(super) fn naming(id: &str) -> impl FnOnce(CodecError) -> Unwritten + '_ {
    move |error| Unwritten::from(error).or_naming(id)
}

pub(super) fn ends_the_write(error: &CodecError) -> bool {
    matches!(
        error,
        CodecError::ResourceLimit(_) | CodecError::UnsupportedTarget(_)
    )
}

pub(super) fn synthesize_dropping(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    version: crate::IgesVersion,
) -> Result<Synthesis, CodecError> {
    let Dropped {
        parts,
        mut losses,
        split_bodies,
        mut documents,
    } = parts_dropping(ctx, token, ir, version)?;
    match super::joined_parts(ctx, token, ir, parts, version) {
        Ok(mut synthesis) => {
            losses.append(&mut synthesis.losses);
            synthesis.losses = losses;
            synthesis.split_bodies = split_bodies;
            Ok(synthesis)
        }
        Err(error) if ends_the_write(&error) => Err(error),
        Err(error) => {
            let last = documents.pop();
            for document in &documents {
                losses.extend(omitted_records(document, &error));
            }
            let last = last.as_deref().unwrap_or(ir);
            empty_file(ctx, token, last, version, &error, losses)
        }
    }
}

pub(super) struct Dropped<'ir> {
    documents: Vec<Cow<'ir, CadIr>>,
    pub(super) parts: Vec<super::WrittenPart>,
    pub(super) losses: Vec<LossNote>,
    pub(super) split_bodies: BTreeMap<cadmpeg_ir::ids::BodyId, cadmpeg_ir::ids::BodyId>,
}

pub(super) fn parts_dropping<'ir>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &'ir CadIr,
    version: crate::IgesVersion,
) -> Result<Dropped<'ir>, CodecError> {
    let (complete, mut dropped) = super::complete_topology(ctx, ir, version)?;
    let mut pending = vec![complete];
    let mut documents = Vec::new();
    let mut parts = Vec::new();
    let mut split_bodies = BTreeMap::new();
    let mut outside = None;
    while let Some(mut document) = pending.pop() {
        if let Some([rest, sheets]) = super::mixed_shells::without_sheets(ctx, &document, version)?
        {
            pending.push(Cow::Owned(sheets));
            document = Cow::Owned(rest);
        }
        let unbounded = match super::vertex_loops::without_vertex_uses(&document, version) {
            Ok(Some((smaller, mut notes))) => {
                dropped.append(&mut notes);
                document = Cow::Owned(smaller);
                None
            }
            Ok(None) => None,
            Err(unwritten) => Some(unwritten),
        };
        if let Some((unjoined, mut notes, mut sources)) =
            super::unjoined::unjoined_open_shells(&document, version)
        {
            dropped.append(&mut notes);
            split_bodies.append(&mut sources);
            document = Cow::Owned(unjoined);
        }
        let part = match unbounded {
            Some(unwritten) => Err(unwritten),
            None => super::written_part(ctx, token, &document, version),
        };
        let unwritten = match part {
            Ok(part) => {
                parts.push(part);
                documents.push(document);
                continue;
            }
            Err(unwritten) if ends_the_write(&unwritten.error) => return Err(unwritten.error),
            Err(unwritten) => unwritten,
        };
        let mut further = unwritten.also.len();
        let uses = Uses::new(&document);
        let (mut culprits, mut notes) = Culprits::of(&uses, &unwritten, further);
        if culprits.faces.is_empty() && culprits.bodies.is_empty() {
            if let Some((smaller, mut notes)) = without_free_carriers(&document, &unwritten) {
                dropped.append(&mut notes);
                pending.push(Cow::Owned(smaller));
                continue;
            }
            if parts.is_empty() && pending.is_empty() {
                dropped.extend(omitted_records(&document, &unwritten.error));
                break;
            }
            dropped.extend(omitted_records(&document, &unwritten.error));
            continue;
        }
        let mut smaller = culprits.dropped_from(ctx, &document, &mut outside)?;
        // The trimmed surfaces of a document without B-rep topology pass other
        // checks, so no face that is checked there goes with the others here.
        while !unwritten.unjoined && further > 0 && !super::has_brep_topology(&smaller) {
            further /= 2;
            (culprits, notes) = Culprits::of(&uses, &unwritten, further);
            smaller = culprits.dropped_from(ctx, &document, &mut outside)?;
        }
        if smaller.geometry.faces.len() == document.geometry.faces.len()
            && smaller.geometry.bodies.len() == document.geometry.bodies.len()
        {
            if parts.is_empty() && pending.is_empty() {
                dropped.extend(omitted_records(&document, &unwritten.error));
                break;
            }
            dropped.extend(omitted_records(&document, &unwritten.error));
            continue;
        }
        dropped.append(&mut notes);
        pending.push(Cow::Owned(smaller));
    }
    if parts.is_empty() {
        let mut empty = ir.clone();
        empty.geometry = cadmpeg_ir::brep::Topology::default();
        parts.push(
            super::written_part(ctx, token, &empty, version)
                .map_err(|unwritten| unwritten.error)?,
        );
        documents.push(Cow::Owned(empty));
    }
    Ok(Dropped {
        parts,
        losses: dropped,
        split_bodies,
        documents,
    })
}

fn without_free_carriers(ir: &CadIr, unwritten: &Unwritten) -> Option<(CadIr, Vec<LossNote>)> {
    let cause = |id: &str| {
        std::iter::once(unwritten)
            .chain(&unwritten.also)
            .find(|failure| failure.records.contains(id))
    };
    // One failure can name a carrier that a body uses beside a free one. The
    // body's is dropped with its faces, not here.
    let free = free_records(ir);
    let named = |id: &str| free.contains(id) && cause(id).is_some();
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
        .filter_map(|id| {
            Some(IgesLossCode::WriterFreeGeometryOmitted.note(format!(
                "free record {id} was not written: {}",
                cause(id)?.error
            )))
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

fn empty_file(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    version: crate::IgesVersion,
    error: &CodecError,
    mut dropped: Vec<LossNote>,
) -> Result<Synthesis, CodecError> {
    let mut empty = ir.clone();
    empty.geometry = cadmpeg_ir::brep::Topology::default();
    let mut synthesis =
        super::synthesize(ctx, token, &empty, version).map_err(|unwritten| unwritten.error)?;
    dropped.extend(omitted_records(ir, error));
    dropped.append(&mut synthesis.losses);
    synthesis.losses = dropped;
    Ok(synthesis)
}

/// A loss for each body of `ir`, and for each record that no body uses, where
/// `error` leaves all of them out.
fn omitted_records(ir: &CadIr, error: &CodecError) -> Vec<LossNote> {
    let bodies = ir.geometry.bodies.iter().map(|body| {
        IgesLossCode::WriterBodyOmitted.note(format!(
            "body {} was not written, with its topology and the records only it uses: {error}",
            body.id
        ))
    });
    let free = free_records(ir).into_iter().map(|id| {
        IgesLossCode::WriterFreeGeometryOmitted
            .note(format!("free record {id} was not written: {error}"))
    });
    bodies.chain(free).collect()
}

fn free_records(ir: &CadIr) -> BTreeSet<&str> {
    let uses = Uses::new(ir);
    let geometry = &ir.geometry;
    let bodies = geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect::<BTreeSet<_>>();
    let surface_owners = geometry.procedural_surface_owners();
    let curve_owners = geometry.procedural_curve_owners();
    let used = |id: &str| uses.bodies.contains_key(id);
    geometry
        .identities()
        .filter(|id| {
            // A body walk reaches a construction only through its carrier.
            let carrier = surface_owners
                .get(id)
                .map(cadmpeg_ir::ids::SurfaceId::as_str)
                .or_else(|| curve_owners.get(id).map(cadmpeg_ir::ids::CurveId::as_str));
            !bodies.contains(id) && !used(id) && !carrier.is_some_and(used)
        })
        .collect()
}

struct Culprits {
    faces: BTreeSet<String>,
    bodies: BTreeSet<String>,
}

impl Culprits {
    fn of(uses: &Uses<'_>, unwritten: &Unwritten, further: usize) -> (Self, Vec<LossNote>) {
        let mut culprits = Self::named(uses, &unwritten.records);
        let mut notes = culprits.losses(&unwritten.error).collect::<Vec<_>>();
        for other in unwritten.also.iter().take(further) {
            let mut others = Self::named(uses, &other.records);
            if culprits.faces.is_empty() {
                others.faces.clear();
                others.bodies.retain(|body| !culprits.bodies.contains(body));
            } else {
                others.bodies.clear();
                others.faces.retain(|face| !culprits.faces.contains(face));
            }
            notes.extend(others.losses(&other.error));
            culprits.faces.append(&mut others.faces);
            culprits.bodies.append(&mut others.bodies);
        }
        (culprits, notes)
    }

    fn dropped_from(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        outside: &mut Option<NamedOutside>,
    ) -> Result<CadIr, CodecError> {
        without_faces_and_bodies(
            ctx,
            ir,
            &self.faces.iter().map(String::as_str).collect(),
            &self.bodies.iter().map(String::as_str).collect(),
            outside,
        )
    }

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

pub(super) fn face_users(ir: &CadIr, id: &str) -> BTreeSet<String> {
    Uses::new(ir)
        .faces
        .get(id)
        .into_iter()
        .flatten()
        .map(|face| (*face).to_owned())
        .collect()
}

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
