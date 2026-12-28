// SPDX-License-Identifier: Apache-2.0
//! Text written into an XML 1.0 document.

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

#[cfg(test)]
mod tests {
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
}
