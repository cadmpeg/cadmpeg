// SPDX-License-Identifier: Apache-2.0

use super::subtype_table;
use crate::brep::emit::{emit_coedges, CoedgeDecodeInputs};
use crate::brep::records::TolerantCoedgeExtension;
use crate::brep::{AsmBrep, Carriers, Reachable};
use crate::fast_hash::FastSet;
use crate::sab::{Record, Token};

#[test]
fn tolerant_coedge_extension_retains_the_release_band() {
    let legacy = |suffix: &[Token]| {
        let mut tokens = vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(0),
            Token::Ref(0),
            Token::Ref(-1),
            Token::Ref(1),
            Token::False,
            Token::Ref(2),
            Token::Ref(-1),
            Token::Double(0.0),
            Token::Double(1.0),
        ];
        tokens.extend_from_slice(suffix);
        tokens
    };
    let modern = |suffix: &[Token]| {
        let mut tokens = vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(0),
            Token::Ref(0),
            Token::Ref(-1),
            Token::Ref(1),
            Token::False,
            Token::Ref(2),
            Token::Long(0),
            Token::Ref(-1),
            Token::Double(0.0),
            Token::Double(1.0),
        ];
        tokens.extend_from_slice(suffix);
        tokens
    };
    let embedded = |suffix: &[Token]| {
        let mut tokens = modern(&[
            Token::Ref(-1),
            Token::Long(1),
            Token::False,
            Token::SubtypeOpen,
            Token::Ident("exact_int_cur".into()),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Enum(0),
            Token::Long(2),
            Token::Double(0.0),
            Token::Long(1),
            Token::Double(1.0),
            Token::Long(1),
        ]);
        for point in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]] {
            tokens.extend(point.map(Token::Double));
        }
        tokens.push(Token::SubtypeClose);
        tokens.extend_from_slice(suffix);
        tokens
    };
    let decode =
        |tokens: Vec<Token>, major: u32| -> (Option<TolerantCoedgeExtension>, (usize, usize)) {
            let records = [Record {
                index: 0,
                name: "tcoedge".into(),
                tokens: tokens.into(),
                offset: 0,
                len: 0,
            }];
            let table = subtype_table(&records);
            let reach = Reachable {
                coedges: FastSet::from_iter([0]),
                edges: FastSet::from_iter([1]),
                loops: FastSet::from_iter([2]),
                ..Reachable::default()
            };
            let mut out = AsmBrep::default();
            emit_coedges(
                &mut out,
                &records,
                CoedgeDecodeInputs {
                    ctx: &cadmpeg_core::decode::test_support::service_decode_context(),
                    token_table: &table,
                    save_format_major: Some(major),
                },
                &Carriers::default(),
                &reach,
                crate::asm_format!("f3d"),
            )
            .unwrap();
            assert!(out.tolerant_coedge_parameters.len() <= 1);
            let count = |kind| out.stats.other_record_kinds.get(kind).copied().unwrap_or(0);
            (
                out.tolerant_coedge_parameters
                    .first()
                    .map(|parameters| parameters.extension.clone()),
                (
                    count(crate::brep::stats::TCOEDGE_EXTENSION_UNSETTLED),
                    count(crate::brep::stats::TCOEDGE_EXTENSION_TAIL_UNREAD),
                ),
            )
        };
    for (tokens, major, expected, counts) in [
        (
            legacy(&[Token::Ref(5)]),
            214,
            Some(TolerantCoedgeExtension::Reference { target: Some(5) }),
            (0, 0),
        ),
        (
            legacy(&[Token::Ref(5)]),
            216,
            Some(TolerantCoedgeExtension::Reference { target: Some(5) }),
            (0, 0),
        ),
        (
            legacy(&[Token::Ref(-1)]),
            217,
            Some(TolerantCoedgeExtension::Reference { target: None }),
            (0, 0),
        ),
        (
            legacy(&[]),
            216,
            Some(TolerantCoedgeExtension::None {}),
            (0, 0),
        ),
        (
            legacy(&[Token::Long(3)]),
            214,
            Some(TolerantCoedgeExtension::None {}),
            (0, 1),
        ),
        (
            legacy(&[Token::Ref(5)]),
            213,
            Some(TolerantCoedgeExtension::None {}),
            (1, 0),
        ),
        (
            modern(&[Token::Ref(-1), Token::Long(0)]),
            218,
            Some(TolerantCoedgeExtension::Empty {
                target: None,
                trailing_field: None,
            }),
            (0, 0),
        ),
        (
            modern(&[Token::Ref(7), Token::Long(0)]),
            219,
            Some(TolerantCoedgeExtension::Empty {
                target: Some(7),
                trailing_field: None,
            }),
            (0, 0),
        ),
        (
            embedded(&[Token::False, Token::False]),
            218,
            Some(TolerantCoedgeExtension::EmbeddedCurve {
                target: None,
                curve_reversed: false,
                payload_token_count: 13,
                parameter_range: None,
                trailing_field: None,
            }),
            (0, 0),
        ),
        (
            embedded(&[
                Token::True,
                Token::Double(2.0),
                Token::True,
                Token::Double(9.0),
            ]),
            219,
            Some(TolerantCoedgeExtension::EmbeddedCurve {
                target: None,
                curve_reversed: false,
                payload_token_count: 13,
                parameter_range: Some(
                    cadmpeg_ir::scalar::FiniteVector::new([2.0, 9.0]).expect("finite interval"),
                ),
                trailing_field: None,
            }),
            (0, 0),
        ),
        (
            modern(&[Token::Ref(-1), Token::Long(0)]),
            220,
            Some(TolerantCoedgeExtension::Empty {
                target: None,
                trailing_field: None,
            }),
            (0, 0),
        ),
        (
            modern(&[Token::Ref(7), Token::Long(0)]),
            224,
            Some(TolerantCoedgeExtension::Empty {
                target: Some(7),
                trailing_field: None,
            }),
            (0, 0),
        ),
        (
            modern(&[Token::Ref(-1), Token::Long(0), Token::Long(0)]),
            222,
            Some(TolerantCoedgeExtension::None {}),
            (0, 1),
        ),
        (
            modern(&[Token::Ref(-1), Token::Long(0), Token::Long(0)]),
            225,
            Some(TolerantCoedgeExtension::Empty {
                target: None,
                trailing_field: None,
            }),
            (0, 0),
        ),
        (
            legacy(&[Token::Ref(-1), Token::Long(0), Token::Long(0)]),
            225,
            Some(TolerantCoedgeExtension::Empty {
                target: None,
                trailing_field: None,
            }),
            (0, 0),
        ),
        (
            embedded(&[Token::False, Token::False, Token::Long(0)]),
            230,
            Some(TolerantCoedgeExtension::EmbeddedCurve {
                target: None,
                curve_reversed: false,
                payload_token_count: 13,
                parameter_range: None,
                trailing_field: None,
            }),
            (0, 0),
        ),
        (
            modern(&[Token::Ref(-1), Token::Long(0)]),
            225,
            Some(TolerantCoedgeExtension::None {}),
            (0, 1),
        ),
        (
            modern(&[
                Token::Ref(-1),
                Token::Long(0),
                Token::Long(0),
                Token::Long(7),
            ]),
            230,
            Some(TolerantCoedgeExtension::None {}),
            (0, 1),
        ),
        (
            modern(&[Token::Ref(-1), Token::Long(0), Token::Long(-2)]),
            230,
            Some(TolerantCoedgeExtension::None {}),
            (0, 1),
        ),
        (
            modern(&[]),
            218,
            Some(TolerantCoedgeExtension::None {}),
            (0, 1),
        ),
        (
            modern(&[Token::Ref(-1)]),
            215,
            Some(TolerantCoedgeExtension::None {}),
            (1, 0),
        ),
        (
            modern(&[Token::Ref(5)]),
            215,
            Some(TolerantCoedgeExtension::None {}),
            (1, 0),
        ),
        (
            modern(&[]),
            215,
            Some(TolerantCoedgeExtension::None {}),
            (1, 0),
        ),
        (
            modern(&[]),
            214,
            Some(TolerantCoedgeExtension::None {}),
            (0, 0),
        ),
    ] {
        assert_eq!(
            decode(tokens, major),
            (expected, counts),
            "save format {major}"
        );
    }
}

fn extension_curve_payload(middle_height: f64) -> Vec<Token> {
    let mut tokens = vec![
        Token::SubtypeOpen,
        Token::Ident("exact_int_cur".into()),
        Token::Ident("nubs".into()),
        Token::Long(2),
        Token::Enum(0),
        Token::Long(2),
        Token::Double(0.0),
        Token::Long(2),
        Token::Double(1.0),
        Token::Long(2),
    ];
    for point in [[0.0, 0.0, 0.0], [0.5, middle_height, 0.0], [1.0, 0.0, 0.0]] {
        tokens.extend(point.map(Token::Double));
    }
    tokens.push(Token::SubtypeClose);
    tokens
}

fn extended_coedge_records(suffix: &[Token]) -> Vec<Record> {
    let record = |index, name: &str, tokens: Vec<Token>| Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let mut coedge = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Ref(0),
        Token::Ref(0),
        Token::Ref(-1),
        Token::Ref(1),
        Token::False,
        Token::Ref(2),
        Token::Long(0),
        Token::Ref(-1),
        Token::Double(0.0),
        Token::Double(1.0),
    ];
    coedge.extend_from_slice(suffix);
    let mut carrier = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::False,
    ];
    carrier.extend(extension_curve_payload(0.0));
    vec![
        record(0, "tcoedge", coedge),
        record(
            1,
            "tedge",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Double(0.0),
                Token::Ref(-1),
                Token::Double(1.0),
                Token::Ref(0),
                Token::Ref(3),
                Token::False,
                Token::Str("unknown".into()),
                Token::Double(0.001),
            ],
        ),
        record(3, "intcurve-curve", carrier),
    ]
}

fn emit_extended_coedge(records: &[Record]) -> AsmBrep {
    let table = subtype_table(records);
    let reach = Reachable {
        coedges: FastSet::from_iter([0]),
        edges: FastSet::from_iter([1]),
        loops: FastSet::from_iter([2]),
        ..Reachable::default()
    };
    let mut out = AsmBrep::default();
    emit_coedges(
        &mut out,
        records,
        CoedgeDecodeInputs {
            ctx: &cadmpeg_core::decode::test_support::service_decode_context(),
            token_table: &table,
            save_format_major: Some(230),
        },
        &Carriers::default(),
        &reach,
        crate::asm_format!("f3d"),
    )
    .unwrap();
    out
}

fn extended_curve_suffix(middle_height: f64) -> Vec<Token> {
    let mut suffix = vec![Token::Ref(-1), Token::Long(1), Token::False];
    suffix.extend(extension_curve_payload(middle_height));
    suffix.extend([Token::False, Token::False, Token::Long(3)]);
    suffix
}

#[test]
fn nonzero_extension_field_preserves_the_curve_and_interval() {
    for suffix in [
        vec![
            Token::Ref(3),
            Token::Long(0),
            Token::Ident("null_curve".into()),
            Token::Long(3),
        ],
        extended_curve_suffix(0.0),
    ] {
        let out = emit_extended_coedge(&extended_coedge_records(&suffix));
        assert!(out.stats.other_record_kinds.is_empty());
        let extension = &out.tolerant_coedge_parameters[0].extension;
        match extension {
            TolerantCoedgeExtension::Empty {
                target,
                trailing_field,
            } => {
                assert_eq!(*target, Some(3));
                assert_eq!(*trailing_field, Some(3));
                assert!(out.coedges[0].use_curve.is_none());
            }
            TolerantCoedgeExtension::EmbeddedCurve {
                parameter_range,
                trailing_field,
                ..
            } => {
                assert_eq!(*trailing_field, Some(3));
                assert_eq!(*parameter_range, None);
                let use_curve = out.coedges[0]
                    .use_curve
                    .as_ref()
                    .expect("witnessed use curve");
                assert_eq!(use_curve.curve.as_str(), "f3d:brep:tolerant-coedge-curve#0");
                assert_eq!(use_curve.parameter_range.endpoints(), [0.0, 1.0]);
            }
            extension => panic!("unexpected extension {extension:?}"),
        }
        let wire = serde_json::to_string(extension).unwrap();
        assert_eq!(
            serde_json::from_str::<TolerantCoedgeExtension>(&wire).unwrap(),
            *extension
        );
    }
    let mut suffix = extended_curve_suffix(0.0);
    suffix[2] = Token::True;
    let mut records = extended_coedge_records(&suffix);
    let mut tokens = records[0].tokens.to_vec();
    tokens[7] = Token::True;
    tokens[11] = Token::Double(-1.0);
    tokens[12] = Token::Double(0.0);
    records[0].tokens = tokens.into();
    let out = emit_extended_coedge(&records);
    assert!(out.stats.other_record_kinds.is_empty());
    assert_eq!(
        out.coedges[0]
            .use_curve
            .as_ref()
            .unwrap()
            .parameter_range
            .endpoints(),
        [-1.0, 0.0]
    );
}

#[test]
fn two_matching_extension_payloads_keep_the_unread_tail_loss() {
    let mut suffix = vec![Token::Ref(-1), Token::Long(1), Token::False];
    suffix.extend(extension_curve_payload(0.0));
    suffix.extend(extension_curve_payload(0.0));
    suffix.extend([Token::False, Token::False, Token::Long(3)]);
    let out = emit_extended_coedge(&extended_coedge_records(&suffix));
    assert!(out.coedges[0].use_curve.is_none());
    assert_eq!(
        out.tolerant_coedge_parameters[0].extension,
        TolerantCoedgeExtension::None {}
    );
    assert_eq!(
        out.stats
            .other_record_kinds
            .get(crate::brep::stats::TCOEDGE_EXTENSION_TAIL_UNREAD),
        Some(&1)
    );
}

#[test]
fn a_middle_point_outside_the_edge_tolerance_keeps_the_unread_tail_loss() {
    let out = emit_extended_coedge(&extended_coedge_records(&extended_curve_suffix(0.02)));
    assert!(out.coedges[0].use_curve.is_none());
    assert_eq!(
        out.tolerant_coedge_parameters[0].parameter_range.get(),
        [0.0, 1.0]
    );
    assert_eq!(
        out.tolerant_coedge_parameters[0].extension,
        TolerantCoedgeExtension::None {}
    );
    assert_eq!(
        out.stats
            .other_record_kinds
            .get(crate::brep::stats::TCOEDGE_EXTENSION_TAIL_UNREAD),
        Some(&1)
    );
}
