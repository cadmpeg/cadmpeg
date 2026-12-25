// SPDX-License-Identifier: Apache-2.0
use super::rebase;
use crate::sab::{Record, Token};

#[test]
fn table_rebasing_keeps_entity_and_subtype_references_in_their_stream() {
    let record = |index, tokens: Vec<Token>| Record {
        index,
        name: "audit".into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let definition = || {
        vec![
            Token::SubtypeOpen,
            Token::Ident("exactcur".into()),
            Token::SubtypeClose,
        ]
    };
    let mut records = vec![
        record(0, definition()),
        record(
            1,
            vec![
                Token::Ref(0),
                Token::Ref(2),
                Token::SubtypeOpen,
                Token::Ident("ref".into()),
                Token::Long(0),
                Token::SubtypeClose,
            ],
        ),
        record(2, definition()),
        record(
            3,
            vec![
                Token::Ref(0),
                Token::Ref(-1),
                Token::SubtypeOpen,
                Token::Long(0),
                Token::SubtypeClose,
                Token::SubtypeOpen,
                Token::Ident("ref".into()),
                Token::Long(1),
                Token::SubtypeClose,
            ],
        ),
    ];
    rebase(&mut records, &[0..2, 2..4]).unwrap();
    assert_eq!(records[1].tokens[0], Token::Ref(0));
    assert_eq!(records[1].tokens[1], Token::Ref(6));
    assert_eq!(records[1].tokens[4], Token::Long(0));
    assert_eq!(records[3].tokens[0], Token::Ref(2));
    assert_eq!(records[3].tokens[1], Token::Ref(-1));
    assert_eq!(records[3].tokens[3], Token::Long(1));
    assert_eq!(records[3].tokens[7], Token::Long(3));
}
