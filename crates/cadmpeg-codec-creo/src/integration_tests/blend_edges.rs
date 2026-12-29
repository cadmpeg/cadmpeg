// SPDX-License-Identifier: Apache-2.0
use super::{decode, design};
use crate::loss::CreoLossCode;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::Picks;

#[test]
fn nist_ctc_01_round_inputs_follow_the_changed_boundaries_into_serialized_cadir() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/nist-pmi/creo/nist_ctc_01_asme1_rd_cr10030.prt.5");
    let result = decode(std::fs::read(path).expect("corpus part"));
    let ir = result.ir();
    let feature = design::feature(ir, 857);
    let (picks, _, _) = design::round(feature);
    let Picks::Named(picks) = picks else {
        panic!("round input edges");
    };
    let ids: Vec<_> = picks
        .as_slice()
        .iter()
        .map(|pick| {
            let native = pick.native.as_ref().expect("native edge identifier");
            let NativeNameValue::Integers(ids) = &native.value else {
                panic!("integer edge identifier");
            };
            ids.clone()
        })
        .collect();
    assert_eq!(
        ids,
        [
            vec![227],
            vec![229],
            vec![231],
            vec![253],
            vec![255],
            vec![261],
            vec![283]
        ]
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::FeatureBlendEdgesInferred.kind()));
    let text = serde_json::to_string(ir).expect("write CADIR");
    let written: cadmpeg_ir::document::CadIr =
        serde_json::from_str(&text).expect("read written CADIR");
    assert_eq!(
        design::round(design::feature(&written, 857)).0,
        design::round(feature).0
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(&written).expect("check written CADIR");
    assert!(validation.is_ok(), "{validation:#?}");
}
