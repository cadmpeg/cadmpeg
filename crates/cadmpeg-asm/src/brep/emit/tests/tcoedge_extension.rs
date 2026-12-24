// SPDX-License-Identifier: Apache-2.0

use super::subtype_table;
use crate::brep::emit::{emit_coedges, CoedgeDecodeInputs};
use crate::brep::records::TolerantCoedgeExtension;
use crate::brep::{AsmBrep, Carriers, FastSet, Reachable};
use crate::sab::{Record, Token};

#[test]
fn tolerant_coedge_extension_retains_the_release_band() {
    // Base layout without the reserved integer: the pcurve reference sits at
    // chunk 9 and the parameters at chunks 10 and 11 (save formats 214, 216,
    // 217).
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
    // Base layout with the reserved integer: the pcurve reference sits at
    // chunk 10 and the parameters at chunks 11 and 12.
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
    // One balanced embedded curve payload between the subtype delimiters.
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
        // Save formats 214, 216, and 217 end the record after one nullable
        // reference that follows the parameters.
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
        // A record without the reference reads no extension fields.
        (
            legacy(&[]),
            216,
            Some(TolerantCoedgeExtension::None {}),
            (0, 0),
        ),
        // A field other than a reference does not match the layout: the
        // record reports its unread tail.
        (
            legacy(&[Token::Long(3)]),
            214,
            Some(TolerantCoedgeExtension::None {}),
            (0, 1),
        ),
        // Save format 213 has no settled extension layout.
        (
            legacy(&[Token::Ref(5)]),
            213,
            Some(TolerantCoedgeExtension::None {}),
            (1, 0),
        ),
        // Save formats 218 and 219 carry a selector that ends at the record
        // boundary: zero selects no curve payload.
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
        // One inlines a curve whose suffix ends at the record boundary.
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
        // Save formats 220 to 224 end at the record boundary, as 218 and 219 do.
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
        // A terminating LONG zero is the tail of save format 225 and later,
        // and it is not the tail of save formats 220 to 224.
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
        // Save format 225 on the base layout that has no reserved integer:
        // the parameters sit at chunks 10 and 11, and the extension follows them.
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
        // A settled record that ends after the parameters keeps its interval
        // and reports the unread tail.
        (
            modern(&[]),
            218,
            Some(TolerantCoedgeExtension::None {}),
            (0, 1),
        ),
        // Save format 215 reads no extension field and reports the unsettled
        // layout, whether the reference is present or the record ends after
        // the parameters.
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
        // Lower save formats read no extension fields.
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
