// SPDX-License-Identifier: Apache-2.0
//! Bounded XML prologue scanning, root `<svg>` detection, and namespace helpers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::codec::Confidence;

use crate::units::is_svg_whitespace;

pub(crate) const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];
pub(crate) const SVG_NS: &str = "http://www.w3.org/2000/svg";
pub(crate) const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
pub(crate) const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
pub(crate) const INKSCAPE_NS: &str = "http://www.inkscape.org/namespaces/inkscape";

/// Maximum XML prologue tokens (`<?...?>`, `<!--...-->`, `<!DOCTYPE...>`) skipped during detection.
// resource-cap: MAX_PROLOGUE_SKIP = 1
const MAX_PROLOGUE_SKIP: usize = 32;

/// Maximum DOCTYPE header bytes retained in metadata.
// resource-cap: MAX_DOCTYPE_BYTES = 1
const MAX_DOCTYPE_BYTES: usize = 256;

/// Detects whether a leading byte prefix represents a W3C SVG XML document.
///
/// Rejects non-SVG XML documents (3DXML, QIF, IDX, STEP XML, IFC XML, HTML,
/// etc.) and `<svg>` elements bound to a foreign XML namespace.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    let bytes = prefix.window();
    let Some((rest, has_svg_doctype)) = skip_xml_prologue(bytes) else {
        return Confidence::No;
    };
    let Some((ns_prefix, after_tag)) = match_svg_opening_tag(rest) else {
        return Confidence::No;
    };
    let tag_end = after_tag
        .iter()
        .position(|&byte| byte == b'>')
        .unwrap_or(after_tag.len());
    let attr_slice = after_tag.get(..tag_end).unwrap_or(after_tag);

    let declared_ns = extract_xmlns_for_prefix(attr_slice, ns_prefix);
    match declared_ns {
        Some(uri) if uri == SVG_NS.as_bytes() => Confidence::High,
        Some(_) => Confidence::No,
        None => {
            if has_svg_doctype || contains_subslice(attr_slice, SVG_NS.as_bytes()) {
                Confidence::High
            } else {
                Confidence::Medium
            }
        }
    }
}

/// Skips UTF-8 BOM, whitespace, XML declarations/PIs, comments, and DOCTYPE.
/// Returns `(remaining_bytes, saw_svg_doctype)`.
pub(crate) fn skip_xml_prologue(mut bytes: &[u8]) -> Option<(&[u8], bool)> {
    bytes = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    let mut saw_svg_doctype = false;
    for _ in 0..MAX_PROLOGUE_SKIP {
        bytes = trim_ascii_start(bytes);
        if let Some(after) = bytes.strip_prefix(b"<?") {
            let end = find_subslice(after, b"?>")?;
            bytes = after.get(end.checked_add(2)?..)?;
            continue;
        }
        if let Some(after) = bytes.strip_prefix(b"<!--") {
            let end = find_subslice(after, b"-->")?;
            bytes = after.get(end.checked_add(3)?..)?;
            continue;
        }
        if bytes.len() >= 9 && bytes[..9].eq_ignore_ascii_case(b"<!DOCTYPE") {
            let (doctype_body, rest) = skip_doctype(bytes)?;
            if contains_subslice(doctype_body, b"DTD SVG")
                || contains_subslice(doctype_body, b"svg11.dtd")
                || contains_subslice(doctype_body, b"svg10.dtd")
            {
                saw_svg_doctype = true;
            }
            bytes = rest;
            continue;
        }
        return Some((bytes, saw_svg_doctype));
    }
    None
}

fn skip_doctype(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut i = 9usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' => bracket_depth = bracket_depth.checked_add(1)?,
                b']' if bracket_depth > 0 => bracket_depth = bracket_depth.checked_sub(1)?,
                b'>' if bracket_depth == 0 => {
                    let body = bytes.get(..=i)?;
                    let rest = bytes.get(i.checked_add(1)?..)?;
                    return Some((body, rest));
                }
                _ => {}
            }
        }
        i = i.checked_add(1)?;
    }
    None
}

pub(crate) fn extract_doctype(text: &str) -> Option<String> {
    let mut bytes = text.as_bytes();
    for _ in 0..MAX_PROLOGUE_SKIP {
        bytes = trim_ascii_start(bytes);
        if let Some(after) = bytes.strip_prefix(b"<?") {
            let end = find_subslice(after, b"?>")?;
            bytes = after.get(end.checked_add(2)?..)?;
            continue;
        }
        if let Some(after) = bytes.strip_prefix(b"<!--") {
            let end = find_subslice(after, b"-->")?;
            bytes = after.get(end.checked_add(3)?..)?;
            continue;
        }
        if bytes.len() >= 9 && bytes[..9].eq_ignore_ascii_case(b"<!DOCTYPE") {
            let (body, _) = skip_doctype(bytes)?;
            let s = std::str::from_utf8(body).ok()?.trim();
            let truncated: String = s
                .chars()
                .take(MAX_DOCTYPE_BYTES)
                .map(|ch| if is_svg_whitespace(ch) { ' ' } else { ch })
                .collect();
            return Some(truncated);
        }
        break;
    }
    None
}

/// Matches `<svg` or `<prefix:svg` followed by `>`, `/`, or ASCII whitespace.
/// Returns `(optional_prefix, remaining_after_tag_name)`.
pub(crate) fn match_svg_opening_tag(bytes: &[u8]) -> Option<(Option<&[u8]>, &[u8])> {
    let rest = bytes.strip_prefix(b"<")?;
    let name_end = rest
        .iter()
        .position(|&b| matches!(b, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n'))?;
    let name = rest.get(..name_end)?;
    let tail = rest.get(name_end..)?;
    if name == b"svg" {
        return Some((None, tail));
    }
    let colon = name.iter().position(|&b| b == b':')?;
    let prefix = name.get(..colon)?;
    let local = name.get(colon.checked_add(1)?..)?;
    if local == b"svg" && is_valid_ncname(prefix) {
        Some((Some(prefix), tail))
    } else {
        None
    }
}

fn is_valid_ncname(bytes: &[u8]) -> bool {
    let Some((&first, rest)) = bytes.split_first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    rest.iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// Scans opening-tag attributes for `xmlns="..."` (when `prefix` is `None`) or
/// `xmlns:<prefix>="..."` (when `prefix` is `Some`).
fn extract_xmlns_for_prefix<'a>(mut attrs: &'a [u8], prefix: Option<&[u8]>) -> Option<&'a [u8]> {
    while !attrs.is_empty() {
        attrs = trim_ascii_start(attrs);
        if attrs.is_empty() || attrs[0] == b'/' || attrs[0] == b'>' {
            break;
        }
        let name_end = attrs
            .iter()
            .position(|&b| b == b'=' || b.is_ascii_whitespace() || b == b'/' || b == b'>')
            .unwrap_or(attrs.len());
        let name = attrs.get(..name_end)?;
        attrs = trim_ascii_start(attrs.get(name_end..)?);
        let Some(after_eq) = attrs.strip_prefix(b"=") else {
            let next_space = attrs
                .iter()
                .position(u8::is_ascii_whitespace)
                .unwrap_or(attrs.len());
            attrs = attrs.get(next_space..).unwrap_or(&[]);
            continue;
        };
        attrs = trim_ascii_start(after_eq);
        let Some((&quote, after_quote)) = attrs.split_first() else {
            break;
        };
        if quote != b'"' && quote != b'\'' {
            break;
        }
        let val_end = after_quote.iter().position(|&b| b == quote)?;
        let value = after_quote.get(..val_end)?;
        attrs = after_quote.get(val_end.checked_add(1)?..).unwrap_or(&[]);

        let matches_target = match prefix {
            None => name == b"xmlns",
            Some(p) => name
                .strip_prefix(b"xmlns:")
                .is_some_and(|declared| declared == p),
        };
        if matches_target {
            return Some(value);
        }
    }
    None
}

fn trim_ascii_start(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    find_subslice(haystack, needle).is_some()
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::codec::Confidence;

    use super::detect;

    fn detect_bytes(data: &[u8]) -> Confidence {
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(data, &arena, &DecodePolicy::default()).expect("ctx");
        let res = detect(root);
        ctx.finish_session().expect("finish");
        res
    }

    #[test]
    fn detects_svg_variants_and_rejects_non_svg_xml() {
        assert_eq!(
            detect_bytes(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
            Confidence::High
        );
        assert_eq!(
            detect_bytes(
                b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n<!-- comment -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n<svg width=\"10mm\" height=\"10mm\"/>"
            ),
            Confidence::High
        );
        assert_eq!(
            detect_bytes(b"<svg:svg xmlns:svg=\"http://www.w3.org/2000/svg\"/>"),
            Confidence::High
        );
        assert_eq!(
            detect_bytes(b"<svg width=\"100\" height=\"100\"></svg>"),
            Confidence::Medium
        );

        for foreign in [
            b"<?xml version=\"1.0\"?><Model_3dxml xmlns=\"http://www.3ds.com/xsd/3DXML\"/>"
                .as_slice(),
            b"<?xml version=\"1.0\"?><QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\"/>",
            b"<?xml version=\"1.0\"?><EDMDDataSet/>",
            b"<?xml version=\"1.0\"?><uos xmlns=\"http://www.iso.org/iso/10303/28/2\"/>",
            b"<?xml version=\"1.0\"?><ifcXML/>",
            b"<!DOCTYPE html><html><body><svg></svg></body></html>",
            b"<svg xmlns=\"http://example.com/not-svg\"/>",
            b"<svg:svg xmlns:svg=\"http://example.com/not-svg\"/>",
            b"<svg_other/>",
            b"{\"format\":\"cadir\"}",
            b"ISO-10303-21;\nHEADER;",
        ] {
            assert_eq!(
                detect_bytes(foreign),
                Confidence::No,
                "should reject: {}",
                String::from_utf8_lossy(foreign)
            );
        }
    }
}
