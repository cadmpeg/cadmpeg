// SPDX-License-Identifier: Apache-2.0
//! Deterministic CADIR identities for entities decoded from BRL-CAD databases.

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::ids::{IdentityKey, OccurrenceId, ProductDefinitionId, TessellationId};

pub(crate) fn document() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "document"),
        0,
    )
}

pub(crate) fn object(index: usize) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "object"),
        u64_from_index(index),
    )
}

pub(crate) fn occurrence(parent_index: usize, member_index: usize) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "occurrence"),
        IdentityKey::from(u64_from_index(parent_index)).colon(u64_from_index(member_index)),
    )
}

pub(crate) fn root_occurrence(child_index: usize) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "root-occurrence"),
        u64_from_index(child_index),
    )
}

pub(crate) fn bot_tessellation(object_index: usize) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("brlcad", "model", "bot"),
        u64_from_index(object_index),
    )
}
