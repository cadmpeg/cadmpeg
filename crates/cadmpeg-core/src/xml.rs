// SPDX-License-Identifier: Apache-2.0
//! Text written into an XML 1.0 document, and the root of one that is read.

fn skip_until<'a>(body: &'a [u8], end: &[u8]) -> Option<&'a [u8]> {
    let at = body.windows(end.len()).position(|window| window == end)?;
    body.get(at..)?.strip_prefix(end)
}

fn doctype_body(tag: &[u8]) -> Option<&[u8]> {
    let body = tag.strip_prefix(b"!DOCTYPE")?;
    body.first()
        .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'[')
        .then_some(body)
}

fn skip_doctype(mut rest: &[u8]) -> Option<&[u8]> {
    let mut bracket_depth = 0_usize;
    while let Some((&byte, tail)) = rest.split_first() {
        match byte {
            b'\'' | b'"' => {
                rest = skip_until(tail, &[byte])?;
            }
            b'<' => {
                if let Some(body) = tail.strip_prefix(b"!--") {
                    rest = skip_until(body, b"-->")?;
                } else if let Some(body) = tail.strip_prefix(b"?") {
                    rest = skip_until(body, b"?>")?;
                } else {
                    rest = tail;
                }
            }
            b'[' => {
                bracket_depth = bracket_depth.checked_add(1)?;
                rest = tail;
            }
            b']' => {
                bracket_depth = bracket_depth.checked_sub(1)?;
                rest = tail;
            }
            b'>' if bracket_depth == 0 => return Some(tail),
            _ => rest = tail,
        }
    }
    None
}

/// The name of the root element of an XML document and its attributes, as the
/// text states them. `None` where `bytes` do not hold its whole start tag.
#[must_use]
pub fn root_tag(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut rest = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let tag = loop {
        let tag = rest.trim_ascii_start().strip_prefix(b"<")?;
        if let Some(body) = doctype_body(tag) {
            rest = skip_doctype(body)?;
            continue;
        }
        let marks: [(&[u8], &[u8]); 3] = [(b"?", b"?>"), (b"!--", b"-->"), (b"!", b">")];
        let mut marked = marks.into_iter();
        // The mark that ends a comment does not share its hyphens with the
        // mark that starts it.
        let Some((body, end)) =
            marked.find_map(|(start, end)| Some((tag.strip_prefix(start)?, end)))
        else {
            break tag;
        };
        rest = skip_until(body, end)?;
    };
    let mut quote = None;
    let end = tag.iter().position(|byte| match quote {
        Some(delimiter) => {
            if *byte == delimiter {
                quote = None;
            }
            false
        }
        None => {
            if matches!(byte, b'\'' | b'"') {
                quote = Some(*byte);
            }
            *byte == b'>'
        }
    })?;
    let tag = tag.get(..end)?;
    let name = tag
        .iter()
        .position(|byte| byte.is_ascii_whitespace() || *byte == b'/')
        .unwrap_or(end);
    let (name, attributes) = tag.split_at_checked(name)?;
    (!name.is_empty()).then_some((name, attributes))
}

/// The part of an XML name after its prefix.
#[must_use]
pub fn local_name(name: &[u8]) -> &[u8] {
    name.rsplit(|byte| *byte == b':').next().unwrap_or(name)
}

/// Where a text stands in an XML document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XmlPlace {
    /// The value of an attribute, between quotation marks.
    Attribute,
    /// The content of an element.
    Content,
}

/// Whether XML 1.0 has no form for `character` (2.2), so that a reader refuses a
/// document that holds it, also as a reference.
pub fn has_no_form(character: char) -> bool {
    let line_or_tab = matches!(character, '\t' | '\n' | '\r');
    matches!(character, '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}') && !line_or_tab
}

/// Appends `value` to `output` so that an XML reader gives `value` back, and
/// reports whether any character for which [`has_no_form`] holds was left out.
///
/// A reader takes a tab and a line feed in an attribute for spaces (XML 1.0,
/// 3.3.3) and a carriage return anywhere for a line feed (2.11), so these are
/// written as character references.
#[must_use]
pub fn push_xml(output: &mut String, value: &str, place: XmlPlace) -> bool {
    let attribute = place == XmlPlace::Attribute;
    let mut written = 0;
    let mut dropped = false;
    for (at, character) in value.char_indices() {
        let form = match character {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' if attribute => "&quot;",
            '\'' if attribute => "&apos;",
            '\t' if attribute => "&#9;",
            '\n' if attribute => "&#10;",
            '\r' => "&#13;",
            _ if has_no_form(character) => {
                dropped = true;
                ""
            }
            _ => continue,
        };
        output.push_str(&value[written..at]);
        output.push_str(form);
        written = at + character.len_utf8();
    }
    output.push_str(&value[written..]);
    dropped
}

/// `value` as [`push_xml`] writes it. A character that is left out leaves a mark
/// that [`remove_omission_marks`] removes from the finished document.
#[must_use]
pub fn escaped_xml(value: &str, place: XmlPlace) -> String {
    let mut output = String::with_capacity(value.len());
    if push_xml(&mut output, value, place) {
        output.push('\0');
    }
    output
}

/// Removes every character for which [`has_no_form`] holds from `document`, the
/// marks of [`escaped_xml`] among them, and reports whether there was one.
#[must_use]
pub fn remove_omission_marks(document: &mut String) -> bool {
    let length = document.len();
    document.retain(|character| !has_no_form(character));
    document.len() != length
}

#[cfg(test)]
mod tests {
    use super::{local_name, root_tag};
    use super::{push_xml, XmlPlace};

    fn written(value: &str, place: XmlPlace) -> (String, bool) {
        let mut output = String::new();
        let dropped = push_xml(&mut output, value, place);
        (output, dropped)
    }

    #[test]
    fn a_reader_gives_back_the_text_in_either_place() {
        for value in [
            "",
            "Config 1",
            "a\tb\nc\rd\r\ne",
            "\"it's\" <a> & ]]> &#10;",
            " \u{7f}\u{85}\u{2028}\u{fffd}\u{1f600} ",
        ] {
            let (attr, attr_dropped) = written(value, XmlPlace::Attribute);
            let (content, content_dropped) = written(value, XmlPlace::Content);
            assert!(!attr_dropped && !content_dropped, "{value:?}");
            let text = format!("<r a=\"{attr}\">{content}</r>");
            let document = roxmltree::Document::parse(&text).expect("the document is well formed");
            let root = document.root_element();
            assert_eq!(root.attribute("a"), Some(value), "{text}");
            assert_eq!(root.text().unwrap_or_default(), value, "{text}");
        }
    }

    #[test]
    fn a_character_that_xml_has_no_form_for_is_left_out() {
        for place in [XmlPlace::Attribute, XmlPlace::Content] {
            assert_eq!(
                written("a\0b\u{1f}c\u{fffe}\u{ffff}d", place),
                ("abcd".to_owned(), true)
            );
            assert_eq!(
                written("a\u{8}\u{b}\u{c}\u{e}b", place),
                ("ab".to_owned(), true)
            );
        }
    }

    #[test]
    fn the_root_tag_is_the_first_element() {
        for (text, name, attributes) in [
            ("<a>", "a", ""),
            ("<a/>", "a", "/"),
            (
                "\u{feff} <?xml version='1.0'?>\n<!-- <b> --> <a b='>' c=\"'\">",
                "a",
                " b='>' c=\"'\"",
            ),
            ("<!--> <b> --><a>", "a", ""),
            ("<?> <b> ?><a>", "a", ""),
            ("<!DOCTYPE a><x:a\tb='1'/><c>", "x:a", "\tb='1'/"),
        ] {
            let found = root_tag(text.as_bytes());
            assert_eq!(
                found,
                Some((name.as_bytes(), attributes.as_bytes())),
                "{text}"
            );
        }
        for text in [
            "",
            "a",
            "<",
            "<>",
            "< a>",
            "<a",
            "<a b='>'",
            "<?xml",
            "<!-- <a> ",
            "x<a>",
        ] {
            assert_eq!(root_tag(text.as_bytes()), None, "{text}");
        }
        assert_eq!(local_name(b"x:a"), b"a");
        assert_eq!(local_name(b"a"), b"a");
    }

    #[test]
    fn root_tag_skips_doctype_internal_subset_declarations() {
        for (text, name, attributes) in [
            (
                "<!DOCTYPE robot [ <!ENTITY m \"1\"> ]>\n<robot name=\"r\"><link name=\"a\"/></robot>\n",
                "robot",
                " name=\"r\"",
            ),
            (
                "<!DOCTYPE a [ <!ENTITY q \"a > b ] c\"> <!ENTITY s 'd > e ] f'> ]><a k='1'/>",
                "a",
                " k='1'/",
            ),
            (
                "<!DOCTYPE a [ <!-- comment ]> ' \" [ --> <?pi data ]> ' \" [ ?> ]><a/>",
                "a",
                "/",
            ),
            (
                "<!DOCTYPE a [ <!ENTITY x \"<!-- ]> <?\"> <!ENTITY y '<!-- ]> <?'> ]><a/>",
                "a",
                "/",
            ),
            (
                "<!DOCTYPE a [ <!--> ]> --> <?> ]> ?> ]><a/>",
                "a",
                "/",
            ),
            (
                "<!DOCTYPE a SYSTEM \"http://example.com/a>b[c.dtd\"><a/>",
                "a",
                "/",
            ),
            (
                "<!DOCTYPE a PUBLIC \"-//X > [//EN\" 'a>b[c.dtd' [ <!ENTITY m \"1\"> ]><a/>",
                "a",
                "/",
            ),
            (
                "<!DOCTYPE a [ <![INCLUDE[ <!ENTITY m \"1\"> ]]> ]><a/>",
                "a",
                "/",
            ),
            (
                "<!DOCTYPE[<!ENTITY m \"1\">]><a/>",
                "a",
                "/",
            ),
            (
                "<?xml version=\"1.0\"?>\n<!DOCTYPE a [ <!ENTITY m \"1\"> ]>\n<!-- c -->\n<a/>",
                "a",
                "/",
            ),
        ] {
            let found = root_tag(text.as_bytes());
            assert_eq!(
                found,
                Some((name.as_bytes(), attributes.as_bytes())),
                "{text}"
            );
        }

        for text in [
            "<!DOCTYPE",
            "<!DOCTYPE ",
            "<!DOCTYPE a",
            "<!DOCTYPE a [",
            "<!DOCTYPE a [ <!ENTITY m \"1\">",
            "<!DOCTYPE a [ <!ENTITY m \"1\"> ]",
            "<!DOCTYPE a [ <!ENTITY m \"1",
            "<!DOCTYPE a [ <!ENTITY m '1",
            "<!DOCTYPE a [ <!-- unclosed ]>",
            "<!DOCTYPE a [ <?pi unclosed ]>",
            "<!DOCTYPE a [ [ ]><a/>",
            "<!DOCTYPE a [ <!ENTITY m \"1\"> ]]><a/>",
            "<!DOCTYPE a ]><a/>",
            "<!DOCTYPE a SYSTEM \"unclosed><a/>",
            "<!DOCTYPE a SYSTEM 'unclosed><a/>",
            "<!DOCTYPE a [ <!ENTITY m \"1\"> ]>",
            "<!doctype a [ <!ENTITY m \"1\"> ]><a/>",
        ] {
            assert_eq!(root_tag(text.as_bytes()), None, "{text}");
        }
    }
}
