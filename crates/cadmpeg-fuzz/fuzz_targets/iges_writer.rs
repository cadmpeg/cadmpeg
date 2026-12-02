// SPDX-License-Identifier: Apache-2.0
//! Fuzzes IGES semantic planning, versioned synthesis, unknown-stub omission, and replay.

#![no_main]

use std::io::Cursor;

use cadmpeg_codec_iges::{IgesCodec, IgesVersion};
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::report::export::WritePath;
use cadmpeg_ir::{CadIr, SourceFidelity, UnknownRecord};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&first, rest)) = data.split_first() else {
        return;
    };
    let (control, json) = if first == b'{' {
        (0, data)
    } else {
        (first, rest)
    };
    let Ok(text) = std::str::from_utf8(json) else {
        return;
    };
    let Ok(mut ir) = CadIr::from_json(text) else {
        return;
    };
    let version = match control % 3 {
        0 => IgesVersion::V5_1,
        1 => IgesVersion::V5_2,
        _ => IgesVersion::V5_3,
    };
    let encoder = IgesCodec;

    let attached_unknown = control & 0x80 != 0;
    let unknown_fidelity = if attached_unknown {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let Ok((ctx, _)) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(data, &arena, &policy)
        else {
            return;
        };
        let mut source_fidelity =
            SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(data));
        if source_fidelity
            .attach_native_unknown_records(
                &mut ir,
                "iges",
                [UnknownRecord::retained(
                    UnknownId::mint("iges:fuzz:unsupported#0").expect("identity grammar"),
                    0,
                    vec![control],
                    Vec::new(),
                )]
                .into(),
                &ctx,
            )
            .is_err()
        {
            // Arbitrary native input can have an unreadable unknown arena or
            // already own the fixture identity. Neither reaches this export probe.
            return;
        }
        Some(source_fidelity)
    } else {
        None
    };

    let Ok(plan) = encoder.plan(
        EncodeInput::new(&ir, unknown_fidelity.as_ref())
            .with_target(TargetRequest::Explicit(version.descriptor().id.as_str())),
    ) else {
        return;
    };
    if attached_unknown {
        // Without a retained IGES source image the writer synthesizes and omits
        // quarantined `unknowns` stubs without charging an extra omission loss.
        assert!(matches!(
            plan.report().write_path(),
            WritePath::Synthesized { .. }
        ));
        assert!(!plan.report().losses.iter().any(|loss| {
            loss.code.to_string() == "export/native.records-omitted"
                && loss.message.contains("arena `unknowns`")
        }));
    }
    let mut encoded = Vec::new();
    if plan.write_to(&mut encoded).is_err() {
        return;
    }

    let codec = IgesCodec;
    let mut inspect = Cursor::new(encoded.as_slice());
    assert!(codec
        .inspect(
            &mut inspect,
            &cadmpeg_core::decode::InspectOptions::default()
        )
        .is_ok());
    let mut decode = Cursor::new(encoded.as_slice());
    let decoded = codec
        .decode(&mut decode, &DecodeOptions::default())
        .expect("writer output must decode");
    assert!(
        cadmpeg_ir::validate_neutral(decoded.ir(), decoded.report().losses.clone())
            .expect("validate the neutral model")
            .is_ok()
    );
    if attached_unknown {
        assert!(!decoded
            .ir()
            .native
            .namespace("iges")
            .is_some_and(|namespace| namespace.arenas().contains_key("unknowns")));
    }
    let (mut decoded_ir, _decode_report, source_fidelity) = decoded.into_parts();

    if control & 0x40 != 0 {
        let source = decoded_ir
            .source
            .as_mut()
            .expect("IGES decode supplies source metadata");
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("iges_fuzz_edit"),
            "edited".into(),
        );
    }

    let Ok(replay) = encoder.plan(
        EncodeInput::new(&decoded_ir, Some(&source_fidelity))
            .with_target(TargetRequest::Explicit(version.descriptor().id.as_str())),
    ) else {
        return;
    };
    if control & 0x40 == 0 {
        assert!(matches!(
            replay.report().write_path(),
            WritePath::VerbatimReplay { .. }
        ));
    } else {
        assert!(!matches!(
            replay.report().write_path(),
            WritePath::VerbatimReplay { .. }
        ));
    }
    let mut replayed = Vec::new();
    replay
        .write_to(&mut replayed)
        .expect("writer output must serialize after the optional source edit");
    if control & 0x40 == 0 {
        assert_eq!(replayed, encoded);
    } else {
        let mut edited_decode = Cursor::new(replayed);
        let edited = codec
            .decode(&mut edited_decode, &DecodeOptions::default())
            .expect("edited writer output must decode");
        assert!(
            cadmpeg_ir::validate_neutral(edited.ir(), edited.report().losses.clone())
                .expect("validate the neutral model")
                .is_ok()
        );
    }
});
