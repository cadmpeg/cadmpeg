// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::View;

use crate::declaration::declaration_at;
use crate::layout::{
    mfc_new_class_header as class, part_root_long as long, part_root_short as short,
};

pub(crate) const TOKEN: &[u8] = b"moPart_c";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Prefix {
    pub(crate) token_offset: usize,
    pub(crate) body_offset: usize,
    pub(crate) first_word: u32,
    pub(crate) trailing_word: Option<u32>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Root {
    Absent,
    Unsupported,
    Supported(Prefix),
}

pub(crate) fn parse(bytes: &[u8]) -> Root {
    let Some(root) = declaration_at(bytes, 0).filter(|root| root.name.as_bytes() == TOKEN) else {
        return Root::Absent;
    };
    if root.schema != 1 {
        return Root::Unsupported;
    }
    let Some(body) = root.body() else {
        return Root::Unsupported;
    };
    let Some(first_word) = body
        .checked_add(short::FIRST_WORD)
        .and_then(|at| View::u32_le_at(bytes, at))
    else {
        return Root::Unsupported;
    };
    let declares = |at: Option<usize>, name: &str| {
        at.and_then(|at| declaration_at(bytes, at))
            .is_some_and(|found| found.schema == 1 && found.name == name)
    };
    let short = declares(body.checked_add(short::LEN), "moHeader_c");
    let long = body
        .checked_add(long::RESERVED)
        .and_then(|at| View::u32_le_at(bytes, at))
        == Some(0)
        && declares(body.checked_add(long::LEN), "moNodeName_c");
    let trailing_word = match (short, long) {
        (true, false) => None,
        (false, true) => body
            .checked_add(long::TRAILING_WORD)
            .and_then(|at| View::u32_le_at(bytes, at)),
        _ => return Root::Unsupported,
    };
    Root::Supported(Prefix {
        token_offset: class::LEN,
        body_offset: body,
        first_word,
        trailing_word,
    })
}

#[cfg(test)]
mod tests {
    use super::{parse, Root};
    use crate::test_support::carchive::declaration;

    #[test]
    fn root_forms_require_their_complete_scalar_prefix_and_successor_declaration() {
        for words in [vec![0u32], vec![15], vec![0, 0, 0], vec![29, 0, 37]] {
            let mut bytes = declaration("moPart_c");
            for word in &words {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend(declaration(if words.len() == 1 {
                "moHeader_c"
            } else {
                "moNodeName_c"
            }));
            let Root::Supported(prefix) = parse(&bytes) else {
                panic!("complete root")
            };
            assert_eq!(prefix.first_word, words[0]);
            assert_eq!(prefix.trailing_word, words.get(2).copied());
            for end in 0..bytes.len() {
                assert!(!matches!(parse(&bytes[..end]), Root::Supported(_)), "{end}");
            }
            let mut embedded = declaration("AuthoredOpaque_c");
            embedded.extend(&bytes);
            assert_eq!(parse(&embedded), Root::Absent);
            let mut unsupported = bytes.clone();
            unsupported[2] = 2;
            assert_eq!(parse(&unsupported), Root::Unsupported);
            if words.len() == 3 {
                unsupported = bytes.clone();
                unsupported[18] = 1;
                assert_eq!(parse(&unsupported), Root::Unsupported);
            }
        }
        assert_eq!(parse(b"unqlite\xa5class\xa8moPart_c\0\0\0\0"), Root::Absent);
        assert_eq!(parse(b"moPart_c\0\0\0\0"), Root::Absent);
    }
}
