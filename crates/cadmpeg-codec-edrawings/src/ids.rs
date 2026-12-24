// SPDX-License-Identifier: Apache-2.0
//! Identities of the IR entities a package decodes to.
//!
//! Every identity is `edrawings:model:<kind>#<key>`. Product definitions are
//! keyed by their index (parts first, in order of first use, then the
//! assembly root and sub-assemblies), occurrences by the index of their tree
//! node in stream order, so that an instance without an occurrence keeps the
//! id it would have. The B-rep entities of a body take their keys from the mesh B-rep
//! module, under the scope `body<index>`.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{ArrangementId, ConfigurationId};
use cadmpeg_ir::ids::{IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::tessellation::TessellationId;

/// The product definition at `index`.
pub(crate) fn definition(index: usize) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("edrawings", "model", "definition"),
        index,
    )
}

/// The occurrence of the tree node at `index` in stream order.
pub(crate) fn occurrence(index: usize) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("edrawings", "model", "occurrence"),
        index,
    )
}

/// The configuration stored in segment `segment`.
pub(crate) fn configuration(segment: &str) -> ConfigurationId {
    ConfigurationId::compose(
        &cadmpeg_ir::identity_namespace!("edrawings", "model", "configuration"),
        IdentityKey::encode_segment(segment),
    )
}

/// The display-state arrangement stored in segment `segment`.
pub(crate) fn arrangement(segment: &str) -> Result<ArrangementId, CodecError> {
    let key = IdentityKey::encode_segment(segment);
    ArrangementId::mint(format!("edrawings:model:arrangement#{key}"))
        .map_err(|error| CodecError::malformed(format_args!("invalid arrangement id: {error}")))
}

/// The display mesh of the body built under `scope`.
pub(crate) fn tessellation(scope: &str) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("edrawings", "model", "tessellation"),
        IdentityKey::encode_segment(scope),
    )
}

#[cfg(test)]
mod tests {
    use super::{arrangement, configuration, definition, occurrence};

    #[test]
    fn identities_follow_the_index() {
        assert_ne!(definition(0), definition(1));
        assert_eq!(occurrence(3), occurrence(3));
        assert_ne!(configuration("config0"), configuration("config1"));
        assert_eq!(arrangement("disp0").unwrap(), arrangement("disp0").unwrap());
    }
}
