// SPDX-License-Identifier: Apache-2.0
use super::*;

fn record(attribute: i64, carrier: i64) -> Record {
    Record {
        index: 1,
        name: "face".into(),
        tokens: vec![
            Token::Ref(attribute),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(carrier),
            Token::False,
            Token::False,
        ]
        .into(),
        offset: 0,
        len: 0,
    }
}

fn named(name: &str, tokens: Vec<Token>) -> Record {
    crate::test_support::sab::record(1, name, tokens)
}

#[test]
fn a_wrapped_name_can_contain_hyphens_inside_an_identifier() {
    let mut wrapped = record(1, 2);
    wrapped.name = "a-b-c-d".into();
    wrapped.tokens = vec![
        Token::SubIdent("a-b".into()),
        Token::Ident("c-d".into()),
        Token::Long(7),
    ]
    .into();
    assert_eq!(payload(&wrapped), &[Token::Long(7)]);
    wrapped.name = "a-bc-d".into();
    assert_eq!(payload(&wrapped), wrapped.tokens.as_ref());
}

#[test]
fn an_archived_body_name_is_framing_in_the_geometry_flag() {
    let archived = named(
        "body",
        vec![Token::Ident("body".into()), Token::Ref(9), Token::Ref(3)],
    );
    let live = named("body", vec![Token::Ref(2), Token::Ref(3)]);
    assert!(same_content(&archived, &live));
    assert!(same_content(&live, &archived));
    let changed = named("body", vec![Token::Ref(2), Token::Ref(5)]);
    assert!(!same_content(&archived, &changed));
    assert!(!same_content(&changed, &archived));
}
