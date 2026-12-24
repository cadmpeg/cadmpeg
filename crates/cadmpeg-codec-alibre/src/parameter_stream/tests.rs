// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::parameter::DesignParameter;

use super::{is_carried, parse, Stored};
use crate::container::{AlibreContainer, DocumentKind, PARAMETER_STREAM};
use crate::loss::AlibreLossCode;
use crate::AlibreCodec;

/// Calls `check` with the parameter stream of each part under `corpus/alibre`
/// and the parameters its decode states.
fn each_part(
    only: Option<&str>,
    mut check: impl FnMut(&str, &[u8], &[DesignParameter], bool),
) -> usize {
    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/alibre");
    let mut parts = 0;
    for entry in std::fs::read_dir(corpus).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if only.is_some_and(|wanted| wanted != name) {
            continue;
        }
        if !name.ends_with(".AD_PRT") && !name.ends_with(".AD_SMP") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let container = AlibreContainer::open(&ctx, root).unwrap();
        assert!(matches!(container.kind(), DocumentKind::Part), "{name}");
        let stream = container.stream(&ctx, PARAMETER_STREAM).unwrap();
        let result = AlibreCodec
            .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
            .unwrap();
        let listed = result.report().losses.iter().any(|loss| {
            loss.code == AlibreLossCode::SourceStreamsUndecoded.kind()
                && loss.message.contains(PARAMETER_STREAM)
        });
        check(
            &name,
            stream.window(),
            &result.ir().design.parameters,
            listed,
        );
        parts += 1;
    }
    parts
}

#[test]
fn each_entry_of_each_corpus_part_is_a_decoded_parameter() {
    let mut entries = 0;
    let parts = each_part(None, |name, stream, parameters, listed| {
        let parsed = parse(View::over_retained(stream)).expect(name);
        assert_eq!(parsed.len(), parameters.len(), "{name}");
        assert!(
            is_carried(View::over_retained(stream), parameters),
            "{name}"
        );
        assert!(!listed, "{name}");
        entries += parsed.len();
    });
    assert_eq!((parts, entries), (28, 63));
}

/// The box holds one length, `D1`, of 1 cm. A stream that states another
/// value, unit, name, or layout is not carried.
#[test]
fn a_stream_that_differs_from_the_model_is_not_carried() {
    let parts = each_part(Some("box.AD_PRT"), |_, stream, parameters, _| {
        let parsed = parse(View::over_retained(stream)).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "D1");
        assert_eq!(parsed[0].value, Stored::Length(10.0));
        // Offsets: the count, the entry `00 02 "D1" <unit>`, the number of
        // value sets, a zero word, and the value.
        for (offset, byte) in [(6, b'X'), (8, 3), (12, 2), (16, 1), (27, 0x40)] {
            let mut changed = stream.to_vec();
            changed[offset] = byte;
            assert!(
                !is_carried(View::over_retained(&changed), parameters),
                "byte {offset}"
            );
        }
        let mut longer = stream.to_vec();
        longer.push(0);
        assert!(!is_carried(View::over_retained(&longer), parameters));
        assert!(!is_carried(
            View::over_retained(&stream[..stream.len() - 1]),
            parameters
        ));
        assert!(!is_carried(View::over_retained(stream), &[]));
        // A stored value that is infinite, or finite but infinite once
        // converted to millimetres, is not the model's value.
        assert_eq!(stream[20..28], 1.0f64.to_le_bytes());
        for stored in [f64::INFINITY, f64::NEG_INFINITY, 1e308] {
            let mut changed = stream.to_vec();
            changed[20..28].copy_from_slice(&stored.to_le_bytes());
            assert!(
                !is_carried(View::over_retained(&changed), parameters),
                "{stored}"
            );
        }
    });
    assert_eq!(parts, 1);
}
