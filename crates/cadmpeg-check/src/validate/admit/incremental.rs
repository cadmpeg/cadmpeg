// SPDX-License-Identifier: Apache-2.0
//! Admission of independent appended graphs with combined validation for shared graphs.

use super::native_unknown_order;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding};
use cadmpeg_ir::attributes::SourceAttribute;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::Drawing;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::{Curve, ProceduralCurve, ProceduralSurface, Surface};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::{NativeConvertError, NativeRecord};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::report::check::ValidationReport;
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};
use std::collections::BTreeSet;

type Ids = std::collections::HashMap<String, bool, cadmpeg_ir::identity_hash::FastBuildHasher>;

pub(crate) enum CandidateScope {
    Appended,
    Detached,
}

#[derive(Debug)]
pub(crate) struct AdmittedState {
    identities: Ids,
    pub(crate) lengths: [usize; cadmpeg_ir::document::MODEL_ARENA_COUNT],
    pub(crate) annotations_admitted: bool,
    dirty_unknowns: BTreeSet<usize>,
}

impl AdmittedState {
    pub(crate) fn build(ir: &CadIr, format: &str, unknowns: &[UnknownRecord]) -> Self {
        let mut state = Self {
            identities: Ids::default(),
            lengths: cadmpeg_ir::document::arena_lengths(ir),
            annotations_admitted: true,
            dirty_unknowns: BTreeSet::new(),
        };
        macro_rules! add_neutral {
            ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {$(
                for entity in &ir.$home.$field { insert(&mut state.identities, entity.identity(), false); }
            )*};
        }
        cadmpeg_ir::document::arena_registry!(add_neutral);
        for (namespace, arenas) in ir.native.iter_any() {
            for (arena, records) in arenas.arenas() {
                if namespace == format && arena == "unknowns" {
                    continue;
                }
                for record in records {
                    insert(&mut state.identities, record.id(), true);
                }
            }
        }
        for record in unknowns {
            insert(&mut state.identities, record.id().as_str(), true);
        }
        state
    }

    pub(crate) fn dirty_unknown(&mut self, position: usize) {
        self.dirty_unknowns.insert(position);
    }

    pub(crate) fn probe(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        (format, unknowns): (&str, &[UnknownRecord]),
        changes: &Annotations,
        allowed: &super::Admission,
        (starts, scope): (
            [usize; cadmpeg_ir::document::MODEL_ARENA_COUNT],
            CandidateScope,
        ),
    ) -> Result<Option<Result<ValidationReport, NativeConvertError>>, CodecError> {
        let mut selected = (|| {
            let mut selected = Ids::default();
            macro_rules! add_selected {
                ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {$(
                    let start = starts[<$ty as EntitySchema>::KIND.index()];
                    for entity in ir.$home.$field.get(start..).ok_or_else(|| CodecError::malformed("admitted prefix was removed"))? {
                        insert(&mut selected, entity.identity(), false);
                    }
                )*};
            }
            cadmpeg_ir::document::arena_registry!(add_selected);
            Ok::<_, CodecError>(selected)
        })()?;
        let mut closed = matches!(scope, CandidateScope::Appended) || ir.native.is_empty();
        macro_rules! check_selected {
            ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {$(
                for entity in &ir.$home.$field[starts[<$ty as EntitySchema>::KIND.index()]..] {
                    if lookup(&self.identities, entity.identity()).is_some() { closed = false; }
                    entity.visit_references(ctx, &mut |target| {
                        if lookup(&selected, target).is_none() {
                            match lookup(&self.identities, target) {
                                Some(true) => { insert(&mut selected, target, true); }
                                _ => closed = false,
                            }
                        }
                        Ok(())
                    })?;
                }
            )*};
        }
        (|| {
            cadmpeg_ir::document::arena_registry!(check_selected);
            Ok::<_, CodecError>(())
        })()?;
        if !closed {
            return Ok(None);
        }
        for &position in &self.dirty_unknowns {
            let record = unknowns
                .get(position)
                .ok_or_else(|| CodecError::malformed("changed source record is absent"))?;
            if let Err(error) = native_unknown_order(std::slice::from_ref(record)) {
                return Ok(Some(Err(error)));
            }
            for target in record.links() {
                if lookup(&self.identities, target).is_none() && lookup(&selected, target).is_none()
                {
                    return Ok(None);
                }
            }
        }
        if allowed.annotations() {
            for id in changes.provenance.keys().chain(changes.exactness().keys()) {
                if lookup(&selected, id.as_str()) != Some(false) {
                    return Ok(None);
                }
            }
        }
        let mut candidate = CadIr::empty();
        candidate.tolerances = ir.tolerances;
        (|| {
            let mut dependencies = Vec::new();
            let mut ordered: Vec<_> = selected.iter().collect();
            ordered.sort_unstable_by(|left, right| left.0.cmp(right.0));
            for (id, native) in ordered {
                if *native {
                    let id = cadmpeg_ir::ids::Identity::new(id.to_owned())
                        .map_err(|error| CodecError::malformed(error.to_string()))?;
                    dependencies.push(NativeRecord::from_identity(id, None));
                }
            }
            if !dependencies.is_empty() {
                let arena = cadmpeg_core::nonblank_literal!("unknowns");
                let namespace = cadmpeg_ir::native::namespace_codec(format)?;
                let mut arenas = cadmpeg_ir::native::NativeNamespace::default();
                arenas.arenas_mut().insert(arena, dependencies);
                *candidate.native.namespace_any_mut(namespace) = arenas;
            }
            Ok::<_, CodecError>(())
        })()?;
        macro_rules! take_appended {
            ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {$(
                candidate.$home.$field.extend(ir.$home.$field.drain(starts[<$ty as EntitySchema>::KIND.index()]..));
            )*};
        }
        cadmpeg_ir::document::arena_registry!(take_appended);
        let result = if allowed.annotations() {
            super::admit_with_annotations(ctx, &candidate, changes, allowed)
        } else {
            super::admit(ctx, &candidate, allowed)
        };
        ir.geometry.append(candidate.geometry);
        ir.model.append(candidate.model);
        result.map(|report| Some(Ok(report)))
    }

    pub(crate) fn rewind(
        &mut self,
        ir: &CadIr,
        checkpoint: &crate::checkpoint::ModelCheckpoint,
    ) -> Result<(), CodecError> {
        macro_rules! remove_suffix {
            ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {$(
                let slot = <$ty as EntitySchema>::KIND.index();
                let start = self.lengths[slot].min(checkpoint.arena_len::<$ty>());
                for entity in ir.$home.$field.get(start..self.lengths[slot]).ok_or_else(|| CodecError::malformed("admitted suffix was removed before invalidation"))? {
                    self.identities.remove(entity.identity());
                }
                self.lengths[slot] = start;
            )*};
        }
        cadmpeg_ir::document::arena_registry!(remove_suffix);
        Ok(())
    }

    pub(crate) fn accept(&mut self, ir: &CadIr) -> Result<(), CodecError> {
        (|| {
            macro_rules! accept_appended {
                ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {$(
                    for entity in ir.$home.$field.get(self.lengths[<$ty as EntitySchema>::KIND.index()]..).ok_or_else(|| CodecError::malformed("admitted prefix was removed"))? { insert(&mut self.identities, entity.identity(), false); }
                )*};
            }
            cadmpeg_ir::document::arena_registry!(accept_appended);
            Ok::<_, CodecError>(())
        })()?;
        self.lengths = cadmpeg_ir::document::arena_lengths(ir);
        self.dirty_unknowns.clear();
        Ok(())
    }

    pub(crate) fn annotation_owners_resolve(&self, annotations: &Annotations) -> bool {
        for id in annotations
            .provenance
            .keys()
            .chain(annotations.exactness().keys())
        {
            if lookup(&self.identities, id.as_str()).is_none() {
                return false;
            }
        }
        true
    }
}

fn lookup(ids: &Ids, id: &str) -> Option<bool> {
    ids.get(id).copied()
}

fn insert(ids: &mut Ids, id: &str, native: bool) {
    if !ids.contains_key(id) {
        ids.insert(id.to_owned(), native);
    }
}

#[cfg(test)]
mod tests;
