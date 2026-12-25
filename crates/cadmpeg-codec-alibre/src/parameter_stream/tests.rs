// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::parameter::DesignParameter;

use super::{is_carried, parse, Entry, Stored};
use crate::container::{AlibreContainer, DocumentKind, PARAMETER_STREAM, STEP_STREAM};
use crate::loss::AlibreLossCode;
use crate::part21::Value;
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

/// The entries of `smp_box`, which holds a length, an integer, and a unitless
/// real, and of `varfillet_revolve`, which holds an angle, in stream order.
#[test]
fn the_entries_keep_the_stream_order_and_the_type_of_each_unit_code() {
    let length = |name, value| Entry {
        name,
        value: Stored::Length(value),
    };
    let parts = each_part(Some("smp_box.AD_SMP"), |_, stream, _, _| {
        assert_eq!(
            parse(View::over_retained(stream)).unwrap(),
            [
                length("AD_MINIMUM_RIP_WIDTH", 0.1),
                length("AD_BENDRELIEFDEPTH", 1.0),
                length("AD_BENDRELIEFWIDTH", 0.5),
                length("AD_GLOBALBENDRADIUS", 0.5),
                length("AD_MINIMUMBENDRADIUS", 0.5),
                length("AD_THICKNESS", 1.0),
                Entry {
                    name: "AD_BENDRELIEFTYPE",
                    value: Stored::Integer(1)
                },
                length("D1", 1.5),
                Entry {
                    name: "AD_KFACTOR",
                    value: Stored::Real(0.33)
                },
            ]
        );
    });
    assert_eq!(parts, 1);
    let parts = each_part(Some("varfillet_revolve.AD_PRT"), |_, stream, _, _| {
        assert_eq!(
            parse(View::over_retained(stream)).unwrap(),
            [
                length("D2", 2.0),
                length("D1", 1.0),
                Entry {
                    name: "A1",
                    value: Stored::Angle(std::f64::consts::FRAC_PI_2)
                },
            ]
        );
    });
    assert_eq!(parts, 1);
}

/// `P10a` and `P10b` hold no parameter: a count of 0 and the two integers.
#[test]
fn a_part_without_parameters_holds_the_two_integers_alone() {
    for file in ["P10a.AD_PRT", "P10b.AD_PRT"] {
        let parts = each_part(Some(file), |name, stream, parameters, listed| {
            assert_eq!(stream, [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0], "{name}");
            assert!(parameters.is_empty(), "{name}");
            assert!(
                is_carried(View::over_retained(stream), parameters),
                "{name}"
            );
            assert!(!listed, "{name}");
        });
        assert_eq!(parts, 1, "{file}");
    }
}

/// The unit code of an entry is attribute 5 of the parameter record with the
/// same name.
#[test]
fn a_unit_code_is_the_one_of_the_parameter_record() {
    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/alibre");
    let mut codes = std::collections::BTreeMap::new();
    for file in ["box.AD_PRT", "smp_box.AD_SMP", "varfillet_revolve.AD_PRT"] {
        let bytes = std::fs::read(format!("{corpus}/{file}")).unwrap();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let container = AlibreContainer::open(&ctx, root).unwrap();
        let step = container.stream(&ctx, STEP_STREAM).unwrap();
        let part = crate::part21::parse(&ctx, step.window()).unwrap();
        let entries = parse(container.stream(&ctx, PARAMETER_STREAM).unwrap()).unwrap();
        for entry in entries {
            let code = match entry.value {
                Stored::Length(_) => 0,
                Stored::Angle(_) => 1,
                Stored::Integer(_) => 2,
                Stored::Real(_) => 3,
            };
            let record = part
                .instances
                .values()
                .find(|instance| {
                    matches!(
                        instance.name.as_str(),
                        "DOUBLEPARAMETER" | "ANGLEPARAMETER" | "INTEGERPARAMETER"
                    ) && instance
                        .arg(0)
                        .and_then(Value::as_str)
                        .is_some_and(|name| name.eq_ignore_ascii_case(entry.name))
                })
                .unwrap_or_else(|| panic!("{file}: {}", entry.name));
            assert_eq!(
                record.arg(5).and_then(Value::as_int),
                Some(code),
                "{file}: {}",
                entry.name
            );
            *codes.entry(code).or_insert(0) += 1;
        }
    }
    assert_eq!(
        codes,
        std::collections::BTreeMap::from([(0, 10), (1, 1), (2, 1), (3, 1)])
    );
}
