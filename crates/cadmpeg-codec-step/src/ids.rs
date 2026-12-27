// SPDX-License-Identifier: Apache-2.0
//! Codec-owned STEP identity builders.
//!
//! Every mint path composes `<format>:<scope>:<kind>#<key>` from parts that
//! already hold the identity grammar, so a two-component id such as
//! `step:signature#0` cannot be produced and no mint path can fail.

use cadmpeg_ir::codec::FormatId;
use cadmpeg_ir::ids::{Identity, IdentityComponent, IdentityKey, IdentityNamespace, UnknownId};

pub(crate) type IdentityKind = IdentityComponent;

const FORMAT: FormatId = cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT);

static SCOPE_FILE: IdentityComponent = cadmpeg_ir::identity_component!("file");

static SCOPE_DATA: IdentityComponent = cadmpeg_ir::identity_component!("data");

static SCOPE_PRODUCT: IdentityComponent = cadmpeg_ir::identity_component!("product");

static SCOPE_PRESENTATION: IdentityComponent = cadmpeg_ir::identity_component!("presentation");

static SCOPE_CONSTRUCTION: IdentityComponent = cadmpeg_ir::identity_component!("construction");

static SCOPE_TESSELLATION: IdentityComponent = cadmpeg_ir::identity_component!("tessellation");

static SCOPE_DRAWING: IdentityComponent = cadmpeg_ir::identity_component!("drawing");

static SCOPE_CSG: IdentityComponent = cadmpeg_ir::identity_component!("csg");

static SCOPE_DESIGN: IdentityComponent = cadmpeg_ir::identity_component!("design");

/// The `<kind>` component a source literal spells.
///
/// The literal is checked in the initializer of a `static` item, so a literal
/// outside the kind grammar is an E0080 under `cargo check`.
macro_rules! kind {
    ($literal:literal) => {{
        static KIND: $crate::ids::IdentityKind = cadmpeg_ir::identity_component!($literal);
        &KIND
    }};
}

pub(crate) use kind;

/// The `<key>` component a source literal spells.
///
/// The literal is checked in the initializer of a `static` item, so a literal
/// outside the key grammar is an E0080 under `cargo check`. Compose a longer
/// key from these with [`IdentityKey::dash`], [`IdentityKey::colon`] and
/// [`IdentityKey::then`], each of which keeps the grammar.
macro_rules! key_word {
    ($literal:literal) => {{
        static KEY_WORD: cadmpeg_ir::ids::IdentityKey = cadmpeg_ir::identity_key!($literal);
        KEY_WORD.clone()
    }};
}

pub(crate) use key_word;

#[must_use]
pub(crate) fn signature(index: usize) -> UnknownId {
    file(kind!("signature"), index).into()
}

pub(crate) fn header(offset: usize) -> UnknownId {
    file(kind!("header"), offset).into()
}

pub(crate) fn omitted_record(offset: usize) -> UnknownId {
    file(kind!("omitted"), offset).into()
}

#[must_use]
pub(crate) fn zip_declaration(offset: u64) -> UnknownId {
    file(kind!("zip-declaration"), offset).into()
}

fn scoped(scope: &IdentityComponent, kind: &IdentityKind, key: impl Into<IdentityKey>) -> Identity {
    let namespace = IdentityNamespace::from_components(FORMAT, scope, kind);
    Identity::compose(&namespace, key)
}

#[must_use]
pub(crate) fn file(kind: &IdentityKind, key: impl Into<IdentityKey>) -> Identity {
    scoped(&SCOPE_FILE, kind, key)
}

#[must_use]
pub(crate) fn data(kind: &IdentityKind, key: impl Into<IdentityKey>) -> Identity {
    scoped(&SCOPE_DATA, kind, key)
}

#[must_use]
pub(crate) fn product(kind: &IdentityKind, key: impl Into<IdentityKey>) -> Identity {
    scoped(&SCOPE_PRODUCT, kind, key)
}

#[must_use]
pub(crate) fn presentation(kind: &IdentityKind, key: impl Into<IdentityKey>) -> Identity {
    scoped(&SCOPE_PRESENTATION, kind, key)
}

#[must_use]
pub(crate) fn construction(kind: &IdentityKind, key: impl Into<IdentityKey>) -> Identity {
    scoped(&SCOPE_CONSTRUCTION, kind, key)
}

#[must_use]
pub(crate) fn tessellation(kind: &IdentityKind, key: impl Into<IdentityKey>) -> Identity {
    scoped(&SCOPE_TESSELLATION, kind, key)
}

#[must_use]
pub(crate) fn drawing(kind: &IdentityKind, key: impl Into<IdentityKey>) -> Identity {
    scoped(&SCOPE_DRAWING, kind, key)
}

#[must_use]
pub(crate) fn csg(kind: &IdentityKind, key: impl Into<IdentityKey>) -> Identity {
    scoped(&SCOPE_CSG, kind, key)
}

#[must_use]
pub(crate) fn design(kind: &IdentityKind, key: impl Into<IdentityKey>) -> Identity {
    scoped(&SCOPE_DESIGN, kind, key)
}
