// SPDX-License-Identifier: Apache-2.0
//! Part 21 lexer tests.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::{BinaryValue, LexError, Lexer, Token, TokenKind};
use crate::part21::strings::{decode, DirectText};
use crate::unknown::part::Cause;

fn with_service_context<T>(
    bytes: &[u8],
    use_context: impl FnOnce(&[u8], &DecodeContext<'_>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
        .expect("fixture fits the service policy");
    use_context(bytes, &ctx)
}

fn lex(input: &[u8], ctx: &DecodeContext<'_>) -> Result<Vec<Token>, LexError> {
    let mut lexer = Lexer::new(input, ctx);
    let mut tokens = Vec::new();
    while let Some(token) = lexer.next_token()? {
        tokens.push(token);
    }
    Ok(tokens)
}

#[test]
fn lexer_decodes_binary_literals_and_rejects_invalid_bit_boundaries() {
    assert_eq!(
        with_service_context(b"\"0A1F\"", lex).unwrap()[0].kind,
        TokenKind::Binary(BinaryValue {
            unused_bits: 4,
            data: vec![0xa1, 0xf0].into_boxed_slice(),
        })
    );
    assert_eq!(
        with_service_context(b"\"17E\"", lex).unwrap()[0].kind,
        TokenKind::Binary(BinaryValue {
            unused_bits: 1,
            data: vec![0x7e].into_boxed_slice(),
        })
    );
    assert_eq!(
        with_service_context(b"\"0\\N\\A\"", lex).unwrap()[0].kind,
        TokenKind::Binary(BinaryValue {
            unused_bits: 4,
            data: vec![0xa0].into_boxed_slice(),
        })
    );
    for invalid in [b"\"\"".as_slice(), b"\"4FF\"", b"\"17F\"", b"\"3A7\""] {
        assert!(
            with_service_context(invalid, lex).is_err(),
            "accepted {invalid:?}"
        );
    }
}

#[test]
fn lexer_ignores_controls_inside_tokens_and_print_controls_between_tokens() {
    assert_eq!(
        with_service_context(b"END-ISO-\n10303-21;", lex).unwrap()[0].kind,
        TokenKind::Name("END-ISO-10303-21".into())
    );
    assert_eq!(
        with_service_context(b"#\r\n001", lex).unwrap()[0].kind,
        TokenKind::Instance(1)
    );
    assert_eq!(
        with_service_context(b"1\n.5", lex).unwrap()[0].kind,
        TokenKind::Real(crate::scalar::FiniteReal::new(1.5).expect("finite fixture"))
    );

    let tokens = with_service_context(b"1\\N\\2", lex).expect("print control separator");
    assert_eq!(tokens.len(), 2);
    assert!(matches!(tokens[0].kind, TokenKind::Integer(1)));
    assert!(matches!(tokens[1].kind, TokenKind::Integer(2)));
    let error = with_service_context(b"<a\\N\\b>", lex).expect_err("resource print control");
    assert!(error.message.contains("resource"));
}

#[test]
fn lexer_ignores_controls_inside_escaped_literals_and_directives() {
    let token = with_service_context(b"'it'\x01''", lex)
        .expect("apostrophe escape with ignored control")[0]
        .kind
        .clone();
    let TokenKind::String(bytes) = token else {
        panic!("expected string token");
    };
    assert_eq!(decode(&bytes, DirectText::Latin1).unwrap(), "it'");

    let token = with_service_context(b"'a\\\x01N\x02\\b'", lex)
        .expect("string print control with ignored controls")[0]
        .kind
        .clone();
    let TokenKind::String(bytes) = token else {
        panic!("expected string token");
    };
    assert_eq!(decode(&bytes, DirectText::Latin1).unwrap(), "ab");

    assert_eq!(
        with_service_context(b"\"0\\\x01F\x02\\A\"", lex).unwrap()[0].kind,
        TokenKind::Binary(BinaryValue {
            unused_bits: 4,
            data: vec![0xa0].into_boxed_slice(),
        })
    );

    let tokens = with_service_context(b"1\\\x01N\x02\\2", lex)
        .expect("print control separator with ignored controls");
    assert_eq!(tokens.len(), 2);
    assert!(matches!(tokens[0].kind, TokenKind::Integer(1)));
    assert!(matches!(tokens[1].kind, TokenKind::Integer(2)));

    let error =
        with_service_context(b"<a\\\x01N\x02\\b>", lex).expect_err("resource print control");
    assert!(error.message.contains("resource"));
}

#[test]
fn lexer_accepts_exponent_before_trailing_decimal_point() {
    let token = with_service_context(b"6E-16.", lex).expect("real with trailing decimal point")[0]
        .kind
        .clone();
    let TokenKind::Real(value) = token else {
        panic!("expected a real token");
    };
    assert!(value.get().abs() < 1e-15);
}

#[test]
fn lexer_accepts_underscores_and_rejects_hyphens_in_enumeration_names() {
    assert_eq!(
        with_service_context(b"._USER2.", lex).unwrap()[0].kind,
        TokenKind::Enumeration("_USER2".into())
    );
    assert!(with_service_context(b".USER-DEFINED.", lex).is_err());
}

#[test]
fn lexer_distinguishes_entity_and_value_occurrence_names() {
    let tokens =
        with_service_context(b"#001 @002 #pi_value @_LIMIT", lex).expect("occurrence names");
    assert_eq!(tokens[0].kind, TokenKind::Instance(1));
    assert_eq!(tokens[1].kind, TokenKind::ValueInstance(2));
    assert_eq!(tokens[2].kind, TokenKind::ConstantEntity("PI_VALUE".into()));
    assert_eq!(tokens[3].kind, TokenKind::ConstantValue("_LIMIT".into()));

    for input in [b"#0".as_slice(), b"@00"] {
        let error = with_service_context(input, lex).expect_err("zero occurrence name");
        assert_eq!(error.message, "instance name must not be zero");
    }
}

#[test]
fn real_lexeme_rejects_binary64_overflow() {
    for source in [b"1.E9999".as_slice(), b"-1.E9999".as_slice()] {
        let error =
            with_service_context(source, lex).expect_err("overflow cannot enter a real token");
        assert!(error.message.contains("finite binary64 range"));
        assert!(matches!(
            error.into_codec_error(),
            cadmpeg_core::CodecError::Malformed(_)
        ));
    }
}

#[test]
fn real_lexeme_preserves_finite_bits() {
    for number in [-0.0, f64::MAX, f64::from_bits(1)] {
        let source = format!("{number:.17e}");
        let tokens = with_service_context(source.as_bytes(), lex).expect("finite real token");
        let TokenKind::Real(real) = tokens[0].kind else {
            panic!("real token required")
        };
        assert_eq!(real.get().to_bits(), number.to_bits());
    }
}

#[test]
fn plain_and_control_split_lexemes_read_the_same_values() {
    let kinds = |source: &[u8]| {
        with_service_context(source, lex)
            .expect("lexes")
            .into_iter()
            .map(|token| token.kind)
            .collect::<Vec<_>>()
    };
    for (plain, split) in [
        (&b"1.5E3"[..], &b"1.\n5E3"[..]),
        (b"1.5e3", b"1.5\re3"),
        (b"1.5E3", b"1.5D3"),
        (b"1.5e-3", b"1.5d-\n3"),
        (b"-2.", b"-\n2."),
        (b"+42", b"+4\n2"),
        (b"#12", b"#1\n2"),
        (b".T.", b".\nT."),
        (b"CARTESIAN_POINT", b"CARTESIAN_\nPOINT"),
    ] {
        assert_eq!(kinds(plain), kinds(split), "{plain:?} and {split:?}");
    }
}

#[test]
fn comment_delimiters_ignore_embedded_control_bytes() {
    let expected = with_service_context(b"#1=ITEM();", lex).expect("baseline");
    let expected: Vec<_> = expected.into_iter().map(|token| token.kind).collect();
    for source in [
        b"/* note *\n/#1=ITEM();".as_slice(),
        b"/\n* note */#1=ITEM();",
        b"/\r\n* note *\r\n/#1=ITEM();",
    ] {
        let actual: Vec<_> = with_service_context(source, lex)
            .expect("control-split comment delimiters")
            .into_iter()
            .map(|token| token.kind)
            .collect();
        assert_eq!(actual, expected, "{source:?}");
    }
}

#[test]
fn metadata_mode_recovers_closed_malformed_enumeration() {
    for source in [
        b".USER-DEFINED.,1".as_slice(),
        b".USER DEFINED.,1".as_slice(),
        b".A/B.,1".as_slice(),
    ] {
        let tokens = with_service_context(source, |bytes, ctx| {
            let mut lexer = Lexer::new(bytes, ctx);
            lexer.set_literal_admission(super::LiteralAdmission::Metadata);
            let mut tokens = Vec::new();
            while let Some(token) = lexer.next_token()? {
                tokens.push(token);
            }
            Ok::<_, super::LexError>(tokens)
        })
        .expect("metadata enumeration recovery");
        assert_eq!(
            tokens.iter().map(|token| &token.kind).collect::<Vec<_>>(),
            vec![
                &TokenKind::UninterpretedLiteral(Cause::Unreadable),
                &TokenKind::Comma,
                &TokenKind::Integer(1),
            ],
            "{source:?}"
        );
    }
}

#[test]
fn comment_end_handles_long_control_run_without_blowup() {
    let mut input = b"/*".to_vec();
    input.resize(2 + 50_000, b'\n');
    assert_eq!(
        super::comment_end(&input, 0, input.len(), false),
        Some(Err(0))
    );
    input.extend_from_slice(b"*\n/");
    assert_eq!(
        super::comment_end(&input, 0, input.len(), false),
        Some(Ok(input.len()))
    );
}
