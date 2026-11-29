// SPDX-License-Identifier: Apache-2.0
//! `SolidWorks` synthesis from a Fusion design and its CADIR JSON form.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

fn write(ir: &CadIr) -> (Vec<u8>, Vec<LossNote>) {
    let plan = cadmpeg_codec_sldprt::SldprtCodec
        .plan(EncodeInput::new(ir, None))
        .expect("plan SolidWorks synthesis");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write SolidWorks part");
    (bytes, report.losses)
}

#[test]
fn fusion_design_synthesis_matches_its_cadir_json() {
    let fixtures: [(&str, &[u8]); 4] = [
        (
            "region A",
            include_bytes!("../../../../corpus/f3d/region_A.f3d"),
        ),
        (
            "region B",
            include_bytes!("../../../../corpus/f3d/region_B.f3d"),
        ),
        (
            "region C",
            include_bytes!("../../../../corpus/f3d/region_C.f3d"),
        ),
        (
            "region D",
            include_bytes!("../../../../corpus/f3d/region_D.f3d"),
        ),
    ];
    let mut differences = Vec::new();
    for (name, source) in fixtures {
        let decoded = cadmpeg_codec_f3d::F3dCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap_or_else(|error| panic!("{name}: decode Fusion: {error}"));
        let ir = decoded.ir();
        let json = ir.to_canonical_json().expect("serialize CADIR");
        let saved = CadIr::from_json(&json).expect("read CADIR JSON");
        let (direct, direct_losses) = write(ir);
        let (via_json, json_losses) = write(&saved);
        if direct_losses != json_losses {
            let direct_only = direct_losses
                .iter()
                .filter(|loss| !json_losses.contains(loss))
                .map(|loss| loss.code.to_string())
                .collect::<Vec<_>>();
            let json_only = json_losses
                .iter()
                .filter(|loss| !direct_losses.contains(loss))
                .map(|loss| loss.code.to_string())
                .collect::<Vec<_>>();
            differences.push(format!(
                "{name}: losses differ; direct {direct_only:?}; JSON {json_only:?}"
            ));
        }
        if direct != via_json {
            differences.push(format!(
                "{name}: output bytes differ: lengths {} / {}, first difference {:?}",
                direct.len(),
                via_json.len(),
                direct.iter().zip(&via_json).position(|(a, b)| a != b)
            ));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
