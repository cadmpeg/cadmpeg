// SPDX-License-Identifier: Apache-2.0
//! Arena lengths captured at a transaction boundary of a model.

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding};
use cadmpeg_ir::attributes::SourceAttribute;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::Drawing;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::{Curve, ProceduralCurve, ProceduralSurface, Surface};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};

mod private {
    pub trait Sealed {}
}

/// Entity type owned by one registry-declared neutral arena.
pub trait ArenaEntity: private::Sealed + EntitySchema + Sized {
    /// Returns this entity type's arena in `document`.
    fn arena(document: &CadIr) -> &Vec<Self>;

    /// Returns this entity type's mutable arena in `document`.
    fn arena_mut(document: &mut CadIr) -> &mut Vec<Self>;
}

/// Registry-complete arena lengths captured at a model transaction boundary.
#[derive(Debug)]
pub struct ModelCheckpoint {
    pub(crate) lengths: [usize; cadmpeg_ir::document::MODEL_ARENA_COUNT],
}

impl ModelCheckpoint {
    /// Capture a decoded document's arena lengths.
    pub fn capture(document: &CadIr) -> Self {
        Self {
            lengths: cadmpeg_ir::document::arena_lengths(document),
        }
    }

    fn length<T: ArenaEntity>(&self) -> usize {
        self.lengths[T::KIND.index()]
    }

    /// Returns the captured length of one typed arena.
    pub fn arena_len<T: ArenaEntity>(&self) -> usize {
        self.length::<T>()
    }

    /// Returns mutable entities of `T` added since this checkpoint.
    pub fn added_mut<'a, T: ArenaEntity>(&self, document: &'a mut CadIr) -> Option<&'a mut [T]> {
        T::arena_mut(document).get_mut(self.length::<T>()..)
    }

    /// Discards appended entities.
    ///
    /// This is an append-only checkpoint, not a snapshot of existing entities.
    /// Between capture and discard, callers must not remove, reorder, or modify
    /// entities that preceded the checkpoint.
    pub fn discard_appended(&self, document: &mut CadIr) -> Result<(), CodecError> {
        macro_rules! admit_truncation {
            ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {$(
                if document.$home.$field.len() < self.length::<$ty>() {
                    return Err(CodecError::malformed("checkpoint cannot restore removed entities"));
                }
            )*};
        }
        cadmpeg_ir::document::arena_registry!(admit_truncation);
        macro_rules! truncate_arenas {
            ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => { $(document.$home.$field.truncate(self.length::<$ty>());)* };
        }
        cadmpeg_ir::document::arena_registry!(truncate_arenas);
        Ok(())
    }

    /// Compare captured arena lengths.
    pub fn same_state(&self, other: &Self) -> bool {
        self.lengths == other.lengths
    }
}

macro_rules! impl_arena_entities {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        $(
            impl private::Sealed for $ty {}

            impl ArenaEntity for $ty {
                fn arena(document: &CadIr) -> &Vec<Self> {
                    &document.$home.$field
                }

                fn arena_mut(document: &mut CadIr) -> &mut Vec<Self> {
                    &mut document.$home.$field
                }
            }
        )*
    };
}

cadmpeg_ir::document::arena_registry!(impl_arena_entities);
