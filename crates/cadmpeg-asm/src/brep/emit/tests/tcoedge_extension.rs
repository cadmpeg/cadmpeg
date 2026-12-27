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
            Some(TolerantCoedgeExtension::Empty { target: None }),
            (0, 0),
        ),
        (
            modern(&[Token::Ref(7), Token::Long(0)]),
            219,
            Some(TolerantCoedgeExtension::Empty { target: Some(7) }),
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
                    cadmpeg_ir::units::FiniteVector::new([2.0, 9.0]).expect("finite interval"),
                ),
            }),
            (0, 0),
        ),
        (
            modern(&[Token::Ref(-1), Token::Long(0)]),
            220,
            Some(TolerantCoedgeExtension::Empty { target: None }),
            (0, 0),
        ),
        (
            modern(&[Token::Ref(7), Token::Long(0)]),
            224,
            Some(TolerantCoedgeExtension::Empty { target: Some(7) }),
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
            Some(TolerantCoedgeExtension::Empty { target: None }),
            (0, 0),
        ),
        (
            legacy(&[Token::Ref(-1), Token::Long(0), Token::Long(0)]),
            225,
            Some(TolerantCoedgeExtension::Empty { target: None }),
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
