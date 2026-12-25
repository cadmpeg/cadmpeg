// SPDX-License-Identifier: Apache-2.0
//! Content detection for `SolidCraft` designs.
//!
//! A JSON object whose top-level `format` is a design format tag is
//! [`Confidence::High`]; an untagged object with top-level `params` and
//! `features` members is [`Confidence::Medium`]. A ZIP whose directory names
//! both `container.json` and `document.json` is [`Confidence::High`], one
//! that has either of them is [`Confidence::Medium`], and any other ZIP is
//! [`Confidence::Low`], as for every ZIP-based format.

use cadmpeg_container::{ArchiveSnapshot, PackageEvidence};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

use crate::document::design_version;
use crate::package::{is_design_member, DOCUMENT_MEMBER, MARKER_MEMBER};

/// UTF-8 byte order mark.
const BOM: &[u8] = &[0xef, 0xbb, 0xbf];

/// Whether `bytes` are a ZIP container and not a JSON document.
pub(crate) fn is_container(bytes: &[u8]) -> bool {
    ArchiveSnapshot::is_archive(bytes, |bytes| {
        let text = bytes.strip_prefix(BOM).unwrap_or(bytes);
        text.trim_ascii_start().starts_with(b"{")
    })
}

/// How strongly a byte prefix names a `SolidCraft` design.
pub(crate) fn confidence(ctx: &DecodeContext<'_>, prefix: &[u8]) -> Result<Confidence, CodecError> {
    Ok(
        match PackageEvidence::read(ctx, prefix, is_design_member, |_| false)? {
            PackageEvidence::None => json_confidence(prefix),
            PackageEvidence::Zip => Confidence::Low,
            PackageEvidence::Listed | PackageEvidence::Named | PackageEvidence::Signed => {
                if lists_marker_and_document(ctx, prefix)? {
                    Confidence::High
                } else {
                    Confidence::Medium
                }
            }
        },
    )
}

/// Whether the ZIP directory at the end of `bytes` names both the marker and
/// the document.
fn lists_marker_and_document(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<bool, CodecError> {
    let mut marker = false;
    let mut document = false;
    ArchiveSnapshot::footer_lists(ctx, bytes, |name| {
        marker |= name == MARKER_MEMBER;
        document |= name == DOCUMENT_MEMBER;
        marker && document
    })
}

/// The confidence of a JSON prefix, from its top-level members.
fn json_confidence(prefix: &[u8]) -> Confidence {
    let prefix = prefix.strip_prefix(BOM).unwrap_or(prefix);
    let mut scan = TopLevel::new(prefix);
    let mut params = false;
    let mut features = false;
    while let Some(member) = scan.next_member() {
        match member {
            Member::Format(Some(text)) if design_version(&text).is_some() => {
                return Confidence::High
            }
            Member::Format(_) => return Confidence::No,
            Member::Key(key) => {
                params |= key == b"params";
                features |= key == b"features";
            }
        }
    }
    if scan.opened && params && features {
        Confidence::Medium
    } else {
        Confidence::No
    }
}

/// One top-level member that the scan reports.
enum Member<'a> {
    /// The `format` member and its string value, when it is a string.
    Format(Option<String>),
    /// Any other member key, unescaped bytes as written.
    Key(&'a [u8]),
}

/// A lexical scan over the top-level members of a JSON object prefix. It
/// tracks strings and nesting only; it stops at the first byte that a JSON
/// object cannot hold at its position.
struct TopLevel<'a> {
    bytes: &'a [u8],
    at: usize,
    opened: bool,
    done: bool,
}

impl<'a> TopLevel<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            at: 0,
            opened: false,
            done: false,
        }
    }

    fn skip_whitespace(&mut self) {
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    /// The raw content of the string that starts at `self.at`, and moves
    /// past it.
    fn string(&mut self) -> Option<&'a [u8]> {
        if self.bytes.get(self.at) != Some(&b'"') {
            return None;
        }
        let start = self.at + 1;
        let mut at = start;
        loop {
            match self.bytes.get(at)? {
                b'\\' => at += 2,
                b'"' => {
                    self.at = at + 1;
                    return self.bytes.get(start..at);
                }
                _ => at += 1,
            }
        }
    }

    /// Moves past one value of any kind.
    fn skip_value(&mut self) -> Option<()> {
        let mut depth = 0_usize;
        loop {
            self.skip_whitespace();
            match *self.bytes.get(self.at)? {
                b'"' => {
                    self.string()?;
                }
                b'{' | b'[' => {
                    depth += 1;
                    self.at += 1;
                }
                b'}' | b']' => {
                    depth = depth.checked_sub(1)?;
                    self.at += 1;
                }
                b',' | b':' if depth > 0 => self.at += 1,
                b',' | b':' => return None,
                _ => {
                    while self.bytes.get(self.at).is_some_and(|byte| {
                        !matches!(byte, b',' | b'}' | b']' | b':') && !byte.is_ascii_whitespace()
                    }) {
                        self.at += 1;
                    }
                }
            }
            if depth == 0 {
                return Some(());
            }
        }
    }

    fn next_member(&mut self) -> Option<Member<'a>> {
        if self.done {
            return None;
        }
        let member = self.member();
        if member.is_none() {
            self.done = true;
        }
        member
    }

    fn member(&mut self) -> Option<Member<'a>> {
        self.skip_whitespace();
        if self.opened {
            match self.bytes.get(self.at)? {
                b',' => {
                    self.at += 1;
                    self.skip_whitespace();
                }
                _ => return None,
            }
        } else {
            if self.bytes.get(self.at) != Some(&b'{') {
                return None;
            }
            self.opened = true;
            self.at += 1;
            self.skip_whitespace();
        }
        let key = self.string()?;
        self.skip_whitespace();
        if self.bytes.get(self.at) != Some(&b':') {
            return None;
        }
        self.at += 1;
        self.skip_whitespace();
        if key == b"format" {
            let value = self
                .string()
                .and_then(|text| std::str::from_utf8(text).ok())
                .map(str::to_owned);
            if value.is_none() {
                self.skip_value()?;
            }
            return Some(Member::Format(value));
        }
        if self.skip_value().is_none() {
            self.done = true;
        }
        Some(Member::Key(key))
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::codec::Confidence;
    use cadmpeg_test_support::detection::confidence;
    use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

    use crate::SolidcraftCodec;

    #[test]
    fn tagged_json_designs_are_high() {
        for text in [
            r#"{"format":"solidcraft/57","name":"A","features":[]}"#,
            "\u{feff}\n {\n  \"name\": \"A\", \"params\": [{\"format\": 1}],\n  \"format\": \"solvecraft/13\"\n}",
        ] {
            assert_eq!(confidence(&SolidcraftCodec, text.as_bytes()), Confidence::High, "{text}");
        }
    }

    #[test]
    fn untagged_json_with_params_and_features_is_medium() {
        assert_eq!(
            confidence(
                &SolidcraftCodec,
                br#"{"name":"A","params":[],"features":[{"type":"box"}]}"#
            ),
            Confidence::Medium
        );
    }

    #[test]
    fn other_json_is_no() {
        for text in [
            r#"{"format":"solidcraft-drawing/3","sheets":[]}"#,
            r#"{"format":"solidcraft/0","features":[]}"#,
            r#"{"ir_version":"11","geometry":{}}"#,
            r#"{"features":[]}"#,
            "[1,2]",
            "",
        ] {
            assert_eq!(
                confidence(&SolidcraftCodec, text.as_bytes()),
                Confidence::No,
                "{text}"
            );
        }
    }

    #[test]
    fn a_zip_naming_marker_and_document_is_high() {
        let bytes = archive(&[
            RawEntry::stored("document.json", br#"{"format":"solidcraft/57"}"#),
            RawEntry::stored("container.json", br#"{"format":"solidcraft-container/1"}"#),
        ]);
        assert_eq!(confidence(&SolidcraftCodec, &bytes), Confidence::High);
    }

    #[test]
    fn a_zip_without_the_design_members_is_low() {
        let bytes = archive(&[RawEntry::stored("readme.txt", b"text")]);
        assert_eq!(confidence(&SolidcraftCodec, &bytes), Confidence::Low);
    }

    #[test]
    fn a_truncated_zip_with_a_leading_document_is_medium() {
        let bytes = archive(&[
            RawEntry::stored("document.json", br#"{"format":"solidcraft/57"}"#),
            RawEntry::stored("container.json", br#"{"format":"solidcraft-container/1"}"#),
        ]);
        assert_eq!(
            confidence(&SolidcraftCodec, &bytes[..60]),
            Confidence::Medium
        );
    }
}
