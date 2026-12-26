// SPDX-License-Identifier: Apache-2.0
//! Identities of the IR entities a package decodes to.
//!
//! Every identity is `pvz:model:<kind>#<key>`. Definition keys are
//! definition indexes, occurrence keys are occurrence indexes in the
//! order the definitions are first reached from the root, and the keys of
//! geometry-member entities start with the encoded member name, so one member
//! names the same entities in every decode.

use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, AttributeId, Identity, IdentityKey, OccurrenceId,
    ProductDefinitionId,
};
use cadmpeg_ir::tessellation::TessellationId;

fn member_key(member: &str) -> IdentityKey {
    IdentityKey::encode_segment(member)
}

pub(crate) fn member_scope(member: &str) -> IdentityKey {
    member_key(member)
}

pub(crate) fn member_stream_name(member: &str) -> cadmpeg_ir::StreamName {
    cadmpeg_ir::stream_name!("pvz:").with_suffix(member)
}

pub(crate) fn document() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("pvz", "model", "document"),
        0,
    )
}

pub(crate) fn definition(index: usize) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("pvz", "model", "definition"),
        index,
    )
}

pub(crate) fn definition_attribute(definition: usize, property: usize) -> AttributeId {
    AttributeId::compose(
        &cadmpeg_ir::identity_namespace!("pvz", "model", "definition-attribute"),
        IdentityKey::from(definition).dash(property),
    )
}

pub(crate) fn occurrence(index: usize) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("pvz", "model", "occurrence"),
        index,
    )
}

pub(crate) fn tessellation(member: &str, index: usize) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("pvz", "model", "tessellation"),
        member_key(member).colon(index),
    )
}

pub(crate) fn appearance(member: &str, base_index: u32) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("pvz", "model", "appearance"),
        member_key(member).colon(base_index),
    )
}

pub(crate) fn exact_record(
    member: &str,
    kind: crate::brep::model::RecordKind,
    index: usize,
) -> Identity {
    use crate::brep::model::RecordKind;
    let namespace = match kind {
        RecordKind::Surface | RecordKind::EmbeddedSurface => {
            cadmpeg_ir::identity_namespace!("pvz", "model", "exact-surface-record")
        }
        RecordKind::EdgeCurve => {
            cadmpeg_ir::identity_namespace!("pvz", "model", "exact-edge-record")
        }
        RecordKind::Pcurve => {
            cadmpeg_ir::identity_namespace!("pvz", "model", "exact-pcurve-record")
        }
    };
    Identity::compose(&namespace, member_key(member).colon(index))
}

pub(crate) fn appearance_reference(member: &str, entry: usize) -> Identity {
    Identity::compose(
        &cadmpeg_ir::identity_namespace!("pvz", "model", "appearance-reference"),
        member_key(member).colon(entry),
    )
}

pub(crate) fn appearance_binding(member: &str, index: usize) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("pvz", "model", "appearance-binding"),
        member_key(member).colon(index),
    )
}
