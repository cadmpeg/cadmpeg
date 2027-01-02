// SPDX-License-Identifier: Apache-2.0
//! Content detection for `SolidCraft` designs.
//!
//! A JSON object whose top-level `format` is a design format tag is
//! [`Confidence::High`]; an untagged object with top-level `params` and
//! `features` members is [`Confidence::Medium`]. A ZIP whose directory names
//! both `container.json` and `document.json` is [`Confidence::High`], one
//! that has either of them is [`Confidence::Medium`], and any other ZIP is
//! [`Confidence::Low`], as for every ZIP-based format.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::{ArchiveSnapshot, LocalMember, PackagePolicy};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

use crate::document::design_version;
use crate::package::{is_design_member, DOCUMENT_MEMBER, MARKER_MEMBER};

const BOM: &[u8] = &[0xef, 0xbb, 0xbf];

fn package(ctx: &DecodeContext<'_>, prefix: &[u8]) -> Result<Confidence, CodecError> {
    PackagePolicy {
        forbids: |_: &str| false,
        identifies: is_design_member,
        proves: |_: &LocalMember<'_>| Ok(false),
        member_limit: usize::MAX,
        named: Confidence::Medium,
        bare: Confidence::Low,
        forbidden: Confidence::No,
    }
    .confidence(ctx, prefix)
}

/// Whether `bytes` are a package. A ZIP whose directory lists a design member
/// is a package even when the bytes start as JSON.
pub(crate) fn is_container(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<bool, CodecError> {
    Ok(package(ctx, bytes)? != Confidence::No)
}

pub(crate) fn confidence(ctx: &DecodeContext<'_>, prefix: &[u8]) -> Result<Confidence, CodecError> {
    Ok(match package(ctx, prefix)? {
        Confidence::No => json_confidence(prefix),
        Confidence::Medium if lists_marker_and_document(ctx, prefix)? => Confidence::High,
        confidence => confidence,
    })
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

enum Member<'a> {
    Format(Option<String>),
    Key(&'a [u8]),
}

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
            let Some(next) = self.at.checked_add(1) else {
                self.at = self.bytes.len();
                return;
            };
            self.at = next;
        }
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        if self.bytes.get(self.at) != Some(&b'"') {
            return None;
        }
        let start = self.at.checked_add(1)?;
        let mut at = start;
        loop {
            match self.bytes.get(at)? {
                b'\\' => at = at.checked_add(2)?,
                b'"' => {
                    self.at = at.checked_add(1)?;
                    return self.bytes.get(start..at);
                }
                _ => at = at.checked_add(1)?,
            }
        }
    }

    fn skip_value(&mut self) -> Option<()> {
        let mut depth = 0_usize;
        loop {
            self.skip_whitespace();
            match *self.bytes.get(self.at)? {
                b'"' => {
                    self.string()?;
                }
                b'{' | b'[' => {
                    depth = depth.checked_add(1)?;
                    self.at = self.at.checked_add(1)?;
                }
                b'}' | b']' => {
                    depth = depth.checked_sub(1)?;
                    self.at = self.at.checked_add(1)?;
                }
                b',' | b':' if depth > 0 => self.at = self.at.checked_add(1)?,
                b',' | b':' => return None,
                _ => {
                    while self.bytes.get(self.at).is_some_and(|byte| {
                        !matches!(byte, b',' | b'}' | b']' | b':') && !byte.is_ascii_whitespace()
                    }) {
                        self.at = self.at.checked_add(1)?;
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
                    self.at = self.at.checked_add(1)?;
                    self.skip_whitespace();
                }
                _ => return None,
            }
        } else {
            if self.bytes.get(self.at) != Some(&b'{') {
                return None;
            }
            self.opened = true;
            self.at = self.at.checked_add(1)?;
            self.skip_whitespace();
        }
        let key = self.string()?;
        self.skip_whitespace();
        if self.bytes.get(self.at) != Some(&b':') {
            return None;
        }
        self.at = self.at.checked_add(1)?;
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
    fn a_brace_prefixed_zip_opens_as_its_detected_container() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

        let zip = archive(&[
            RawEntry::stored("document.json", br#"{"format":"solidcraft/57"}"#),
            RawEntry::stored("container.json", br#"{"format":"solidcraft-container/1"}"#),
        ]);
        let mut bytes = b"{prefix}".to_vec();
        bytes.extend_from_slice(&zip);
        let found = confidence(&SolidcraftCodec, &bytes);
        assert_eq!(found, Confidence::High);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let opened = crate::source::Source::open(&ctx, root);
        let disagreement = match &opened {
            Ok(source) if source.package.is_some() => None,
            Ok(_) => Some("opened as a bare document".to_owned()),
            Err(error) => Some(error.to_string()),
        };
        drop(opened);
        ctx.finish_session().expect("session");
        if let Some(disagreement) = disagreement {
            panic!("confidence {found:?}: {disagreement}");
        }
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
