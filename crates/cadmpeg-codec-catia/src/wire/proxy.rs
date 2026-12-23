// SPDX-License-Identifier: Apache-2.0
//! Inline connector proxy records (`docs/formats/catia.md` §3.7.8).

use cadmpeg_core::decode::View;

use crate::layout::connector_proxy_point as proxy_point;
use crate::wire::tokens::{catalog_entry, entity_identity};

/// The lead byte of an inline connector proxy record.
pub(crate) const PROXY_LEAD: u8 = 0x08;

/// Layout of the trailing point part of a connector proxy record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PointForm {
    pub(crate) opening: [u8; 5],
    pub(crate) len: usize,
    pub(crate) big_endian: bool,
    pub(crate) has_entity: bool,
}

const POINT_FORMS: [PointForm; 4] = [
    PointForm {
        opening: proxy_point::OPENING_VALUE,
        len: proxy_point::TERMINATOR + 1,
        big_endian: false,
        has_entity: true,
    },
    PointForm {
        opening: [0xa5, 0x01, 0x00, 0x00, 0x00],
        len: 38,
        big_endian: true,
        has_entity: true,
    },
    PointForm {
        opening: [0xa1, 0x0b, 0x00, 0x00, 0x00],
        len: 34,
        big_endian: false,
        has_entity: false,
    },
    PointForm {
        opening: [0xa1, 0x01, 0x00, 0x00, 0x00],
        len: 34,
        big_endian: true,
        has_entity: false,
    },
];

/// Wire encoding of a proxy record's field names and integer selectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProxyForm {
    /// Whether field names admit the legacy `<inclusive_len:02..=33> <bytes>` form.
    pub(crate) allow_inline_names: bool,
    /// Whether multi-byte lengths and `80 <u32>` selectors are big-endian.
    pub(crate) big_endian: bool,
}

impl ProxyForm {
    pub(crate) const COMPACT: Self = Self {
        allow_inline_names: false,
        big_endian: false,
    };

    fn u32_at(self, bytes: &[u8], at: usize) -> Option<u32> {
        if self.big_endian {
            View::u32_be_at(bytes, at)
        } else {
            View::u32_le_at(bytes, at)
        }
    }

    fn selector(self, bytes: &[u8], at: usize) -> Option<(u32, usize)> {
        if self.big_endian && bytes.get(at) == Some(&0x80) {
            return Some((self.u32_at(bytes, at.checked_add(1)?)?, at.checked_add(5)?));
        }
        entity_identity(bytes, at)
    }

    fn skip_name(self, bytes: &[u8], at: usize) -> Option<usize> {
        if let Some((_, end)) = catalog_entry(bytes, at) {
            return Some(end);
        }
        if self.allow_inline_names {
            let lead = *bytes.get(at)?;
            if (0x02..=0x33).contains(&lead) {
                let end = at.checked_add(usize::from(lead))?;
                return (end <= bytes.len()).then_some(end);
            }
        }
        None
    }
}

/// Decoded framing of one inline connector proxy record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawProxy<'a> {
    pub(crate) entity_id: u32,
    pub(crate) element: Option<&'a [u8]>,
    pub(crate) point: &'a [u8],
    pub(crate) point_form: PointForm,
    /// Byte offset immediately after the proxy's terminating `FE`.
    pub(crate) end: usize,
}

/// The point layout matching the prefix of `bytes`.
fn point_form(bytes: &[u8]) -> Option<PointForm> {
    POINT_FORMS
        .iter()
        .copied()
        .find(|form| bytes.starts_with(&form.opening))
}

/// The entity identity of an inline proxy body and the offset after `EA <entity:u32le>`.
///
/// The body opens `08 <field> <field> [<stamp>] <identity> <identity> EA <entity:u32le>`,
/// and `<stamp>` is `FE F6 <byte[16]>` or `<identity> <byte>`.
pub(crate) fn identity(body: &[u8], form: ProxyForm) -> Option<(u32, usize)> {
    (body.first() == Some(&PROXY_LEAD)).then_some(())?;
    let at = form.skip_name(body, 1)?;
    let at = form.skip_name(body, at)?;
    let stamped = if body.get(at..)?.starts_with(&[0xfe, 0xf6]) {
        at.checked_add(18)
    } else {
        form.selector(body, at).map(|(_, end)| end + 1)
    };
    [Some(at), stamped].into_iter().flatten().find_map(|at| {
        let (_, at) = form.selector(body, at)?;
        let (_, at) = form.selector(body, at)?;
        (body.get(at) == Some(&0xea)).then_some(())?;
        let entity_id = View::u32_le_at(body, at + 1).filter(|id| *id != 0)?;
        Some((entity_id, at + 5))
    })
}

/// Parse one inline connector proxy record from the start of `body`.
pub(crate) fn read(body: &[u8], form: ProxyForm) -> Option<RawProxy<'_>> {
    let (entity_id, at) = identity(body, form)?;
    let (element, mut at) = if body.get(at) == Some(&0xfe) {
        (None, at + 1)
    } else {
        let (_, after_id) = form.selector(body, at)?;
        match body.get(after_id)? {
            0xe6 => (None, after_id + 1),
            0xe5 => {
                let start = after_id.checked_add(5)?;
                let length = usize::try_from(form.u32_at(body, after_id + 1)?).ok()?;
                let end = start.checked_add(length)?;
                (Some(body.get(start..end)?), end)
            }
            _ => return None,
        }
    };
    if point_form(body.get(at..)?).is_none() {
        let links;
        (links, at) = form.selector(body, at)?;
        for _ in 0..links {
            at = form.skip_name(body, at)?;
            (_, at) = form.selector(body, at)?;
        }
    }
    let matched = point_form(body.get(at..)?)?;
    let end = at.checked_add(matched.len)?;
    let point = body.get(at..end)?;
    let terminator = if matched.has_entity {
        proxy_point::TERMINATOR
    } else {
        matched.len - 1
    };
    (point.get(terminator) == Some(&0xfe)).then_some(RawProxy {
        entity_id,
        element,
        point,
        point_form: matched,
        end,
    })
}
