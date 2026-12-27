// SPDX-License-Identifier: Apache-2.0
//! Solid Edge source identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::{Carrier, OwnedSchemaToken};

use crate::loss::SolidEdgeLossCode;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::SOLIDEDGE_CFB;

impl crate::SolidEdgeCodec {
    /// Parasolid dialect grammars this host verifies under their own identities.
    pub const VERIFIED_PARASOLID_GRAMMARS: &'static [DialectId] = &[];
}

pub(crate) fn layers() -> DialectLayers {
    DialectLayers::of(DialectMatch::admitted(SOLIDEDGE_CFB))
}

pub(crate) fn classify_layers(
    kernels: Vec<(OwnedSchemaToken, Carrier)>,
    losses: &mut Vec<LossNote>,
) -> DialectLayers {
    let mut layers = layers();
    let report = cadmpeg_parasolid::add_layers(
        &mut layers,
        kernels,
        crate::SolidEdgeCodec::VERIFIED_PARASOLID_GRAMMARS,
    );
    for message in report.collisions {
        losses.push(SolidEdgeLossCode::DialectLayerCollision.note(message));
    }
    for message in report.unverified {
        losses.push(SolidEdgeLossCode::KernelUnverified.note(message));
    }
    layers
}

#[cfg(test)]
mod tests {
    use cadmpeg_parasolid::{Carrier, OwnedSchemaToken};

    use super::classify_layers;
    use crate::loss::SolidEdgeLossCode;

    #[test]
    fn a_second_schema_of_one_stream_is_omitted_with_a_loss() {
        let kernel = || {
            let schema = OwnedSchemaToken::try_from("SCH_3501171_35102_13006").unwrap();
            (schema, Carrier::new("PARASOLID/STREAM0.P_B".to_owned()))
        };
        let mut losses = Vec::new();
        let layers = classify_layers(vec![kernel(), kernel()], &mut losses);
        assert_eq!(layers.iter().count(), 2);
        let codes = losses.into_iter().map(|loss| loss.code);
        assert_eq!(
            codes.collect::<Vec<_>>(),
            [
                SolidEdgeLossCode::DialectLayerCollision,
                SolidEdgeLossCode::KernelUnverified,
            ]
            .map(|code| code.note("").code)
        );
    }
}
