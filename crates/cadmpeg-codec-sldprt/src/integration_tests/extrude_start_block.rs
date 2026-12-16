// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::ExtrudeOrigin;

/// In each part the extrusions' blocks have the 74-byte form, and every
/// extrusion starts on its profile plane: the start object after the block
/// states it, so no start is assumed.
#[test]
fn a_start_after_the_74_byte_block_is_read() {
    for file in [
        "cut_blind_default.SLDPRT",
        "cut_two_dir_unequal.SLDPRT",
        "extrude_two_dir_unequal.SLDPRT",
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/sldprt")
            .join(file);
        let result = super::decode(std::fs::read(path).unwrap());
        let origins = result
            .ir()
            .design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Extrude(extrude) => Some(extrude.origin.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(!origins.is_empty(), "{file}");
        assert!(
            origins
                .iter()
                .all(|origin| *origin == Some(ExtrudeOrigin::ProfilePlane)),
            "{file}: {origins:?}"
        );
        let assumed = crate::loss::SldprtLossCode::DesignExtrudeStartAssumed.kind();
        assert!(
            !result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == assumed),
            "{file}"
        );
    }
}
