// SPDX-License-Identifier: Apache-2.0
//! Text checks and formatting shared by the codecs, and source text that
//! carries its own non-blank proof.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Returns the Unicode character for a Windows-1252 byte, or `None` for the
/// five bytes (`0x81`, `0x8d`, `0x8f`, `0x90`, `0x9d`) that the code page
/// leaves unassigned.
#[must_use]
pub fn windows_1252_defined(byte: u8) -> Option<char> {
    const HIGH: [Option<char>; 32] = [
        Some('€'),
        None,
        Some('‚'),
        Some('ƒ'),
        Some('„'),
        Some('…'),
        Some('†'),
        Some('‡'),
        Some('ˆ'),
        Some('‰'),
        Some('Š'),
        Some('‹'),
        Some('Œ'),
        None,
        Some('Ž'),
        None,
        None,
        Some('‘'),
        Some('’'),
        Some('“'),
        Some('”'),
        Some('•'),
        Some('–'),
        Some('—'),
        Some('˜'),
        Some('™'),
        Some('š'),
        Some('›'),
        Some('œ'),
        None,
        Some('ž'),
        Some('Ÿ'),
    ];
    byte.checked_sub(0x80)
        .and_then(|index| HIGH.get(usize::from(index)))
        .copied()
        .unwrap_or_else(|| Some(char::from(byte)))
}

/// The folder and the name of a stored file path. The name is what follows the
/// last slash or backslash, on each system, and the folder ends with it.
pub fn split_path(path: &str) -> (&str, &str) {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    path.split_at(path.len().abs_diff(name.len()))
}

/// The name of a stored file path, as [`split_path`] gives it.
pub fn file_name(path: &str) -> &str {
    split_path(path).1
}

/// Writes each item with `write_item`, with `separator` between items.
pub fn write_separated<I: IntoIterator>(
    formatter: &mut std::fmt::Formatter<'_>,
    items: I,
    separator: &str,
    mut write_item: impl FnMut(&mut std::fmt::Formatter<'_>, I::Item) -> std::fmt::Result,
) -> std::fmt::Result {
    for (index, item) in items.into_iter().enumerate() {
        if index != 0 {
            formatter.write_str(separator)?;
        }
        write_item(formatter, item)?;
    }
    Ok(())
}

/// The names of the records that one message covers. The message writes the
/// first of them and counts the rest, so a damaged file does not make it
/// longer. The names past the bound are not formatted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedCount {
    shown: usize,
    count: usize,
    named: Vec<String>,
}

impl NamedCount {
    /// No name yet, with the first `shown` names to be written.
    pub fn showing(shown: usize) -> Self {
        Self {
            shown,
            count: 0,
            named: Vec::new(),
        }
    }

    /// `names`, with the first eight written.
    pub fn of(names: impl IntoIterator<Item = impl std::fmt::Display>) -> Self {
        Self::default().with(names)
    }

    /// This list with `names` after its own.
    #[must_use]
    pub fn with(mut self, names: impl IntoIterator<Item = impl std::fmt::Display>) -> Self {
        for name in names {
            self.push(name);
        }
        self
    }

    /// Adds one name.
    pub fn push(&mut self, name: impl std::fmt::Display) {
        if let Some(next) = self.count.checked_add(1) {
            self.count = next;
        }
        if self.named.len() < self.shown {
            self.named.push(name.to_string());
        }
    }

    /// Moves the names of `other` after the names of this list.
    pub fn append(&mut self, other: &mut Self) {
        if let Some(next) = self.count.checked_add(std::mem::take(&mut other.count)) {
            self.count = next;
        }
        let room = self.shown.abs_diff(self.named.len().min(self.shown));
        self.named.extend(other.named.drain(..).take(room));
    }

    /// How many names there are, written or not.
    pub fn count(&self) -> usize {
        self.count
    }

    /// Whether there is no name.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The text of the list with `separator` between its parts.
    pub fn separated<'a>(&'a self, separator: &'a str) -> impl std::fmt::Display + 'a {
        struct Separated<'a>(&'a NamedCount, &'a str);
        impl std::fmt::Display for Separated<'_> {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let Self(list, separator) = self;
                write_separated(formatter, &list.named, separator, |formatter, name| {
                    formatter.write_str(name)
                })?;
                match list.count.abs_diff(list.named.len()) {
                    0 => Ok(()),
                    rest if list.named.is_empty() => write!(formatter, "{rest}"),
                    rest => write!(formatter, "{separator}and {rest} more"),
                }
            }
        }
        Separated(self, separator)
    }
}

impl Default for NamedCount {
    /// An empty list that writes its first eight names.
    fn default() -> Self {
        Self::showing(8)
    }
}

impl<S: std::fmt::Display> FromIterator<S> for NamedCount {
    fn from_iter<I: IntoIterator<Item = S>>(names: I) -> Self {
        Self::of(names)
    }
}

impl std::fmt::Display for NamedCount {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.separated(", ").fmt(formatter)
    }
}

/// Whether `value` is 32 hexadecimal digits in the 8-4-4-4-12 GUID form.
pub fn is_guid_hyphenated(value: &str) -> bool {
    is_guid_units(value.bytes().map(u16::from))
}

/// Whether `units`, the characters of a text as bytes or UTF-16 code units,
/// are a GUID in the form of [`is_guid_hyphenated`].
pub fn is_guid_units(units: impl IntoIterator<Item = u16>) -> bool {
    let mut units = units.into_iter();
    (0..36).all(|index| {
        units.next().is_some_and(|unit| {
            if matches!(index, 8 | 13 | 18 | 23) {
                unit == u16::from(b'-')
            } else {
                u8::try_from(unit).is_ok_and(|byte| byte.is_ascii_hexdigit())
            }
        })
    }) && units.next().is_none()
}

/// The 16 bytes that `text` writes in the 8-4-4-4-12 GUID form with digits of
/// either case, in the order of the text. [`guid_text`] writes them.
pub fn guid_bytes(text: &str) -> Option<[u8; 16]> {
    if !is_guid_hyphenated(text) {
        return None;
    }
    let mut digits = text.bytes().filter(|&byte| byte != b'-');
    let mut bytes = [0; 16];
    for byte in &mut bytes {
        *byte = hex_byte([digits.next()?, digits.next()?])?;
    }
    Some(bytes)
}

/// Whether `text` is one or more ASCII decimal digits and nothing else.
pub fn is_decimal_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The number of bytes of the unsigned decimal number that `text` starts
/// with: digits with at most one point among or beside them, and an exponent
/// where digits follow its letter and sign. `None` where `text` starts with
/// no digit, or point and digit.
pub fn number_length(text: &[u8]) -> Option<usize> {
    let digits = |from: usize| {
        let rest = text.get(from..).unwrap_or_default();
        from.checked_add(rest.iter().take_while(|byte| byte.is_ascii_digit()).count())
    };
    let whole = digits(0)?;
    let mut end = whole;
    if text.get(whole) == Some(&b'.') {
        end = digits(whole.checked_add(1)?)?;
    }
    if whole == 0 && end < 2 {
        return None;
    }
    if matches!(text.get(end), Some(b'e' | b'E')) {
        let after_e = end.checked_add(1)?;
        let signed = matches!(text.get(after_e), Some(b'+' | b'-'));
        let first = after_e.checked_add(usize::from(signed))?;
        let last = digits(first)?;
        if last > first {
            end = last;
        }
    }
    Some(end)
}

/// The number that `text` writes in ASCII decimal digits and nothing else, or
/// `None` where it does not fit `T`.
pub fn decimal_number<T: std::str::FromStr>(text: &str) -> Option<T> {
    is_decimal_digits(text).then(|| text.parse().ok()).flatten()
}

/// `text` with each `%XX` escape replaced by its byte, or `None` when an
/// escape is malformed or the result is not UTF-8.
pub fn percent_decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(text.len()).ok()?;
    for byte in percent_decoded_bytes(text) {
        bytes.push(byte?);
    }
    String::from_utf8(bytes).ok()
}

/// Whether [`percent_decoded`] of `text` is `decoded`, whichever characters
/// `text` escapes.
pub fn percent_decodes_to(text: &str, decoded: &str) -> bool {
    percent_decoded_bytes(text).eq(decoded.bytes().map(Some))
}

fn percent_decoded_bytes(text: &str) -> impl Iterator<Item = Option<u8>> + '_ {
    let mut rest = text.as_bytes();
    std::iter::from_fn(move || {
        let (&byte, tail) = rest.split_first()?;
        rest = tail;
        if byte != b'%' {
            return Some(Some(byte));
        }
        Some(tail.split_first_chunk().and_then(|(&[high, low], after)| {
            rest = after;
            hex_byte([high, low])
        }))
    })
}

/// Appends two lowercase hexadecimal digits for each byte.
pub fn push_lower_hex(text: &mut String, bytes: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
}

/// Two lowercase hexadecimal digits for each byte.
pub fn lower_hex(bytes: &[u8]) -> String {
    let mut text = bytes
        .len()
        .checked_mul(2)
        .map_or_else(String::new, String::with_capacity);
    push_lower_hex(&mut text, bytes);
    text
}

/// The `8-4-4-4-12` text of a GUID in lowercase digits, for bytes that are in
/// the order of the text.
pub fn guid_text(bytes: [u8; 16]) -> String {
    let mut text = String::with_capacity(36);
    for (index, byte) in bytes.into_iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        push_lower_hex(&mut text, &[byte]);
    }
    text
}

/// The 16 bytes of an identifier that is made from a name: the first half of
/// the SHA-256 of `parts`, one after the other.
pub fn digest_guid(parts: &[&[u8]]) -> [u8; 16] {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    let digest = hasher.finalize();
    let mut bytes = [0; 16];
    for (byte, stated) in bytes.iter_mut().zip(digest.iter()) {
        *byte = *stated;
    }
    bytes
}

/// `bytes` with each of the first three fields of a GUID reversed: from the
/// order of the text to the order in which Windows stores a GUID, with these
/// fields little-endian, or back.
#[must_use]
pub fn swap_guid_fields(mut bytes: [u8; 16]) -> [u8; 16] {
    bytes[..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    bytes
}

/// The text form of [`guid_text`] for a GUID that a file stores as Windows
/// keeps it, with its first three fields little-endian.
pub fn stored_guid_text(bytes: [u8; 16]) -> String {
    guid_text(swap_guid_fields(bytes))
}

/// Whether `byte` is a decimal digit or a lowercase hexadecimal letter.
pub const fn is_lower_hex_digit(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
}

/// The value of one hexadecimal digit of either case.
pub const fn hex_value(byte: u8) -> Option<u8> {
    let (first, value) = match byte {
        b'0'..=b'9' => (b'0', 0),
        b'a'..=b'f' => (b'a', 10),
        b'A'..=b'F' => (b'A', 10),
        _ => return None,
    };
    match byte.checked_sub(first) {
        Some(digit) => digit.checked_add(value),
        None => None,
    }
}

/// The byte that two hexadecimal digits of either case write, most
/// significant first.
pub const fn hex_byte([high, low]: [u8; 2]) -> Option<u8> {
    match (hex_value(high), hex_value(low)) {
        (Some(high), Some(low)) => Some((high << 4) | low),
        _ => None,
    }
}

/// The bytes that `digits` writes with two hexadecimal digits of either case
/// for each byte, or `None` when a digit is left over or is no digit.
pub fn hex_bytes(digits: &[u8]) -> Option<Vec<u8>> {
    let (pairs, rest) = digits.as_chunks();
    if !rest.is_empty() {
        return None;
    }
    pairs.iter().map(|&pair| hex_byte(pair)).collect()
}

/// The `N` bytes that exactly `2 * N` hexadecimal digits write.
pub const fn hex_array<const N: usize>(digits: &[u8]) -> Option<[u8; N]> {
    let (pairs, rest) = digits.as_chunks::<2>();
    if pairs.len() != N || !rest.is_empty() {
        return None;
    }
    let mut bytes = [0; N];
    let mut at = 0;
    while at < N {
        let Some(byte) = hex_byte(pairs[at]) else {
            return None;
        };
        bytes[at] = byte;
        let Some(next) = at.checked_add(1) else {
            return None;
        };
        at = next;
    }
    Some(bytes)
}

/// The number that `digits` writes in hexadecimal digits of either case and
/// nothing else, so with no sign, or `None` where it does not fit 64 bits.
pub fn hex_number(digits: &[u8]) -> Option<u64> {
    if digits.is_empty() {
        return None;
    }
    digits.iter().try_fold(0_u64, |number, &byte| {
        number
            .checked_mul(16)?
            .checked_add(u64::from(hex_value(byte)?))
    })
}

/// A character that is not whitespace.
///
/// The type exists so [`NonBlankString::prefixed`] is total: a prefix of this
/// type makes the built string hold at least one non-whitespace character
/// whatever the suffix renders to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NonWhitespaceChar(char);

impl NonWhitespaceChar {
    /// Admit an ASCII byte that is not whitespace.
    #[must_use]
    pub const fn from_ascii(byte: u8) -> Option<Self> {
        if byte.is_ascii() && !matches!(byte, b'\t'..=b'\r' | b' ') {
            // endian-exception: reconstructed-scalar
            match char::from_u32(u32::from_be_bytes([0, 0, 0, byte])) {
                Some(character) => Some(Self(character)),
                None => None,
            }
        } else {
            None
        }
    }

    /// The lowercase hexadecimal digit naming the low four bits of `nibble`.
    ///
    /// Every hexadecimal digit is non-whitespace, and the mask makes the four
    /// bits total over `u8`, so this constructor refuses nothing.
    #[must_use]
    pub fn hex_digit(nibble: u8) -> Self {
        const DIGITS: [char; 16] = [
            '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
        ];
        Self(DIGITS[usize::from(nibble & 0x0f)])
    }
}

impl std::fmt::Display for NonWhitespaceChar {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, formatter)
    }
}

/// A source string that holds at least one non-whitespace character.
///
/// A selection id, an external document identity and a native name are read
/// back and compared as text. A run of spaces names nothing, so it is refused
/// here rather than by each reader.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct NonBlankString(String);

/// Unicode `White_Space` characters matching `char::is_whitespace` (unlike ECMAScript `\s`).
#[cfg(feature = "schema")]
pub const UNICODE_WHITESPACE_CLASS: &str =
    r"\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000";

#[cfg(feature = "schema")]
impl JsonSchema for NonBlankString {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "NonBlankString".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let pattern = format!("[^{UNICODE_WHITESPACE_CLASS}]");
        schemars::json_schema!({
            "description": "A source string that holds at least one non-whitespace character.",
            "type": "string",
            "pattern": pattern
        })
    }
}

impl NonBlankString {
    /// Constructs a source string that is not blank.
    ///
    /// Absent when the value holds no non-whitespace character, the empty
    /// string included.
    pub fn new(value: impl Into<String>) -> Option<Self> {
        let value = value.into();
        value
            .chars()
            .any(|character| !character.is_whitespace())
            .then_some(Self(value))
    }

    /// Constructs a non-blank string from a leading character and a suffix.
    ///
    /// Total: the prefix is non-whitespace, so the result holds it whatever
    /// the suffix renders to.
    pub fn prefixed(prefix: NonWhitespaceChar, suffix: impl std::fmt::Display) -> Self {
        Self(format!("{prefix}{suffix}"))
    }

    /// Append text while retaining the admitted non-whitespace character.
    #[must_use]
    pub fn with_suffix(&self, suffix: &str) -> Self {
        let mut value = self.0.clone();
        value.push_str(suffix);
        Self(value)
    }

    /// `name` under the codec this string names, `<codec>:<name>`; `name`
    /// itself when it already carries that prefix.
    #[must_use]
    pub fn qualify(&self, name: &str) -> Self {
        match name
            .strip_prefix(self.as_str())
            .filter(|tail| tail.starts_with(':'))
        {
            Some(tail) => self.with_suffix(tail),
            None => self.with_suffix(&format!(":{name}")),
        }
    }

    /// Returns the source string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consumes the value and returns the source string.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

/// Builds a [`NonBlankString`] from a format literal whose first character is
/// literal, non-whitespace text.
///
/// The template is always a literal, so the leading byte is the initializer of
/// a `const` *item*: a template that starts with whitespace, with a non-ASCII
/// byte or with a `{` placeholder fails `cargo check` with E0080, not only a
/// codegen build. (An inline `const { … }` block is evaluated at codegen, so
/// `check` would pass a whitespace literal.) Formatted arguments follow that
/// literal prefix and cannot make the result blank.
///
/// ```compile_fail
/// let _ = cadmpeg_core::nonblank_literal!(" {}", "name");
/// ```
///
/// ```compile_fail
/// let _ = cadmpeg_core::nonblank_literal!("\x0b");
/// ```
#[macro_export]
macro_rules! nonblank_literal {
    ($template:literal $(, $argument:expr)* $(,)?) => {{
        const NONBLANK_LITERAL_LEADING: $crate::text::NonWhitespaceChar = {
            let bytes = $template.as_bytes();
            assert!(
                !bytes.is_empty() && bytes[0] != b'{',
                "a nonblank literal must start with literal ASCII text",
            );
            match $crate::text::NonWhitespaceChar::from_ascii(bytes[0]) {
                Some(character) => character,
                None => panic!("a nonblank literal starts with a non-whitespace ASCII character"),
            }
        };
        let rendered = format!($template $(, $argument)*);
        $crate::text::NonBlankString::prefixed(NONBLANK_LITERAL_LEADING, &rendered[1..])
    }};
}

/// Lookup by the plain string the key spells.
///
/// `Ord` and `Hash` are derived over the same `String`, so a map keyed by this
/// type answers `get`, `contains_key` and indexing with a `&str` and orders its
/// keys exactly as a `String` key would.
impl std::borrow::Borrow<str> for NonBlankString {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

/// A source property the reader could not key.
///
/// A blank key names nothing, so the entry it carries cannot be asked for. A
/// restated key names an entry that is already keyed, so the second value has
/// nowhere to go. Either way the value is still source content, so the reader
/// states the property it could not key instead of dropping it without a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamedEntryError {
    /// The key holds no non-whitespace character.
    Blank {
        /// The record the reader named as the owner of the property set.
        record: String,
    },
    /// The record states this key a second time.
    Restated {
        /// The record the reader named as the owner of the property set.
        record: String,
        /// The key the record states twice.
        key: NonBlankString,
    },
}

impl std::fmt::Display for NamedEntryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Blank { record } => {
                write!(formatter, "{record} states a property with a blank key")
            }
            Self::Restated { record, key } => write!(
                formatter,
                "{record} states the property {key} a second time"
            ),
        }
    }
}

impl std::error::Error for NamedEntryError {}

pub(crate) fn named_entries_reporting<V>(
    record: impl std::fmt::Display,
    entries: impl IntoIterator<Item = (String, V)>,
) -> (BTreeMap<NonBlankString, V>, Vec<NamedEntryError>) {
    let mut kept = BTreeMap::new();
    let mut refused = Vec::new();
    for (name, value) in entries {
        match NonBlankString::new(name) {
            Some(key) => match kept.entry(key) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(value);
                }
                std::collections::btree_map::Entry::Occupied(slot) => {
                    refused.push(NamedEntryError::Restated {
                        record: record.to_string(),
                        key: slot.key().clone(),
                    });
                }
            },
            None => refused.push(NamedEntryError::Blank {
                record: record.to_string(),
            }),
        }
    }
    (kept, refused)
}

/// Keys a map by the entry names, refusing a name that is blank or restated.
///
/// Codecs that read an open set of native names route the whole set through
/// here, so the rule is stated once instead of at each reader.
///
/// # Errors
///
/// Names the record that states the first key this function cannot key, and
/// for a restated key the key itself.
pub fn named_entries<V>(
    record: impl std::fmt::Display,
    entries: impl IntoIterator<Item = (String, V)>,
) -> Result<BTreeMap<NonBlankString, V>, NamedEntryError> {
    let (kept, refused) = named_entries_reporting(record, entries);
    match refused.into_iter().next() {
        Some(error) => Err(error),
        None => Ok(kept),
    }
}

/// Builds a [`NonBlankString`] from a `&'static str` constant.
///
/// [`nonblank_literal!`](crate::nonblank_literal) needs a literal template,
/// which a named constant is not. The proof is the same one: the leading byte
/// is read in the initializer of a `const` *item*, so a constant that is empty
/// or starts with whitespace or a non-ASCII byte fails `cargo check` with
/// E0080. Use it where the key is a pinned constant, so the spelling stays in
/// one place instead of being repeated as a literal beside the constant.
///
/// ```compile_fail
/// const BLANK: &str = "\x0b";
/// let _ = cadmpeg_core::nonblank_const!(BLANK);
/// ```
#[macro_export]
macro_rules! nonblank_const {
    ($constant:expr) => {{
        const NONBLANK_CONST_LEADING: $crate::text::NonWhitespaceChar = {
            let bytes = $constant.as_bytes();
            assert!(
                !bytes.is_empty(),
                "a nonblank constant must hold at least one character",
            );
            match $crate::text::NonWhitespaceChar::from_ascii(bytes[0]) {
                Some(character) => character,
                None => panic!("a nonblank literal starts with a non-whitespace ASCII character"),
            }
        };
        $crate::text::NonBlankString::prefixed(NONBLANK_CONST_LEADING, &$constant[1..])
    }};
}

/// Source text as a source-attribute value, reporting whether any control
/// character was removed.
#[must_use]
pub fn attribute_text_checked(text: &str) -> (Option<String>, bool) {
    let mut removed = false;
    let mut value = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_control() {
            removed = true;
        } else {
            value.push(character);
        }
    }
    (
        NonBlankString::new(value).map(NonBlankString::into_string),
        removed,
    )
}

/// Puts source text into the source attributes `attributes` as
/// [`attribute_text_checked`] admits it, and reports whether control characters
/// were left out. Text without a non-whitespace character adds no attribute.
#[must_use]
pub fn insert_attribute_text<K: Ord>(
    attributes: &mut BTreeMap<K, String>,
    key: K,
    text: &str,
) -> bool {
    let (value, removed) = attribute_text_checked(text);
    if let Some(value) = value {
        attributes.insert(key, value);
    }
    removed
}

impl PartialEq<str> for NonBlankString {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for NonBlankString {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

impl std::fmt::Display for NonBlankString {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for NonBlankString {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        crate::absent_key::deserialize_validated::<_, String, _>(
            deserializer,
            Self::new,
            "source identity must not be blank",
        )
    }
}

/// A codec id (§2.2): one or more lower-case ASCII letters and digits. The
/// set of codec ids is open. Build a compile-time id with
/// [`crate::codec_id!`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct CodecId(std::borrow::Cow<'static, str>);

/// Whether `text` is a codec id.
#[must_use]
pub const fn is_codec_id(text: &[u8]) -> bool {
    if text.is_empty() {
        return false;
    }
    let mut index = 0;
    while index < text.len() {
        if !matches!(text[index], b'a'..=b'z' | b'0'..=b'9') {
            return false;
        }
        match index.checked_add(1) {
            Some(next) => index = next,
            None => return false,
        }
    }
    true
}

/// A static codec id whose grammar was admitted during const evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StaticCodecId(&'static str);

impl StaticCodecId {
    /// Admit a static codec id, returning `None` for text of another form.
    #[must_use]
    pub const fn new(id: &'static str) -> Option<Self> {
        if is_codec_id(id.as_bytes()) {
            Some(Self(id))
        } else {
            None
        }
    }

    /// The codec id.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl CodecId {
    /// Construct a codec id from a static proof.
    #[must_use]
    pub const fn from_static(id: StaticCodecId) -> Self {
        Self(std::borrow::Cow::Borrowed(id.0))
    }

    /// The codec id `text` spells, or `None` for text of another form.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Option<Self> {
        let text = text.into();
        is_codec_id(text.as_bytes()).then_some(Self(std::borrow::Cow::Owned(text)))
    }

    pub(crate) fn admitted(text: &str) -> Self {
        Self(std::borrow::Cow::Owned(text.to_owned()))
    }

    /// The codec id.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for CodecId {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::new(text).ok_or("not a codec id: lower-case ASCII letters and digits")
    }
}

impl Serialize for CodecId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl std::fmt::Display for CodecId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Lookup by the plain string the id spells. `Ord` and `Hash` are derived
/// over the same text.
impl std::borrow::Borrow<str> for CodecId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl PartialEq<str> for CodecId {
    fn eq(&self, other: &str) -> bool {
        *self.0 == *other
    }
}

impl PartialEq<&str> for CodecId {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

impl PartialEq<CodecId> for str {
    fn eq(&self, other: &CodecId) -> bool {
        other == self
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for CodecId {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "CodecId".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A codec id: one or more lower-case ASCII letters and digits.",
            "type": "string",
            "pattern": "^[a-z0-9]+$"
        })
    }
}

/// Build a checked [`CodecId`] from a constant.
///
/// ```compile_fail
/// let _ = cadmpeg_core::codec_id!("Step");
/// ```
#[macro_export]
macro_rules! codec_id {
    ($id:expr) => {{
        const STATIC_CODEC_ID: $crate::text::StaticCodecId =
            match $crate::text::StaticCodecId::new($id) {
                Some(id) => id,
                None => panic!("a codec id is lower-case ASCII letters and digits"),
            };
        $crate::text::CodecId::from_static(STATIC_CODEC_ID)
    }};
}

/// A float width that [`push_shortest`] writes.
pub trait Shortest: Copy + std::fmt::Display + zmij::Float + Into<f64> {
    /// The magnitude below which `zmij` writes plain decimals and no integer
    /// halfway tie occurs.
    const PLAIN_BELOW: f64;
}

impl Shortest for f64 {
    const PLAIN_BELOW: f64 = 1e15;
}

impl Shortest for f32 {
    const PLAIN_BELOW: f64 = 8_388_608.0;
}

/// Appends the shortest plain decimal that reads back to `value`, as `Display`
/// writes it: no exponent and no `".0"`.
pub fn push_shortest<F: Shortest>(out: &mut String, value: F) {
    let magnitude = value.into().abs();
    if (1e-5..F::PLAIN_BELOW).contains(&magnitude) {
        let mut buffer = zmij::Buffer::new();
        let text = buffer.format_finite(value);
        let plain = text.strip_suffix(".0").unwrap_or(text);
        // `zmij` rounds a halfway tie to even and `Display` does not.
        if !maybe_halfway_tie(value.into(), plain) {
            out.push_str(plain);
            return;
        }
    }
    std::fmt::Write::write_fmt(out, format_args!("{value}")).unwrap_or(());
}

/// Whether `value` can be an exact decimal halfway value at the last digit of
/// `text`, where a formatter that rounds half to even and one that rounds half
/// away from zero disagree. Widening a finite `f32` via `f64::from` preserves
/// its exact lowest bit (and fixes subnormal `f32` exponents).
#[inline]
fn maybe_halfway_tie(value: f64, text: &str) -> bool {
    let bits = value.to_bits();
    let Some(exp) = i32::from(u16::try_from((bits >> 52) & 0x7ff).unwrap_or(0)).checked_sub(1023)
    else {
        return false;
    };
    let tz = i32::from(u8::try_from(bits.trailing_zeros()).unwrap_or(0));
    let Some(lowest_bit) = exp.checked_sub(52).and_then(|base| base.checked_add(tz)) else {
        return false;
    };
    ends_halfway(lowest_bit, text)
}

#[inline]
fn ends_halfway(lowest_bit: i32, text: &str) -> bool {
    let bytes = text.as_bytes();
    let Some(&last) = bytes.last() else {
        return false;
    };
    if (last & 1) != 0 {
        return false;
    }
    let Some(dot) = bytes.iter().position(|&b| b == b'.') else {
        return false;
    };
    let Some(frac_len) = bytes.len().checked_sub(dot).and_then(|n| n.checked_sub(1)) else {
        return false;
    };
    let Ok(frac) = i32::try_from(frac_len) else {
        return false;
    };
    lowest_bit.checked_add(frac).is_some_and(|sum| sum == -1)
}

#[cfg(test)]
mod tests {

    use super::{
        attribute_text_checked, guid_bytes, guid_text, is_guid_hyphenated, named_entries,
        named_entries_reporting, number_length, percent_decoded, percent_decodes_to,
        stored_guid_text, windows_1252_defined, NamedCount, NamedEntryError, NonBlankString,
        NonWhitespaceChar,
    };

    #[test]
    fn a_named_count_writes_the_first_names_and_counts_the_rest() {
        let list = NamedCount::of(0..8);
        assert_eq!(list.to_string(), "0, 1, 2, 3, 4, 5, 6, 7");
        let list = list.with(["a", "b"]);
        assert_eq!(list.count(), 10);
        assert_eq!(list.to_string(), "0, 1, 2, 3, 4, 5, 6, 7, and 2 more");
        let list = NamedCount::showing(1).with(["a", "b"]);
        assert_eq!(list.separated("; ").to_string(), "a; and 1 more");
        let (mut all, mut more) = (NamedCount::of(0..7), NamedCount::of(7..10));
        all.append(&mut more);
        assert_eq!(all.to_string(), "0, 1, 2, 3, 4, 5, 6, 7, and 2 more");
        assert!(more.is_empty());
        assert_eq!(NamedCount::showing(0).with(["a", "b"]).to_string(), "2");
        assert!(NamedCount::default().is_empty());
        assert_eq!(NamedCount::default().to_string(), "");
    }

    #[test]
    fn a_number_ends_before_an_exponent_without_digits() {
        for (text, number) in [
            ("12", "12"),
            ("12mm", "12"),
            ("1.5*a", "1.5"),
            (".5", ".5"),
            ("5.", "5."),
            ("5.e2", "5.e2"),
            ("1.2.3", "1.2"),
            ("1e5", "1e5"),
            ("1E-5+2", "1E-5"),
            ("1e", "1"),
            ("1e+", "1"),
            ("1em", "1"),
        ] {
            let length = number_length(text.as_bytes()).unwrap();
            assert_eq!(&text[..length], number);
            assert!(number.parse::<f64>().is_ok());
        }
        for text in ["", ".", ".e5", "e5", "-1", "a1"] {
            assert_eq!(number_length(text.as_bytes()), None, "{text}");
        }
    }

    #[test]
    fn a_guid_reads_its_first_three_fields_as_little_endian_only_when_stored() {
        // The summary-information format identifier of [MS-OLEPS] 2.25.1.
        const STORED: [u8; 16] = [
            0xe0, 0x85, 0x9f, 0xf2, 0xf9, 0x4f, 0x68, 0x10, 0xab, 0x91, 0x08, 0x00, 0x2b, 0x27,
            0xb3, 0xd9,
        ];
        assert_eq!(
            stored_guid_text(STORED),
            "f29f85e0-4ff9-1068-ab91-08002b27b3d9"
        );
        assert_eq!(guid_text(STORED), "e0859ff2-f94f-6810-ab91-08002b27b3d9");
        assert!(is_guid_hyphenated(&guid_text([0; 16])));
    }

    #[test]
    fn a_guid_reads_from_its_hyphenated_text_only() {
        let bytes = std::array::from_fn(|index| 0xa0 + u8::try_from(index).unwrap());
        let text = guid_text(bytes);
        assert_eq!(guid_bytes(&text), Some(bytes));
        assert_eq!(guid_bytes(&text.to_uppercase()), Some(bytes));
        for other in [
            text.replace('-', ""),
            format!("{{{text}}}"),
            format!("{text}0"),
            text.replacen("a0a1", "+0a1", 1),
            text.replacen("a0a1a2a3-a4a5", "a0a1a2a-3a4a5", 1),
        ] {
            assert_eq!(guid_bytes(&other), None, "{other}");
        }
    }

    #[test]
    fn attribute_text_drops_control_characters_and_keeps_the_rest() {
        assert_eq!(
            attribute_text_checked("a\u{0}b\nc\u{7f}d\u{9b}e")
                .0
                .as_deref(),
            Some("abcde")
        );
        assert_eq!(
            attribute_text_checked("\u{e9}\u{e9}\u{e9}").0.as_deref(),
            Some("\u{e9}\u{e9}\u{e9}")
        );
        let long = "x".repeat(5000);
        assert_eq!(
            attribute_text_checked(&long).0.as_deref(),
            Some(long.as_str())
        );
        assert_eq!(attribute_text_checked(" ab ").0.as_deref(), Some(" ab "));
        assert_eq!(attribute_text_checked("").0, None);
        assert_eq!(attribute_text_checked(" \t\r\n").0, None);
    }

    #[test]
    fn prefixes_preserve_nonblank_strings_and_wire_values() {
        const HASH: NonWhitespaceChar = match NonWhitespaceChar::from_ascii(b'#') {
            Some(character) => character,
            None => panic!("the literal is an ASCII non-whitespace character"),
        };
        const PINNED: &str = "pinned";
        for (prefix, suffix, expected) in [
            (HASH, "42", "#42"),
            (NonWhitespaceChar::hex_digit(0x0a), "", "a"),
            (NonWhitespaceChar::hex_digit(0xf0), "", "0"),
        ] {
            let value = NonBlankString::prefixed(prefix, suffix);
            assert_eq!(value.as_str(), expected);
            assert_eq!(
                crate::serde_erase::json::to_value(&value).unwrap(),
                expected
            );
        }
        assert_eq!(crate::nonblank_literal!("#{}", 42).as_str(), "#42");
        assert_eq!(crate::nonblank_const!(PINNED).as_str(), "pinned");
    }

    #[test]
    fn every_admitted_prefix_produces_text_accepted_by_the_public_reader() {
        for byte in u8::MIN..=u8::MAX {
            let Some(prefix) = NonWhitespaceChar::from_ascii(byte) else {
                continue;
            };
            let value = NonBlankString::prefixed(prefix, "\t\n\u{85}\u{3000}");
            assert!(NonBlankString::new(value.as_str()).is_some(), "byte {byte}");
            let wire = serde_json::to_string(&value).unwrap();
            assert_eq!(
                serde_json::from_str::<NonBlankString>(&wire).unwrap(),
                value
            );
        }
        assert!(NonWhitespaceChar::from_ascii(0x0b).is_none());
    }

    #[test]
    fn a_source_string_of_whitespace_alone_is_blank() {
        assert!(NonBlankString::new("   ").is_none());
        assert!(NonBlankString::new("").is_none());
        assert!(NonBlankString::new("\t\n").is_none());
        assert_eq!(
            NonBlankString::new(" a ").map(|value| value.as_str().to_owned()),
            Some(" a ".to_owned())
        );
    }

    #[test]
    fn a_blank_key_is_named_and_the_other_properties_survive() {
        let entries = [
            ("width".to_owned(), "10"),
            ("   ".to_owned(), "dropped"),
            ("depth".to_owned(), "4"),
        ];

        let (kept, refused) = named_entries_reporting("feature 7", entries.clone());
        assert_eq!(refused.len(), 1);
        assert!(
            matches!(&refused[0], super::NamedEntryError::Blank { record } if record == "feature 7")
        );
        assert_eq!(
            refused[0].to_string(),
            "feature 7 states a property with a blank key"
        );
        assert_eq!(
            kept.keys().map(NonBlankString::as_str).collect::<Vec<_>>(),
            ["depth", "width"]
        );

        let error = named_entries("feature 7", entries).unwrap_err();
        assert_eq!(error, refused[0]);
    }

    #[test]
    fn a_restated_key_is_named_and_its_second_value_is_not_kept() {
        let entries = [
            ("k".to_owned(), "first"),
            ("k".to_owned(), "second"),
            ("depth".to_owned(), "4"),
        ];

        let (kept, refused) = named_entries_reporting("feature 7", entries.clone());
        assert_eq!(kept.len(), 2);
        assert_eq!(kept.get("k"), Some(&"first"));
        assert_eq!(refused.len(), 1);
        assert_eq!(
            refused[0],
            NamedEntryError::Restated {
                record: "feature 7".to_owned(),
                key: NonBlankString::new("k").unwrap(),
            }
        );
        assert_eq!(
            refused[0].to_string(),
            "feature 7 states the property k a second time"
        );

        let error = named_entries("feature 7", entries).unwrap_err();
        assert_eq!(error, refused[0]);
    }

    #[test]
    fn percent_escapes_are_two_hexadecimal_digits() {
        assert_eq!(percent_decoded("a%20b%2Fc").as_deref(), Some("a b/c"));
        assert_eq!(percent_decoded("%c3%A9").as_deref(), Some("\u{e9}"));
        assert!(percent_decodes_to("a%20b%2Fc", "a b/c"));
        assert!(!percent_decodes_to("a%20b", "a%20b"));
        assert!(!percent_decodes_to("a%20b", "a b/c"));
        for malformed in ["%+f", "a%+5b", "%2", "%", "%g0", "%ff"] {
            assert_eq!(percent_decoded(malformed), None, "{malformed}");
            assert!(!percent_decodes_to(malformed, malformed), "{malformed}");
        }
    }

    #[test]
    fn windows_1252_maps_assigned_high_bytes_and_leaves_five_unassigned() {
        assert_eq!(windows_1252_defined(b'A'), Some('A'));
        assert_eq!(windows_1252_defined(0x80), Some('€'));
        assert_eq!(windows_1252_defined(0x9f), Some('Ÿ'));
        assert_eq!(windows_1252_defined(0xa0), Some('\u{00a0}'));
        for byte in [0x81, 0x8d, 0x8f, 0x90, 0x9d] {
            assert_eq!(windows_1252_defined(byte), None, "{byte:#x}");
        }
    }
}
