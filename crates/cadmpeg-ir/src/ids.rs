// SPDX-License-Identifier: Apache-2.0
//! Typed string identifiers for the IR graph.
//!
//! Each identity kind wraps a string in a distinct newtype, preventing references
//! between incompatible entity arenas and state-local member sets. Entity IDs
//! must be stable and globally unique within a document. State-local IDs need
//! only be unique within their owning state.
//!
//! Entity IDs follow `<format>:<scope>:<kind>#<key>` (exactly three colon
//! components before `#`, the first a codec id). Compose typed IDs from an [`IdentityNamespace`]
//! and an [`IdentityKey`]; validate existing strings with [`is_valid_identity`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

#[doc(hidden)]
pub mod comparison;
pub mod component;

use crate::nodes::Go as _;
use cadmpeg_core::text::push_lower_hex;

fn deserialize_local_id<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    cadmpeg_core::absent_key::deserialize_admitted(deserializer, |value: String| {
        if value.is_empty() || value.chars().any(char::is_whitespace) {
            Err(IdentityError::InvalidId { value })
        } else {
            Ok(value)
        }
    })
}
use std::convert::Infallible;
use std::fmt::{self, Display};
use std::sync::Arc;

const CLS_PLAIN: u8 = 1;
const CLS_CODEC: u8 = 2;
const CLS_COLON: u8 = 4;

const ID_BYTE_CLASS: [u8; 256] = {
    let mut table = [0_u8; 256];
    let mut i = 0_usize;
    while i < 128 {
        table[i] = match i {
            // b'\t'..=b'\r' | b' ' | b'#'
            0x09..=0x0d | 0x20 | 0x23 => 0,
            // b':'
            0x3a => CLS_COLON,
            // b'0'..=b'9' | b'a'..=b'z'
            0x30..=0x39 | 0x61..=0x7a => CLS_PLAIN | CLS_CODEC,
            _ => CLS_PLAIN,
        };
        let Some(next) = i.checked_add(1) else {
            break;
        };
        i = next;
    }
    table
};

/// True when `id` matches `<format>:<scope>:<kind>#<key>`.
///
/// The format is a codec id (§2.2), the key is non-empty and contains no
/// `#`, and the whole id has no whitespace.
#[must_use]
pub fn is_valid_identity(id: &str) -> bool {
    let bytes = id.as_bytes();
    let len = bytes.len();
    let mut i = 0_usize;
    // Phase 0: format (`[a-z0-9]+`) followed by `:`
    while i < len && (ID_BYTE_CLASS[usize::from(bytes[i])] & CLS_CODEC) != 0 {
        let Some(next) = i.checked_add(1) else {
            return false;
        };
        i = next;
    }
    if i == 0 || i >= len || bytes[i] != b':' {
        return false;
    }
    let Some(next) = i.checked_add(1) else {
        return false;
    };
    i = next;
    // Phase 1: scope (non-empty, no `:`, `#`, whitespace) followed by `:`
    let s1 = i;
    while i < len && (ID_BYTE_CLASS[usize::from(bytes[i])] & CLS_PLAIN) != 0 {
        let Some(next) = i.checked_add(1) else {
            return false;
        };
        i = next;
    }
    if i < len && bytes[i] >= 0x80 {
        return is_valid_identity_unicode(id);
    }
    if i == s1 || i >= len || bytes[i] != b':' {
        return false;
    }
    let Some(next) = i.checked_add(1) else {
        return false;
    };
    i = next;
    // Phase 2: kind (non-empty, no `:`, `#`, whitespace) followed by `#`
    let s2 = i;
    while i < len && (ID_BYTE_CLASS[usize::from(bytes[i])] & CLS_PLAIN) != 0 {
        let Some(next) = i.checked_add(1) else {
            return false;
        };
        i = next;
    }
    if i < len && bytes[i] >= 0x80 {
        return is_valid_identity_unicode(id);
    }
    if i == s2 || i >= len || bytes[i] != b'#' {
        return false;
    }
    let Some(next) = i.checked_add(1) else {
        return false;
    };
    i = next;
    // Phase 3: key (non-empty, no `#`, whitespace; `:` allowed)
    let s3 = i;
    while i < len && (ID_BYTE_CLASS[usize::from(bytes[i])] & (CLS_PLAIN | CLS_COLON)) != 0 {
        let Some(next) = i.checked_add(1) else {
            return false;
        };
        i = next;
    }
    if i == len {
        return i > s3;
    }
    if bytes[i] >= 0x80 {
        return is_valid_identity_unicode(id);
    }
    false
}

/// True when `segment` is a non-empty ASCII scope/prefix segment containing no
/// `:`, `#`, or whitespace (so substituting it into the scope component of a
/// valid [`Identity`] preserves validity).
#[must_use]
#[inline]
pub fn is_valid_ascii_scope_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .bytes()
            .all(|b| (ID_BYTE_CLASS[usize::from(b)] & CLS_PLAIN) != 0)
}

#[cold]
#[inline(never)]
fn is_valid_identity_unicode(id: &str) -> bool {
    let mut separators = 0_u8;
    let mut key = false;
    let mut nonempty = false;
    for character in id.chars() {
        if character.is_whitespace() {
            return false;
        }
        match character {
            '#' if key || !nonempty || separators != 2 => return false,
            '#' => {
                key = true;
                nonempty = false;
            }
            ':' if !key => {
                if !nonempty || separators == 2 {
                    return false;
                }
                let Some(next) = separators.checked_add(1) else {
                    return false;
                };
                separators = next;
                nonempty = false;
            }
            _ => nonempty = true,
        }
    }
    key && nonempty
}

/// An entity identity with validated namespace and key grammar.
///
/// The text is shared: a clone is a reference-count increment, and two
/// clones of one identity compare equal by pointer before any text compare.
#[derive(Debug, Clone, Eq, cadmpeg_derive::StructuralOrd)]
pub struct Identity(Arc<str>);

impl PartialEq for Identity {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}

impl std::hash::Hash for Identity {
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl PartialOrd for Identity {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Identity {
    #[inline]
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        if Arc::ptr_eq(&self.0, &other.0) {
            std::cmp::Ordering::Equal
        } else {
            self.0.cmp(&other.0)
        }
    }
}

impl serde::Serialize for Identity {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for Identity {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Text;

        impl serde::de::Visitor<'_> for Text {
            type Value = Identity;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a string")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Identity, E> {
                if is_valid_identity(value) {
                    Ok(Identity(read_text(value)))
                } else {
                    Err(E::custom(IdentityError::InvalidId {
                        value: value.to_owned(),
                    }))
                }
            }

            fn visit_bytes<E: serde::de::Error>(self, value: &[u8]) -> Result<Identity, E> {
                match std::str::from_utf8(value) {
                    Ok(text) => self.visit_str(text),
                    Err(_) => Err(E::invalid_value(serde::de::Unexpected::Bytes(value), &self)),
                }
            }
        }

        deserializer.deserialize_string(Text)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Identity {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Identity".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let ws = cadmpeg_core::text::UNICODE_WHITESPACE_CLASS;
        let pattern = format!(r"^[a-z0-9]+:[^:#{ws}]+:[^:#{ws}]+#[^#{ws}]+(?![\s\S])");
        schemars::json_schema!({
            "description": "An entity identity with validated namespace and key grammar.",
            "type": "string",
            "pattern": pattern
        })
    }
}

impl Identity {
    /// Admit a string matching the entity identity grammar.
    pub fn new(value: impl Into<String>) -> Result<Self, IdentityError> {
        Self::admit_text(value.into()).map_err(|value| IdentityError::InvalidId { value })
    }

    fn admit_borrowed<T: AsRef<str>>(
        text: T,
        into_arc: impl FnOnce(T) -> Arc<str>,
    ) -> Result<Self, IdentityError> {
        if is_valid_identity(text.as_ref()) {
            Ok(Self(into_arc(text)))
        } else {
            Err(IdentityError::InvalidId {
                value: text.as_ref().to_owned(),
            })
        }
    }

    /// Admit borrowed identity text, allocating shared storage once when valid.
    pub fn try_from_str(value: &str) -> Result<Self, IdentityError> {
        Self::admit_borrowed(value, Arc::from)
    }

    /// Replace `<scheme_prefix><old_scope>@` at the start of this already
    /// admitted identity with `<scheme_prefix><new_scope>@`, avoiding full
    /// re-validation when `new_scope` is a valid ASCII scope segment.
    ///
    /// Returns `None` if `self` does not begin with `<scheme_prefix><old_scope>@`
    /// or `new_scope` is not a valid ASCII scope segment.
    #[must_use]
    pub fn rescope_prefix(
        &self,
        scheme_prefix: &str,
        old_scope: &str,
        new_scope: &str,
    ) -> Option<Self> {
        if !is_valid_ascii_scope_segment(new_scope)
            || !scheme_prefix
                .strip_suffix(':')
                .is_some_and(|prefix| !prefix.is_empty() && !prefix.contains(':'))
            || old_scope.bytes().any(|b| matches!(b, b':' | b'#'))
        {
            return None;
        }
        let rest = self
            .as_str()
            .strip_prefix(scheme_prefix)?
            .strip_prefix(old_scope)?
            .strip_prefix('@')?;
        let total = scheme_prefix
            .len()
            .checked_add(new_scope.len())?
            .checked_add(1)?
            .checked_add(rest.len())?;
        if total <= 192 {
            let mut buf = [0_u8; 192];
            let p1 = scheme_prefix.len();
            let p2 = p1.checked_add(new_scope.len())?;
            let p3 = p2.checked_add(1)?;
            buf[..p1].copy_from_slice(scheme_prefix.as_bytes());
            buf[p1..p2].copy_from_slice(new_scope.as_bytes());
            buf[p2] = b'@';
            buf[p3..total].copy_from_slice(rest.as_bytes());
            if let Ok(text) = std::str::from_utf8(&buf[..total]) {
                debug_assert!(is_valid_identity(text));
                return Some(Self(Arc::from(text)));
            }
        }
        let mut out = String::with_capacity(total);
        out.push_str(scheme_prefix);
        out.push_str(new_scope);
        out.push('@');
        out.push_str(rest);
        debug_assert!(is_valid_identity(&out));
        Some(Self(Arc::from(out)))
    }

    pub(crate) fn join_admitted(prefix: &str, suffix: &str) -> Self {
        let total = prefix.len().checked_add(suffix.len());
        if let Some(total) = total.filter(|&n| n <= 192) {
            let mut buf = [0_u8; 192];
            buf[..prefix.len()].copy_from_slice(prefix.as_bytes());
            buf[prefix.len()..total].copy_from_slice(suffix.as_bytes());
            if let Ok(text) = std::str::from_utf8(&buf[..total]) {
                debug_assert!(is_valid_identity(text));
                return Self(Arc::from(text));
            }
        }
        let mut out = total.map_or_else(String::new, String::with_capacity);
        out.push_str(prefix);
        out.push_str(suffix);
        debug_assert!(is_valid_identity(&out));
        Self(Arc::from(out))
    }

    pub(crate) fn admit_text(value: String) -> Result<Self, String> {
        if is_valid_identity(&value) {
            Ok(Self(Arc::from(value)))
        } else {
            Err(value)
        }
    }

    /// Admit shared text without copying it, so the identity and every other
    /// holder of `text` keep one allocation.
    pub fn from_shared(text: Arc<str>) -> Result<Self, IdentityError> {
        Self::admit_borrowed(text, |text| text)
    }

    /// Borrow the identity string.
    #[must_use]
    #[inline]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn shared_text(&self) -> &Arc<str> {
        &self.0
    }

    /// Borrow the key portion of this identity (after `#`), or `""` if absent.
    #[must_use]
    pub fn key_str(&self) -> &str {
        self.0.split_once('#').map_or("", |(_, key)| key)
    }

    /// Copy the key whose grammar was admitted with this identity.
    #[must_use]
    pub fn key(&self) -> IdentityKey {
        IdentityKey(IdentityKeyRepr::from_str_copied(self.key_str()))
    }

    /// Replace the kind while retaining the admitted format, scope, and key.
    #[must_use]
    pub fn with_kind(&self, kind: &IdentityComponent) -> Self {
        let mut components = self.0.splitn(3, ':');
        let format = components.next().unwrap_or("");
        let scope = components.next().unwrap_or("");
        Self(joined(&[
            format,
            ":",
            scope,
            ":",
            kind.as_str(),
            "#",
            self.key_str(),
        ]))
    }

    /// Append an admitted tail to this identity's key.
    #[must_use]
    pub fn with_key_tail(self, tail: &IdentityKeyTail) -> Self {
        if tail.as_str().is_empty() {
            return self;
        }
        Self(joined(&[self.as_str(), tail.as_str()]))
    }
}

thread_local! {
    static COMPOSE_BUFFER: std::cell::RefCell<String> =
        const { std::cell::RefCell::new(String::new()) };
}

fn joined(parts: &[&str]) -> Arc<str> {
    COMPOSE_BUFFER.with_borrow_mut(|buffer| {
        buffer.clear();
        for part in parts {
            buffer.push_str(part);
        }
        Arc::from(buffer.as_str())
    })
}

thread_local! {
    static READ_TEXT: std::cell::RefCell<Option<std::collections::HashSet<Arc<str>>>> =
        const { std::cell::RefCell::new(None) };
}

fn read_text(text: &str) -> Arc<str> {
    READ_TEXT.with_borrow_mut(|texts| {
        let Some(texts) = texts else {
            return Arc::from(text);
        };
        if let Some(shared) = texts.get(text) {
            return Arc::clone(shared);
        }
        let shared: Arc<str> = Arc::from(text);
        texts.insert(Arc::clone(&shared));
        shared
    })
}

pub(crate) fn sharing_read_text<T>(read: impl FnOnce() -> T) -> T {
    struct Restore(Option<std::collections::HashSet<Arc<str>>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let outer = self.0.take();
            READ_TEXT.with_borrow_mut(|texts| *texts = outer);
        }
    }
    let _restore = Restore(READ_TEXT.replace(Some(std::collections::HashSet::new())));
    read()
}

impl From<&Identity> for Identity {
    fn from(value: &Identity) -> Self {
        value.clone()
    }
}

impl TryFrom<String> for Identity {
    type Error = IdentityError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl TryFrom<&str> for Identity {
    type Error = IdentityError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_from_str(value)
    }
}

impl AsRef<Identity> for Identity {
    fn as_ref(&self) -> &Identity {
        self
    }
}

impl Display for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

const fn decode_scalar(bytes: &[u8], index: usize) -> (u32, usize) {
    let first = bytes[index];
    if first < 0x80 {
        // endian-exception: reconstructed-scalar
        (u32::from_be_bytes([0, 0, 0, first]), 1)
    } else if first < 0xe0 {
        let Some(i1) = index.checked_add(1) else {
            return (0, 1);
        };
        (
            // endian-exception: reconstructed-scalar
            ((u32::from_be_bytes([0, 0, 0, first & 0x1f])) << 6)
                // endian-exception: reconstructed-scalar
                | (u32::from_be_bytes([0, 0, 0, bytes[i1] & 0x3f])),
            2,
        )
    } else if first < 0xf0 {
        let Some(i1) = index.checked_add(1) else {
            return (0, 1);
        };
        let Some(i2) = index.checked_add(2) else {
            return (0, 1);
        };
        (
            // endian-exception: reconstructed-scalar
            ((u32::from_be_bytes([0, 0, 0, first & 0x0f])) << 12)
                // endian-exception: reconstructed-scalar
                | ((u32::from_be_bytes([0, 0, 0, bytes[i1] & 0x3f])) << 6)
                // endian-exception: reconstructed-scalar
                | (u32::from_be_bytes([0, 0, 0, bytes[i2] & 0x3f])),
            3,
        )
    } else {
        let Some(i1) = index.checked_add(1) else {
            return (0, 1);
        };
        let Some(i2) = index.checked_add(2) else {
            return (0, 1);
        };
        let Some(i3) = index.checked_add(3) else {
            return (0, 1);
        };
        (
            // endian-exception: reconstructed-scalar
            ((u32::from_be_bytes([0, 0, 0, first & 0x07])) << 18)
                // endian-exception: reconstructed-scalar
                | ((u32::from_be_bytes([0, 0, 0, bytes[i1] & 0x3f])) << 12)
                // endian-exception: reconstructed-scalar
                | ((u32::from_be_bytes([0, 0, 0, bytes[i2] & 0x3f])) << 6)
                // endian-exception: reconstructed-scalar
                | (u32::from_be_bytes([0, 0, 0, bytes[i3] & 0x3f])),
            4,
        )
    }
}

const fn is_unicode_whitespace(codepoint: u32) -> bool {
    matches!(
        codepoint,
        0x0009..=0x000d
            | 0x0020
            | 0x0085
            | 0x00a0
            | 0x1680
            | 0x2000..=0x200a
            | 0x2028
            | 0x2029
            | 0x202f
            | 0x205f
            | 0x3000
    )
}

const fn contains_unicode_whitespace(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0_usize;
    while index < bytes.len() {
        let (codepoint, width) = decode_scalar(bytes, index);
        if is_unicode_whitespace(codepoint) {
            return true;
        }
        let Some(next) = index.checked_add(width) else {
            return false;
        };
        index = next;
    }
    false
}

const fn valid_text(value: &str, forbid_colon: bool) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || contains_unicode_whitespace(value) {
        return false;
    }
    let mut index = 0_usize;
    while index < bytes.len() {
        if bytes[index] == b'#' || (forbid_colon && bytes[index] == b':') {
            return false;
        }
        let Some(next) = index.checked_add(1) else {
            return false;
        };
        index = next;
    }
    true
}

const fn valid_component_text(value: &str) -> bool {
    valid_text(value, true)
}

const fn valid_key_text(value: &str) -> bool {
    valid_text(value, false)
}

fn admit_key_text(value: String, allow_empty: bool) -> Result<String, IdentityError> {
    if (allow_empty && value.is_empty()) || valid_key_text(&value) {
        Ok(value)
    } else {
        Err(IdentityError::InvalidKey { value })
    }
}

/// A static component whose grammar was admitted during const evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StaticIdentityComponent {
    value: &'static str,
}

impl StaticIdentityComponent {
    /// Admit a static component, returning `None` for invalid grammar.
    #[must_use]
    pub const fn new(value: &'static str) -> Option<Self> {
        if valid_component_text(value) {
            Some(Self { value })
        } else {
            None
        }
    }
}

/// A `<format>`, `<scope>` or `<kind>` component of an entity identity.
///
/// The component grammar is: at least one character, and no `:`, `#` or
/// Unicode whitespace. A value of this type exists only because that check
/// passed, so typed composition has no failure route.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IdentityComponent(std::borrow::Cow<'static, str>);

impl IdentityComponent {
    /// Admit component text and retain a useful error for the source route.
    pub fn try_new(value: impl Into<String>) -> Result<Self, IdentityError> {
        let value = value.into();
        if valid_component_text(&value) {
            Ok(Self(std::borrow::Cow::Owned(value)))
        } else {
            Err(IdentityError::InvalidComponent {
                label: "component",
                value,
            })
        }
    }

    /// Construct a component from a static proof.
    #[must_use]
    pub const fn from_static(proof: StaticIdentityComponent) -> Self {
        Self(std::borrow::Cow::Borrowed(proof.value))
    }

    /// This component, then `part`, with no separator.
    ///
    /// Both sides carry the component grammar, which no concatenation can
    /// break, so the result needs no second admission.
    #[must_use]
    pub fn then(self, part: impl Into<Self>) -> Self {
        let mut text = self.0.into_owned();
        text.push_str(part.into().as_str());
        Self(std::borrow::Cow::Owned(text))
    }

    /// The component text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

macro_rules! identity_component_from_number {
    ($($number:ty),* $(,)?) => {$(
        impl From<$number> for IdentityComponent {
            fn from(value: $number) -> Self {
                Self(std::borrow::Cow::Owned(value.to_string()))
            }
        }
    )*};
}

identity_component_from_number!(u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize);

impl From<&IdentityComponent> for IdentityComponent {
    fn from(value: &IdentityComponent) -> Self {
        value.clone()
    }
}

impl TryFrom<String> for IdentityComponent {
    type Error = IdentityError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl TryFrom<&str> for IdentityComponent {
    type Error = IdentityError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_new(value.to_owned())
    }
}

/// A static key whose grammar was admitted during const evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StaticIdentityKey {
    value: &'static str,
}

impl StaticIdentityKey {
    /// Admit a static key, returning `None` for invalid grammar.
    #[must_use]
    pub const fn new(value: &'static str) -> Option<Self> {
        if valid_key_text(value) {
            Some(Self { value })
        } else {
            None
        }
    }
}

const INLINE_KEY_CAP: usize = 22;

#[derive(Clone)]
enum IdentityKeyRepr {
    Borrowed(&'static str),
    Inline {
        bytes: [u8; INLINE_KEY_CAP],
        len: u8,
    },
    Owned(Box<str>),
}

impl IdentityKeyRepr {
    #[inline]
    fn from_str_copied(text: &str) -> Self {
        if text.len() <= INLINE_KEY_CAP {
            let mut bytes = [0_u8; INLINE_KEY_CAP];
            bytes[..text.len()].copy_from_slice(text.as_bytes());
            Self::Inline {
                bytes,
                len: u8::try_from(text.len()).unwrap_or(0),
            }
        } else {
            Self::Owned(Box::from(text))
        }
    }

    #[inline]
    fn from_string(text: String) -> Self {
        if text.len() <= INLINE_KEY_CAP {
            Self::from_str_copied(&text)
        } else {
            Self::Owned(text.into_boxed_str())
        }
    }

    #[inline]
    fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(text) => text,
            Self::Inline { bytes, len } => {
                std::str::from_utf8(&bytes[..usize::from(*len)]).unwrap_or("")
            }
            Self::Owned(text) => text,
        }
    }

    fn into_owned(self) -> String {
        match self {
            Self::Borrowed(text) => text.to_owned(),
            Self::Inline { bytes, len } => std::str::from_utf8(&bytes[..usize::from(len)])
                .unwrap_or("")
                .to_owned(),
            Self::Owned(text) => text.into_string(),
        }
    }
}

fn push_percent_byte<E>(byte: u8, push: &mut impl FnMut(char) -> Result<(), E>) -> Result<(), E> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    push('%')?;
    push(char::from(HEX[usize::from(byte >> 4)]))?;
    push(char::from(HEX[usize::from(byte & 0x0f)]))
}

fn push_percent_encoded<E>(
    value: &str,
    escapes: impl Fn(char) -> bool,
    push: &mut impl FnMut(char) -> Result<(), E>,
) -> Result<(), E> {
    for character in value.chars() {
        if escapes(character) {
            let mut bytes = [0; 4];
            for byte in character.encode_utf8(&mut bytes).as_bytes() {
                push_percent_byte(*byte, push)?;
            }
        } else {
            push(character)?;
        }
    }
    Ok(())
}

fn key_text_escapes(character: char) -> bool {
    matches!(character, '%' | '#') || character.is_whitespace()
}

fn append(text: &mut String) -> impl FnMut(char) -> Result<(), Infallible> + '_ {
    |character| {
        text.push(character);
        Ok(())
    }
}

/// The `<key>` component of an entity identity.
///
/// The key grammar is: at least one character, and no `#` or Unicode
/// whitespace. A `:` is part of the grammar because the key follows the `#`
/// that ends the namespace. A value of this type exists only because that
/// check passed.
#[derive(Clone)]
pub struct IdentityKey(IdentityKeyRepr);

const _: () = assert!(std::mem::size_of::<IdentityKey>() <= 24);

impl fmt::Debug for IdentityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("IdentityKey").field(&self.as_str()).finish()
    }
}

impl PartialEq for IdentityKey {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for IdentityKey {}

impl PartialOrd for IdentityKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for IdentityKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl std::hash::Hash for IdentityKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

rewrite_scalar!(IdentityKey);

macro_rules! opaque_ids {
    ($($type:ty),*) => {$(
        walks!([] $type, this, visit => {});
    )*};
}
opaque_ids!(IdentityKey);

impl crate::nodes::Named for Identity {
    fn text(&self) -> &str {
        self.as_str()
    }

    fn rename(&mut self, text: String) -> bool {
        Identity::new(text).map(|new| *self = new).is_ok()
    }
}

impl crate::nodes::Nodes for Identity {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        visit.identity(self);
    }

    fn look_fields<Looker: crate::nodes::Look>(&self, look: &mut Looker) {
        look.identity(self);
    }

    fn key(&self) -> Option<&str> {
        Some(self.as_str())
    }
}

walks!([] NativeId, this, visit => {
    let Self(identity) = this;
    identity.go(visit);
});

impl IdentityKey {
    fn from_u64_inline(value: u64) -> Self {
        Self::decimal_inline(false, value)
    }

    fn from_i64_inline(value: i64) -> Self {
        Self::decimal_inline(value < 0, value.unsigned_abs())
    }

    fn decimal_inline(negative: bool, mut magnitude: u64) -> Self {
        let mut buf = [0_u8; INLINE_KEY_CAP];
        let mut pos = INLINE_KEY_CAP;
        while let Some(next_pos) = pos.checked_sub(1) {
            pos = next_pos;
            let Some(rem) = magnitude.checked_rem(10) else {
                break;
            };
            let digit = u8::try_from(rem).unwrap_or(0);
            let Some(ch) = b'0'.checked_add(digit) else {
                break;
            };
            buf[pos] = ch;
            let Some(next_mag) = magnitude.checked_div(10) else {
                break;
            };
            magnitude = next_mag;
            if magnitude == 0 {
                break;
            }
        }
        if negative {
            if let Some(next_pos) = pos.checked_sub(1) {
                pos = next_pos;
                buf[pos] = b'-';
            }
        }
        let Some(len) = INLINE_KEY_CAP.checked_sub(pos) else {
            return Self(IdentityKeyRepr::Borrowed(""));
        };
        let mut bytes = [0_u8; INLINE_KEY_CAP];
        bytes[..len].copy_from_slice(&buf[pos..]);
        Self(IdentityKeyRepr::Inline {
            bytes,
            len: u8::try_from(len).unwrap_or(0),
        })
    }

    fn concat_with(self, sep: Option<u8>, right: &str) -> Self {
        let left = self.as_str();
        let total = left
            .len()
            .checked_add(usize::from(sep.is_some()))
            .and_then(|n| n.checked_add(right.len()));
        if let Some(total) = total.filter(|&n| n <= INLINE_KEY_CAP) {
            let mut bytes = [0_u8; INLINE_KEY_CAP];
            bytes[..left.len()].copy_from_slice(left.as_bytes());
            let mut pos = left.len();
            if let Some(byte) = sep {
                bytes[pos] = byte;
                if let Some(next_pos) = pos.checked_add(1) {
                    pos = next_pos;
                }
            }
            if let Some(end) = pos.checked_add(right.len()) {
                bytes[pos..end].copy_from_slice(right.as_bytes());
            }
            return Self(IdentityKeyRepr::Inline {
                bytes,
                len: u8::try_from(total).unwrap_or(0),
            });
        }
        let mut text = total.map_or_else(String::new, String::with_capacity);
        text.push_str(left);
        if let Some(byte) = sep {
            text.push(char::from(byte));
        }
        text.push_str(right);
        Self(IdentityKeyRepr::Owned(text.into_boxed_str()))
    }

    /// Encode one source component for use as an identity key.
    ///
    /// ASCII letters, digits, `.`, `_`, `-`, and `/` remain literal. Every other
    /// UTF-8 byte becomes `%HH` with uppercase hexadecimal digits. Empty input
    /// becomes `%EMPTY`; a literal percent sign is escaped, so that spelling
    /// cannot alias a nonempty source value.
    #[must_use]
    pub fn encode_segment(value: &str) -> Self {
        if value.is_empty() {
            return Self(IdentityKeyRepr::Borrowed("%EMPTY"));
        }
        let mut encoded = String::with_capacity(value.len());
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/') {
                encoded.push(char::from(byte));
            } else {
                let Ok(()) = push_percent_byte(byte, &mut append(&mut encoded));
            }
        }
        Self(IdentityKeyRepr::from_string(encoded))
    }

    /// Writes the spelling of [`encode_key_text`](Self::encode_key_text) for
    /// `value` to `out`.
    ///
    /// # Errors
    ///
    /// Returns the error of `out`.
    pub fn write_key_text(out: &mut impl fmt::Write, value: &str) -> fmt::Result {
        if value.is_empty() {
            return out.write_str("%EMPTY");
        }
        push_percent_encoded(value, key_text_escapes, &mut |character| {
            out.write_char(character)
        })
    }

    /// Encode arbitrary source text as key text, keeping every character the
    /// key grammar admits literal.
    ///
    /// `#` and every Unicode whitespace character become `%HH` per UTF-8 byte,
    /// `%` becomes `%25` so no encoded spelling aliases a literal one, and
    /// empty input becomes `%EMPTY`. Text that is already key text and carries
    /// no `%` keeps its spelling, so this encodes an id without renaming the
    /// ids that already have keys. Use [`encode_segment`](Self::encode_segment)
    /// instead for one component of a composed key, which must also escape the
    /// separators.
    #[must_use]
    pub fn encode_key_text(value: &str) -> Self {
        if value.is_empty() {
            return Self(IdentityKeyRepr::Borrowed("%EMPTY"));
        }
        let mut encoded = String::with_capacity(value.len());
        let Ok(()) = push_percent_encoded(value, key_text_escapes, &mut append(&mut encoded));
        Self(IdentityKeyRepr::from_string(encoded))
    }

    /// Copy this key with ASCII letters converted to lowercase.
    #[must_use]
    pub fn to_ascii_lowercase(&self) -> Self {
        Self(IdentityKeyRepr::from_string(
            self.as_str().to_ascii_lowercase(),
        ))
    }

    /// Consume this key into its text.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0.into_owned()
    }

    /// Construct an unsigned decimal key with a minimum zero-padded width.
    #[must_use]
    pub fn zero_padded(value: u64, width: usize) -> Self {
        Self(IdentityKeyRepr::from_string(format!("{value:0width$}")))
    }

    /// Construct a key from the two lowercase hexadecimal digits of a byte.
    #[must_use]
    pub fn hex_byte(value: u8) -> Self {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut bytes = [0_u8; INLINE_KEY_CAP];
        bytes[0] = DIGITS[usize::from(value >> 4)];
        bytes[1] = DIGITS[usize::from(value & 0x0f)];
        Self(IdentityKeyRepr::Inline { bytes, len: 2 })
    }

    /// Append two lowercase hexadecimal digits for each byte.
    #[must_use]
    pub fn with_hex_bytes(self, bytes: &[u8]) -> Self {
        let mut text = self.0.into_owned();
        push_lower_hex(&mut text, bytes);
        Self(IdentityKeyRepr::from_string(text))
    }

    /// Admit key text and retain the rejected value for the source route.
    pub fn try_new(value: impl Into<String>) -> Result<Self, IdentityError> {
        admit_key_text(value.into(), false).map(|value| Self(IdentityKeyRepr::from_string(value)))
    }

    /// Construct a key from a static proof.
    #[must_use]
    pub const fn from_static(proof: StaticIdentityKey) -> Self {
        Self(IdentityKeyRepr::Borrowed(proof.value))
    }

    /// The key text.
    #[must_use]
    #[inline]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl TryFrom<String> for IdentityKey {
    type Error = IdentityError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl TryFrom<&str> for IdentityKey {
    type Error = IdentityError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::try_new(value.to_owned())
    }
}

/// A static namespace whose three components were admitted during const evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StaticIdentityNamespace {
    format: &'static str,
    scope: &'static str,
    kind: &'static str,
}

impl StaticIdentityNamespace {
    /// Admit a static namespace whose format is a codec id, returning
    /// `None` for invalid grammar.
    #[must_use]
    pub const fn new(
        format: &'static str,
        scope: &'static str,
        kind: &'static str,
    ) -> Option<Self> {
        if cadmpeg_core::text::is_codec_id(format.as_bytes())
            && valid_component_text(scope)
            && valid_component_text(kind)
        {
            Some(Self {
                format,
                scope,
                kind,
            })
        } else {
            None
        }
    }
}

/// The stable registry format namespace of one codec, as a typed value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FormatId(cadmpeg_core::text::StaticCodecId);

impl FormatId {
    /// Builds the format id for a registry namespace word, which is a codec
    /// id (§2.2), returning `None` for any other text.
    #[must_use]
    pub const fn parse_static(namespace: &'static str) -> Option<Self> {
        match cadmpeg_core::text::StaticCodecId::new(namespace) {
            Some(id) => Some(Self(id)),
            None => None,
        }
    }

    /// The registry namespace word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0.as_str()
    }

    /// The namespace used to select native records for this format.
    #[must_use]
    pub const fn static_codec_id(self) -> cadmpeg_core::text::StaticCodecId {
        self.0
    }

    /// The registry namespace word as a codec id.
    #[must_use]
    pub const fn codec(self) -> cadmpeg_core::text::CodecId {
        cadmpeg_core::text::CodecId::from_static(self.0)
    }
}

impl std::fmt::Display for FormatId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(self.0.as_str())
    }
}

/// Build a checked [`FormatId`] from a constant.
///
/// ```compile_fail
/// let _ = cadmpeg_ir::format_id!("Step");
/// ```
#[macro_export]
macro_rules! format_id {
    ($id:expr) => {{
        const STATIC_FORMAT_ID: $crate::ids::FormatId =
            match $crate::ids::FormatId::parse_static($id) {
                Some(id) => id,
                None => panic!("a format id is a codec id"),
            };
        STATIC_FORMAT_ID
    }};
}

/// The three typed components before an identity's `#` key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IdentityNamespace {
    format: IdentityComponent,
    scope: IdentityComponent,
    kind: IdentityComponent,
}

impl IdentityNamespace {
    /// Admit a namespace assembled from runtime text whose format is a
    /// codec id.
    pub fn new(
        format: impl Into<String>,
        scope: impl Into<String>,
        kind: impl Into<String>,
    ) -> Result<Self, IdentityError> {
        let format = format.into();
        let scope = scope.into();
        let kind = kind.into();
        if !cadmpeg_core::text::is_codec_id(format.as_bytes()) {
            return Err(IdentityError::InvalidComponent {
                label: "format",
                value: format,
            });
        }
        let format_component = Self::component("format", format)?;
        let scope_component = Self::component("scope", scope)?;
        let kind_component = Self::component("kind", kind)?;
        Ok(Self {
            format: format_component,
            scope: scope_component,
            kind: kind_component,
        })
    }

    /// Construct a namespace from a static proof.
    #[must_use]
    pub const fn from_static(proof: StaticIdentityNamespace) -> Self {
        Self {
            format: IdentityComponent(std::borrow::Cow::Borrowed(proof.format)),
            scope: IdentityComponent(std::borrow::Cow::Borrowed(proof.scope)),
            kind: IdentityComponent(std::borrow::Cow::Borrowed(proof.kind)),
        }
    }

    /// Combine a codec's format id with two admitted runtime components.
    #[must_use]
    pub fn from_components(
        format: crate::ids::FormatId,
        scope: &IdentityComponent,
        kind: &IdentityComponent,
    ) -> Self {
        Self {
            format: IdentityComponent(std::borrow::Cow::Borrowed(format.as_str())),
            scope: scope.clone(),
            kind: kind.clone(),
        }
    }

    fn component(label: &'static str, value: String) -> Result<IdentityComponent, IdentityError> {
        if valid_component_text(&value) {
            Ok(IdentityComponent(std::borrow::Cow::Owned(value)))
        } else {
            Err(IdentityError::InvalidComponent { label, value })
        }
    }

    /// The format component.
    #[must_use]
    pub fn format(&self) -> &str {
        self.format.as_str()
    }

    /// The scope component.
    #[must_use]
    pub fn scope(&self) -> &str {
        self.scope.as_str()
    }

    /// The kind component.
    #[must_use]
    pub fn kind(&self) -> &str {
        self.kind.as_str()
    }
}

/// Build a checked namespace from three literal components.
///
/// ```compile_fail
/// # fn main() {
/// let _ = cadmpeg_ir::identity_namespace!("bad#format", "scope", "kind");
/// # }
/// ```
#[macro_export]
macro_rules! identity_namespace {
    ($format:literal, $scope:literal, $kind:literal $(,)?) => {{
        const STATIC_IDENTITY_NAMESPACE: $crate::ids::StaticIdentityNamespace =
            match $crate::ids::StaticIdentityNamespace::new($format, $scope, $kind) {
                Some(namespace) => namespace,
                None => panic!("identity namespace literal has invalid grammar"),
            };
        $crate::ids::IdentityNamespace::from_static(STATIC_IDENTITY_NAMESPACE)
    }};
}

/// Build a checked namespace component from one literal.
#[macro_export]
macro_rules! identity_component {
    ($value:literal) => {{
        const STATIC_IDENTITY_COMPONENT: $crate::ids::StaticIdentityComponent =
            match $crate::ids::StaticIdentityComponent::new($value) {
                Some(component) => component,
                None => panic!("identity component literal has invalid grammar"),
            };
        $crate::ids::IdentityComponent::from_static(STATIC_IDENTITY_COMPONENT)
    }};
}

/// Build a checked identity key from one literal.
#[macro_export]
macro_rules! identity_key {
    ($value:literal) => {{
        const STATIC_IDENTITY_KEY: $crate::ids::StaticIdentityKey =
            match $crate::ids::StaticIdentityKey::new($value) {
                Some(key) => key,
                None => panic!("identity key literal has invalid grammar"),
            };
        $crate::ids::IdentityKey::from_static(STATIC_IDENTITY_KEY)
    }};
}

/// A tail appended to an identity key.
///
/// A tail may be empty, and it holds no `#` and no whitespace. Appending one
/// to an [`IdentityKey`] therefore always yields an [`IdentityKey`], which is
/// how an optional scope suffix reaches a key without a second grammar check.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct IdentityKeyTail(String);

impl IdentityKeyTail {
    /// Admit text with no key separator or Unicode whitespace; empty text is valid.
    pub fn try_new(value: impl Into<String>) -> Result<Self, IdentityError> {
        admit_key_text(value.into(), true).map(Self)
    }

    /// Escape identity separators, the decode-set qualifier `@`, the escape
    /// byte, and Unicode whitespace in one source component.
    #[inline]
    #[must_use]
    pub fn percent_encode(value: &str) -> Self {
        if value
            .bytes()
            .all(|byte| byte > 0x20 && byte < 0x80 && !matches!(byte, b':' | b'#' | b'%' | b'@'))
        {
            return Self(value.to_owned());
        }
        Self::percent_encode_slow(value)
    }

    fn escapes(character: char) -> bool {
        matches!(character, ':' | '#' | '%' | '@') || character.is_whitespace()
    }

    #[cold]
    #[inline(never)]
    fn percent_encode_slow(value: &str) -> Self {
        let mut encoded = String::with_capacity(value.len());
        let Ok(()) = push_percent_encoded(value, Self::escapes, &mut append(&mut encoded));
        Self(encoded)
    }

    /// The tail that appends nothing.
    #[must_use]
    pub fn empty() -> Self {
        Self(String::new())
    }

    /// This tail, then `-`, then `part`.
    #[must_use]
    pub fn dash(mut self, part: impl Into<IdentityKey>) -> Self {
        self.0.push('-');
        self.0.push_str(part.into().as_str());
        self
    }

    /// This tail, then `part`, with no separator.
    #[must_use]
    pub fn then(mut self, part: impl Into<IdentityKey>) -> Self {
        self.0.push_str(part.into().as_str());
        self
    }

    /// The tail text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl IdentityKey {
    /// This key, then `-`, then `part`.
    #[must_use]
    pub fn dash(self, part: impl Into<IdentityKey>) -> Self {
        let part = part.into();
        self.concat_with(Some(b'-'), part.as_str())
    }

    /// This key, then `:`, then `part`.
    ///
    /// A `:` follows the `#` that ends the namespace, so it is part of the key
    /// grammar and never splits the identity.
    #[must_use]
    pub fn colon(self, part: impl Into<IdentityKey>) -> Self {
        let part = part.into();
        self.concat_with(Some(b':'), part.as_str())
    }

    /// This key, then `part`, with no separator.
    #[must_use]
    pub fn then(self, part: impl Into<IdentityKey>) -> Self {
        let part = part.into();
        self.concat_with(None, part.as_str())
    }

    /// This key, then `tail`.
    #[must_use]
    pub fn with_tail(self, tail: &IdentityKeyTail) -> Self {
        self.concat_with(None, tail.as_str())
    }

    /// Prepend admitted text, which may be empty, to this nonempty key.
    #[must_use]
    pub fn with_prefix(self, prefix: &IdentityKeyTail) -> Self {
        let prefix = prefix.as_str();
        let rest = self.as_str();
        let total = prefix.len().checked_add(rest.len());
        if let Some(total) = total.filter(|&n| n <= INLINE_KEY_CAP) {
            let mut bytes = [0_u8; INLINE_KEY_CAP];
            bytes[..prefix.len()].copy_from_slice(prefix.as_bytes());
            bytes[prefix.len()..total].copy_from_slice(rest.as_bytes());
            return Self(IdentityKeyRepr::Inline {
                bytes,
                len: u8::try_from(total).unwrap_or(0),
            });
        }
        let mut text = total.map_or_else(String::new, String::with_capacity);
        text.push_str(prefix);
        text.push_str(rest);
        Self(IdentityKeyRepr::Owned(text.into_boxed_str()))
    }
}

macro_rules! identity_key_from_unsigned {
    ($($number:ty),* $(,)?) => {$(
        impl From<$number> for IdentityKey {
            #[inline]
            fn from(value: $number) -> Self {
                Self::from_u64_inline(u64::from(value))
            }
        }

        impl From<&$number> for IdentityKey {
            #[inline]
            fn from(value: &$number) -> Self {
                Self::from_u64_inline(u64::from(*value))
            }
        }

        impl From<&&$number> for IdentityKey {
            #[inline]
            fn from(value: &&$number) -> Self {
                Self::from_u64_inline(u64::from(**value))
            }
        }
    )*};
}

macro_rules! identity_key_from_signed {
    ($($number:ty),* $(,)?) => {$(
        impl From<$number> for IdentityKey {
            #[inline]
            fn from(value: $number) -> Self {
                Self::from_i64_inline(i64::from(value))
            }
        }

        impl From<&$number> for IdentityKey {
            #[inline]
            fn from(value: &$number) -> Self {
                Self::from_i64_inline(i64::from(*value))
            }
        }

        impl From<&&$number> for IdentityKey {
            #[inline]
            fn from(value: &&$number) -> Self {
                Self::from_i64_inline(i64::from(**value))
            }
        }
    )*};
}

identity_key_from_unsigned!(u8, u16, u32, u64);
identity_key_from_signed!(i8, i16, i32, i64);

macro_rules! identity_key_from_narrowing {
    ($($number:ty => $target:ty, $inline:ident);* $(;)?) => {$(
        impl From<$number> for IdentityKey {
            #[inline]
            fn from(value: $number) -> Self {
                match <$target>::try_from(value) {
                    Ok(narrow) => Self::$inline(narrow),
                    Err(_) => Self(IdentityKeyRepr::from_string(value.to_string())),
                }
            }
        }

        impl From<&$number> for IdentityKey {
            #[inline]
            fn from(value: &$number) -> Self {
                Self::from(*value)
            }
        }

        impl From<&&$number> for IdentityKey {
            #[inline]
            fn from(value: &&$number) -> Self {
                Self::from(**value)
            }
        }
    )*};
}

identity_key_from_narrowing!(
    usize => u64, from_u64_inline;
    isize => i64, from_i64_inline;
);

macro_rules! identity_key_from_wide_number {
    ($($number:ty),* $(,)?) => {$(
        impl From<$number> for IdentityKey {
            fn from(value: $number) -> Self {
                Self(IdentityKeyRepr::from_string(value.to_string()))
            }
        }

        impl From<&$number> for IdentityKey {
            fn from(value: &$number) -> Self {
                Self(IdentityKeyRepr::from_string(value.to_string()))
            }
        }

        impl From<&&$number> for IdentityKey {
            fn from(value: &&$number) -> Self {
                Self(IdentityKeyRepr::from_string(value.to_string()))
            }
        }
    )*};
}

identity_key_from_wide_number!(u128, i128);

impl From<&IdentityKey> for IdentityKey {
    fn from(value: &IdentityKey) -> Self {
        value.clone()
    }
}

impl Display for IdentityKeyTail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Display for IdentityComponent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Display for IdentityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Identity {
    /// Compose an identity from an admitted namespace and key.
    ///
    /// Both arguments carry their own grammar, so this operation cannot
    /// refuse and cannot produce a malformed identity.
    #[must_use]
    #[inline]
    pub fn compose(namespace: &IdentityNamespace, key: impl Into<IdentityKey>) -> Self {
        let key = key.into();
        Self(joined(&composed_parts(namespace, &key)))
    }

    /// Compose an identity from a pre-validated [`AdmittedPrefix`] and a
    /// decimal `i64` key without re-running grammar validation per call.
    #[must_use]
    pub fn compose_admitted_i64(prefix: &AdmittedPrefix, index: i64) -> Self {
        let prefix_bytes = prefix.0.as_bytes();
        let mut digits = [0_u8; 20];
        let mut d_pos = digits.len();
        let neg = index < 0;
        let mut abs = index.unsigned_abs();
        while let Some(next_pos) = d_pos.checked_sub(1) {
            d_pos = next_pos;
            let Some(rem) = abs.checked_rem(10) else {
                break;
            };
            let rem = u8::try_from(rem).unwrap_or(0);
            let Some(ch) = b'0'.checked_add(rem) else {
                break;
            };
            digits[d_pos] = ch;
            let Some(next_abs) = abs.checked_div(10) else {
                break;
            };
            abs = next_abs;
            if abs == 0 {
                break;
            }
        }
        if neg {
            if let Some(next_pos) = d_pos.checked_sub(1) {
                d_pos = next_pos;
                digits[d_pos] = b'-';
            }
        }
        let digit_bytes = &digits[d_pos..];
        let total = prefix_bytes.len().checked_add(digit_bytes.len());
        if let Some(total) = total.filter(|&n| n <= 128) {
            let mut buf = [0_u8; 128];
            buf[..prefix_bytes.len()].copy_from_slice(prefix_bytes);
            buf[prefix_bytes.len()..total].copy_from_slice(digit_bytes);
            if let Ok(text) = std::str::from_utf8(&buf[..total]) {
                debug_assert!(is_valid_identity(text));
                return Self(Arc::from(text));
            }
        }
        let mut out = total.map_or_else(String::new, String::with_capacity);
        out.push_str(&prefix.0);
        if let Ok(digit_str) = std::str::from_utf8(digit_bytes) {
            out.push_str(digit_str);
        }
        debug_assert!(is_valid_identity(&out));
        Self(Arc::from(out))
    }
}

/// Pre-formatted `<format>:<scope>:<kind>#` prefix carrying the grammar proof
/// of [`IdentityNamespace`] for zero-revalidation identity composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmittedPrefix(String);

impl AdmittedPrefix {
    /// Format an admitted prefix from `namespace`.
    #[must_use]
    pub fn from_namespace(namespace: &IdentityNamespace) -> Self {
        Self(format!(
            "{}:{}:{}#",
            namespace.format(),
            namespace.scope(),
            namespace.kind()
        ))
    }

    /// Borrow the formatted `<format>:<scope>:<kind>#` text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn composed_parts<'a>(namespace: &'a IdentityNamespace, key: &'a IdentityKey) -> [&'a str; 7] {
    [
        namespace.format(),
        ":",
        namespace.scope(),
        ":",
        namespace.kind(),
        "#",
        key.as_str(),
    ]
}

pub(crate) fn composed_text(namespace: &IdentityNamespace, key: &IdentityKey) -> String {
    composed_parts(namespace, key).concat()
}

/// Failure to mint an entity identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityError {
    /// A colon-separated namespace component is empty or contains separators,
    /// or the format component is not a codec id.
    InvalidComponent {
        /// Component name (`format`, `scope`, or `kind`).
        label: &'static str,
        /// Rejected value.
        value: String,
    },
    /// The `#` key is empty or contains `#` / whitespace.
    InvalidKey {
        /// Rejected key.
        value: String,
    },
    /// Composed id failed [`is_valid_identity`].
    InvalidId {
        /// Rejected id.
        value: String,
    },
}

impl fmt::Display for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidComponent { label, value } => {
                write!(f, "identity {label} component is invalid: {value:?}")
            }
            Self::InvalidKey { value } => write!(f, "identity key is invalid: {value:?}"),
            Self::InvalidId { value } => write!(f, "identity is invalid: {value:?}"),
        }
    }
}

impl std::error::Error for IdentityError {}

impl From<IdentityError> for cadmpeg_core::CodecError {
    fn from(error: IdentityError) -> Self {
        Self::malformed(format_args!("{error}"))
    }
}

macro_rules! id_wrapper_common {
    ($name:ident) => {
        impl $name {
            /// Borrow the underlying id string.
            #[must_use]
            pub fn as_str(&self) -> &str {
                self.0.as_str()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.0.as_str())
            }
        }

        impl TryFrom<String> for $name {
            type Error = $crate::ids::IdentityError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::mint(value)
            }
        }
    };
}

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident => $kind:ident $(, $helper:ident)*) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize, cadmpeg_derive::StructuralOrd)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[serde(transparent)]
        pub struct $name($crate::ids::Identity);

        $crate::ids::id_wrapper_common!($name);

        impl $crate::nodes::Nodes for $name {
            fn fields<Visitor: $crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
                visit.identity(&mut self.0);
            }

            fn look_fields<Looker: $crate::nodes::Look>(&self, look: &mut Looker) {
                look.identity(&self.0);
            }

            fn key(&self) -> Option<&str> {
                Some(self.as_str())
            }
        }

        rewrite_identity_wrapper!($name, $kind);

        impl serde::Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: serde::Serializer,
            {
                serializer.serialize_str(self.0.as_str())
            }
        }

        impl $name {
            /// Mint an identity that matches `<format>:<scope>:<kind>#<key>`.
            pub fn mint(value: impl Into<String>) -> Result<Self, $crate::ids::IdentityError> {
                $crate::ids::Identity::new(value).map(Self::from)
            }

            /// Borrow the key portion of this identity (after `#`), or `""` if absent.
            #[must_use]
            pub fn key_str(&self) -> &str {
                self.0.key_str()
            }

            $($crate::ids::id_type!(@helper $helper);)*
        }

        impl AsRef<$crate::ids::Identity> for $name {
            fn as_ref(&self) -> &$crate::ids::Identity { &self.0 }
        }

        impl From<$name> for $crate::ids::Identity {
            fn from(value: $name) -> Self { value.0 }
        }

        impl From<&$name> for $crate::ids::Identity {
            fn from(value: &$name) -> Self { value.0.clone() }
        }

        impl From<$crate::ids::Identity> for $name {
            fn from(value: $crate::ids::Identity) -> Self { Self(value) }
        }

        impl TryFrom<&str> for $name {
            type Error = $crate::ids::IdentityError;

            fn try_from(value: &str) -> Result<Self, Self::Error> {
                $crate::ids::Identity::try_from(value).map(Self)
            }
        }
    };
    (@helper compose) => {
        /// Compose an identity from an admitted namespace and key.
        #[must_use]
        pub fn compose(
            namespace: &$crate::ids::IdentityNamespace,
            key: impl Into<$crate::ids::IdentityKey>,
        ) -> Self {
            Self($crate::ids::Identity::compose(namespace, key))
        }
    };
    (@helper key) => {
        /// Copy the admitted key.
        #[must_use]
        pub fn key(&self) -> $crate::ids::IdentityKey {
            self.0.key()
        }
    };
}

pub(crate) use id_type;
pub(crate) use id_wrapper_common;

macro_rules! local_id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
            cadmpeg_derive::StructuralOrd,
        )]
        #[serde(transparent)]
        pub struct $name(#[serde(deserialize_with = "crate::ids::deserialize_local_id")] String);

        $crate::ids::id_wrapper_common!($name);

        impl $crate::nodes::Nodes for $name {
            fn fields<Visitor: $crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
                visit.id(self.as_str());
            }

            fn look_fields<Looker: $crate::nodes::Look>(&self, look: &mut Looker) {
                look.id(self.as_str());
            }

            fn key(&self) -> Option<&str> {
                Some(self.as_str())
            }
        }

        rewrite_local_wrapper!($name);

        #[cfg(feature = "schema")]
        impl schemars::JsonSchema for $name {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                stringify!($name).into()
            }

            fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                let pattern = format!(
                    r"^[^{}]+(?![\s\S])",
                    cadmpeg_core::text::UNICODE_WHITESPACE_CLASS
                );
                schemars::json_schema!({"type": "string", "pattern": pattern})
            }
        }

        impl $name {
            /// Mint a non-empty identity that has no whitespace.
            pub fn mint(value: impl Into<String>) -> Result<Self, $crate::ids::IdentityError> {
                let value = value.into();
                if value.is_empty() || value.chars().any(char::is_whitespace) {
                    return Err($crate::ids::IdentityError::InvalidId { value });
                }
                Ok(Self(value))
            }

            /// Compose a local identity from an admitted namespace and key.
            #[must_use]
            pub fn compose(
                namespace: &$crate::ids::IdentityNamespace,
                key: impl Into<$crate::ids::IdentityKey>,
            ) -> Self {
                Self($crate::ids::composed_text(namespace, &key.into()))
            }
        }

        impl TryFrom<&str> for $name {
            type Error = $crate::ids::IdentityError;

            fn try_from(value: &str) -> Result<Self, Self::Error> {
                Self::mint(value)
            }
        }
    };
}

id_type!(
    /// Identifies a [`crate::topology::Body`].
    BodyId => Body, compose
);
id_type!(
    /// Identifies one feature-input topology state.
    FeatureInputTopologyId => Any, compose
);
id_type!(
    /// Identifies one feature-result topology state.
    FeatureResultTopologyId => Any, compose
);
local_id_type!(
    /// Identifies a body within one feature-input topology state.
    HistoricalBodyId
);
local_id_type!(
    /// Identifies a face within one feature-input topology state.
    HistoricalFaceId
);
local_id_type!(
    /// Identifies an edge within one feature-input topology state.
    HistoricalEdgeId
);
local_id_type!(
    /// Identifies a vertex within one feature-input topology state.
    HistoricalVertexId
);
id_type!(
    /// Identifies a [`crate::topology::Region`].
    RegionId => Region, compose
);
id_type!(
    /// Identifies a [`crate::topology::Shell`].
    ShellId => Shell, compose
);
id_type!(
    /// Identifies a [`crate::topology::Face`].
    FaceId => Face, compose, key
);
id_type!(
    /// Identifies a [`crate::topology::Loop`].
    LoopId => Loop, compose, key
);
id_type!(
    /// Identifies a [`crate::topology::Coedge`].
    CoedgeId => Coedge, compose, key
);
id_type!(
    /// Identifies a [`crate::topology::Edge`].
    EdgeId => Edge, compose, key
);
id_type!(
    /// Identifies a [`crate::topology::Vertex`].
    VertexId => Vertex, compose, key
);
id_type!(
    /// Identifies a [`crate::geometry::Surface`] carrier.
    SurfaceId => Surface, compose, key
);
id_type!(
    /// Identifies a [`crate::geometry::Curve`] carrier.
    CurveId => Curve, compose, key
);
id_type!(
    /// Identifies a [`crate::geometry::pcurve::Pcurve`] carrier.
    PcurveId => Pcurve, compose
);
id_type!(
    /// Identifies a [`crate::geometry::ProceduralSurface`] construction.
    ProceduralSurfaceId => ProceduralSurface, compose
);
id_type!(
    /// Identifies a [`crate::geometry::ProceduralCurve`] construction.
    ProceduralCurveId => ProceduralCurve, compose
);
id_type!(
    /// Identifies a [`crate::subd::SubdSurface`] carrier.
    SubdId => SubdSurface, compose, key
);
id_type!(
    /// Identifies a [`crate::topology::Point`] carrier (a vertex position).
    PointId => Point, compose, key
);
id_type!(
    /// Identifies a passthrough [`crate::native::unknown::UnknownRecord`].
    UnknownId => Native, compose
);

#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(transparent)]
#[doc = "Checked native provenance identity that rewrites independently of neutral arena references."]
pub struct NativeId(pub(crate) Identity);

impl NativeId {
    #[doc = "Admit a native identity with the document identity grammar."]
    pub fn mint(value: impl Into<String>) -> Result<Self, IdentityError> {
        Identity::new(value).map(Self)
    }

    #[doc = "Borrow the retained native identity."]
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl std::borrow::Borrow<str> for UnknownId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

id_type!(
    /// Identifies a decoded [`crate::appearance::Appearance`] asset.
    AppearanceId => Appearance, compose, key
);
id_type!(
    /// Identifies an [`crate::appearance::AppearanceBinding`] assignment.
    AppearanceBindingId => AppearanceBinding, compose
);
id_type!(
    /// Identifies a [`crate::physics::PhysicalMaterial`].
    PhysicalMaterialId => PhysicalMaterial, compose
);
id_type!(
    /// Identifies a [`crate::point_cloud::PointCloud`].
    PointCloudId => PointCloud, compose
);
id_type!(
    /// Identifies a [`crate::physics::MassProperties`] record.
    MassPropertiesId => MassProperties, compose
);
id_type!(
    /// Identifies a [`crate::declared_measures::DeclaredMeasure`] record.
    DeclaredMeasureId => DeclaredMeasure, compose
);

id_type!(
    /// Identifies a [`crate::views::SavedView`].
    SavedViewId => SavedView, compose
);
id_type!(
    /// Identifies a [`crate::physics::RigidBody`] record.
    RigidBodyId => RigidBody, compose
);
id_type!(
    /// Identifies a [`crate::physics::Collider`] record.
    ColliderId => Collider, compose
);
id_type!(
    /// Identifies a [`crate::physics::Articulation`] record.
    ArticulationId => Articulation, compose
);
id_type!(
    /// Identifies a [`crate::physics::PhysicsScene`].
    PhysicsSceneId => PhysicsScene, compose
);
id_type!(
    /// Identifies a [`crate::physics::solver::SolverSettings`] record.
    SolverSettingsId => SolverSettings, compose
);
id_type!(
    /// Identifies a linked [`crate::attributes::SourceAttribute`] record.
    AttributeId => SourceAttribute, compose
);
id_type!(
    /// Identifies a canonical [`crate::products::ProductDefinition`].
    ProductDefinitionId => ProductDefinition, compose
);
id_type!(
    /// Identifies a placed [`crate::products::Occurrence`].
    OccurrenceId => Occurrence, compose
);
id_type!(
    /// Identifies a document-level [`crate::pmi::PmiAnnotation`].
    PmiId => PmiAnnotation, compose
);
id_type!(
    /// Identifies a [`crate::presentation::PresentationLayer`].
    LayerId => PresentationLayer
);

id_type!(
    /// Stable tessellation identity.
    TessellationId => Tessellation, compose
);

id_type!(
    /// Stable identity of one neutral drawing record.
    DrawingId => Drawing, compose
);

#[cfg(test)]
mod tests;
