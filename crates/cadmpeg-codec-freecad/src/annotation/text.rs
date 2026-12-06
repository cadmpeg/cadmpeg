// SPDX-License-Identifier: Apache-2.0
//! The characters an annotation's stored text shows.

/// The text of a stored line. `FreeCAD` before 0.20 stored a line that is not
/// ASCII as Python's `unicode_escape` encoding, and still reads a line with
/// `\x` in it so.
pub(super) fn line(stored: &str) -> String {
    if !stored.contains("\\x") {
        return stored.to_owned();
    }
    let mut shown = String::new();
    let mut rest = stored;
    while let Some(start) = rest.find('\\') {
        shown.push_str(&rest[..start]);
        let escape = &rest[start + 1..];
        let digits = match escape.chars().next() {
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            _ => 0,
        };
        let plain = match escape.chars().next() {
            Some('n') => Some('\n'),
            Some('t') => Some('\t'),
            Some('r') => Some('\r'),
            Some(quoted @ ('\\' | '\'' | '"')) => Some(quoted),
            _ => None,
        };
        let coded = (digits > 0)
            .then(|| escape.get(1..=digits))
            .flatten()
            .and_then(|code| u32::from_str_radix(code, 16).ok())
            .and_then(char::from_u32);
        let length = if let Some(character) = coded {
            shown.push(character);
            1 + digits
        } else if let Some(character) = plain {
            shown.push(character);
            1
        } else {
            shown.push('\\');
            0
        };
        rest = &escape[length..];
    }
    shown.push_str(rest);
    shown
}

/// The characters that the HTML of a rich annotation shows, a paragraph or a
/// line break starting a line.
pub(super) fn plain(html: &str) -> String {
    let mut reader = Reader {
        lines: Vec::new(),
        open: false,
        keep_spaces: false,
        block: Block::Loose,
    };
    let mut skipped: Option<&str> = None;
    let mut rest = html;
    while !rest.is_empty() {
        let Some(start) = rest.find('<') else {
            if skipped.is_none() {
                reader.characters(rest);
            }
            break;
        };
        match skipped {
            None => reader.characters(&rest[..start]),
            Some("style") if rest[..start].contains("pre-wrap") => reader.keep_spaces = true,
            Some(_) => {}
        }
        let tag = &rest[start..];
        let (body, after) = if let Some(comment) = tag.strip_prefix("<!--") {
            ("", comment.split_once("-->").map_or("", |(_, after)| after))
        } else {
            match tag[1..].split_once('>') {
                Some(split) => split,
                None => {
                    if skipped.is_none() {
                        reader.characters(tag);
                    }
                    break;
                }
            }
        };
        rest = after;
        let closing = body.starts_with('/');
        let name = body
            .trim_start_matches('/')
            .split(|character: char| character.is_whitespace() || character == '/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match (skipped, name.as_str()) {
            (Some(open), name) => {
                if closing && name == open {
                    skipped = None;
                }
            }
            (None, "style" | "script" | "title") if !closing => {
                skipped = match name.as_str() {
                    "style" => Some("style"),
                    "script" => Some("script"),
                    _ => Some("title"),
                };
            }
            (None, "br") => reader.line_break(),
            (
                None,
                "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "ul" | "ol" | "pre"
                | "table" | "tr" | "blockquote" | "body",
            ) => reader.block(match name.as_str() {
                _ if closing => Block::Loose,
                "p" | "li" | "pre" if body.contains("-qt-paragraph-type:empty") => Block::Empty,
                "p" | "li" | "pre" => Block::Paragraph,
                _ => Block::Loose,
            }),
            _ => {}
        }
    }
    reader.block(Block::Loose);
    reader.lines.join("\n")
}

/// The lines read so far. The last one takes characters where it is `open`.
struct Reader {
    lines: Vec<String>,
    open: bool,
    /// The style keeps the spaces of a paragraph.
    keep_spaces: bool,
    block: Block,
}

#[derive(PartialEq, Eq)]
enum Block {
    Loose,
    Paragraph,
    /// A line break in an empty paragraph only gives it height.
    Empty,
}

impl Reader {
    fn characters(&mut self, html: &str) {
        let text = unescape(html);
        if self.keep_spaces && self.block != Block::Loose {
            if !text.is_empty() {
                self.line().push_str(&text);
            }
            return;
        }
        for character in text.chars() {
            if character.is_ascii_whitespace() {
                if self.open && !self.line().is_empty() && !self.line().ends_with(' ') {
                    self.line().push(' ');
                }
            } else {
                self.line().push(character);
            }
        }
    }

    fn line(&mut self) -> &mut String {
        if !self.open {
            self.open = true;
            self.lines.push(String::new());
        }
        let last = self.lines.len() - 1;
        &mut self.lines[last]
    }

    fn line_break(&mut self) {
        if self.block != Block::Empty {
            self.line();
            self.trim();
            self.lines.push(String::new());
        }
    }

    /// Ends the open line, and starts one for a paragraph, which has a line
    /// of its own where it holds nothing too.
    fn block(&mut self, block: Block) {
        if self.open {
            self.trim();
        }
        self.open = false;
        self.block = block;
        if self.block != Block::Loose {
            self.line();
        }
    }

    fn trim(&mut self) {
        if !(self.keep_spaces && self.block != Block::Loose) {
            let line = self.line();
            line.truncate(line.trim_end_matches(' ').len());
        }
    }
}

fn unescape(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('&') {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let entity = rest
            .find(';')
            .map(|end| (&rest[1..end], end + 1))
            .and_then(|(name, length)| entity(name).map(|character| (character, length)));
        let (character, length) = entity.unwrap_or(('&', 1));
        text.push(character);
        rest = &rest[length..];
    }
    text.push_str(rest);
    text
}

fn entity(name: &str) -> Option<char> {
    let code = name.strip_prefix('#');
    if let Some(code) = code {
        let code = match code.strip_prefix(['x', 'X']) {
            Some(hexadecimal) => u32::from_str_radix(hexadecimal, 16),
            None => code.parse(),
        };
        return code.ok().and_then(char::from_u32);
    }
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{line, plain};

    #[test]
    fn a_line_stored_before_0_20_reads_its_escapes() {
        for (stored, shown) in [
            (r"\xd8 10", "Ø 10"),
            (r"\xb1\u0394 a\\b", "±Δ a\\b"),
            (r"C:\xyz", r"C:\xyz"),
            (r"C:\new", r"C:\new"),
        ] {
            assert_eq!(line(stored), shown, "{stored}");
        }
    }

    #[test]
    fn the_text_of_a_rich_annotation_is_the_characters_it_shows() {
        let qt = "<!DOCTYPE HTML><html><head><meta name=\"qrichtext\" content=\"1\" />\
            <style type=\"text/css\">\np, li { white-space: pre-wrap; }\n</style></head>\
            <body style=\" font-size:8pt;\">\n\
            <p style=\" margin-top:0px;\">A &lt; <span style=\" font-weight:600;\">B</span></p>\n\
            <p style=\"-qt-paragraph-type:empty; margin-top:0px;\"><br /></p>\n\
            <p>C&#8960;  D</p></body></html>";
        for (html, shown) in [
            (qt, "A < B\n\nC\u{2300}  D"),
            ("plain note", "plain note"),
            ("one<br>two", "one\ntwo"),
            ("<p> one \n two </p><p>three</p>", "one two\nthree"),
            ("R&D & a < b", "R&D & a < b"),
            ("", ""),
        ] {
            assert_eq!(plain(html), shown, "{html}");
        }
    }
}
