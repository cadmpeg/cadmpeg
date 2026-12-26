// SPDX-License-Identifier: Apache-2.0
//! Kernel header metadata shared by binary ASM, binary ACIS, and text streams.

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::{PositiveAngle, PositiveLength};
use cadmpeg_ir::units::Tolerances;

use crate::nurbs::reader::LEN_TO_MM;

/// The kernel family of a stream: the magic of a binary stream names it, and
/// the end line of a text stream does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KernelFamily {
    /// Spatial ACIS.
    Acis,
    /// Autodesk Shape Manager.
    Asm,
}

impl KernelFamily {
    /// The family as an identity or attribute token.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Acis => "acis",
            Self::Asm => "asm",
        }
    }

    /// The family as a message names it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Acis => "ACIS",
            Self::Asm => "ASM",
        }
    }

    /// The name of the record that ends a stream of the family.
    #[must_use]
    pub const fn end_record(self) -> &'static str {
        match self {
            Self::Acis => "End-of-ACIS-data",
            Self::Asm => "End-of-ASM-data",
        }
    }

    /// The family whose streams end with a record of `name`.
    #[must_use]
    pub fn of_end_record(name: &str) -> Option<Self> {
        [Self::Acis, Self::Asm]
            .into_iter()
            .find(|family| family.end_record() == name)
    }
}

/// Integer and reference payload width of a kernel stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefWidth {
    /// Four-byte signed integers and references.
    Four,
    /// Eight-byte signed integers and references.
    Eight,
}

impl RefWidth {
    /// Encoded payload size in bytes.
    #[must_use]
    pub const fn bytes(self) -> usize {
        match self {
            Self::Four => 4,
            Self::Eight => 8,
        }
    }
}

impl std::fmt::Display for RefWidth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.bytes().fmt(f)
    }
}

/// Binary kernel framing with its mandatory integer and reference width.
#[derive(Debug, Clone, PartialEq)]
pub struct BinaryHeader {
    /// Kernel family that the magic names.
    pub family: KernelFamily,
    /// Integer and reference width used by the binary record stream.
    pub width: RefWidth,
    /// Encoding-independent kernel metadata.
    pub metadata: KernelHeader,
}

impl BinaryHeader {
    /// Parse the header of a binary stream of either family. `None` when the
    /// bytes start with no binary kernel magic.
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        crate::asm_header::parse(bytes).or_else(|| crate::acis_header::parse(bytes))
    }

    /// Byte offset of the first record in `bytes`, the stream this header was
    /// parsed from. `None` when the three product strings and the three
    /// tolerance doubles do not frame.
    #[must_use]
    pub fn record_stream_start(&self, bytes: &[u8]) -> Option<usize> {
        let strings_at = match (self.family, self.width) {
            (KernelFamily::Acis, _) => crate::layout::acisheader_binaryfile4::LEN,
            (KernelFamily::Asm, RefWidth::Four) => crate::layout::asmheader_binaryfile4::LEN,
            (KernelFamily::Asm, RefWidth::Eight) => crate::layout::asmheader_binaryfile8::LEN,
        };
        let (strings, doubles, position) = scan_string_region(bytes, strings_at);
        if strings != 3 || doubles != 3 {
            return None;
        }
        Some(if self.metadata.has_extended_records() {
            crate::acis_header::skip_key(bytes, position)
        } else {
            position
        })
    }

    /// Byte offset of the construction history in `bytes`, the stream this
    /// header was parsed from. `None` when the header declares no history
    /// partition or the records before it do not lex.
    #[must_use]
    pub fn solved_record_limit(&self, bytes: &[u8]) -> Option<usize> {
        if !self.metadata.has_history_partition() {
            return None;
        }
        let start = self.record_stream_start(bytes)?;
        crate::sab::scan_history_boundary(bytes, start, self.width)
    }
}

/// The recognized metadata fields of an ASM or ACIS model stream.
#[derive(Debug, Clone, PartialEq)]
pub struct KernelHeader {
    /// ACIS save-format version, encoded as `100 * major + minor`.
    pub save_format_version: Option<u32>,
    /// Entity-count word.
    pub entity_count: Option<u64>,
    /// Kernel flags word.
    pub flags: Option<u64>,
    /// Product family string.
    pub product_family: Option<String>,
    /// Product version string.
    pub product_version: Option<String>,
    /// Save date string.
    pub save_date: Option<String>,
    /// Kernel scale metadata slot. Coordinate decoding does not apply it.
    pub scale: Option<f64>,
    /// Absolute distance tolerance `resabs`, normalized to centimetres.
    pub linear: Option<f64>,
    /// Normal tolerance `resnor`.
    pub angular: Option<f64>,
}

/// Diagnostics produced by validating a [`KernelHeader`]'s product metadata
/// and tolerance fields.
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderDiagnostics {
    /// Product metadata fields whose framed bytes could not be decoded as UTF-8.
    pub unreadable_fields: Vec<&'static str>,
    /// Tolerance fields (`"linear"` or `"angular"`) whose raw values do not
    /// yield a positive finite IR tolerance.
    pub invalid_tolerances: Vec<(&'static str, f64)>,
}

/// Flag bit selecting the optional construction-history partition.
pub const HISTORY_PARTITION_FLAG: u64 = 1;

/// Save formats whose ACIS binary stream stores the extended entity base,
/// interns its identifiers and ends its header with the optional key string.
pub const EXTENDED_ACIS_SAVE_FORMATS: std::ops::Range<u32> = 1100..10_000;

/// Flag bits 1 to 7, which hold the save format's revision number.
pub const FORMAT_REVISION_FLAGS: u64 = 0xfe;

impl KernelHeader {
    /// Product fields whose independently framed payload could not be decoded.
    pub fn unreadable_product_fields(&self) -> impl Iterator<Item = &'static str> + '_ {
        [
            ("product family", self.product_family.as_deref()),
            ("product version", self.product_version.as_deref()),
            ("save date", self.save_date.as_deref()),
        ]
        .into_iter()
        .filter_map(|(name, value)| value.is_none().then_some(name))
    }

    /// States the two tolerances of the header in `tolerances`, the linear one
    /// in millimetres. Returns the name and the stored value of each tolerance
    /// that is not positive and finite; it leaves its default in place.
    pub fn state_tolerances(&self, tolerances: &mut Tolerances) -> Vec<(&'static str, f64)> {
        let mut refused = Vec::new();
        if let Some(value) = self.linear {
            match PositiveLength::new(value * LEN_TO_MM) {
                Some(linear) => tolerances.linear = linear,
                None => refused.push(("linear", value)),
            }
        }
        if let Some(value) = self.angular {
            match PositiveAngle::new(value) {
                Some(angular) => tolerances.angular = angular,
                None => refused.push(("angular", value)),
            }
        }
        refused
    }

    /// Applies the header tolerances to `tolerances` (converting linear
    /// centimetres to millimetres) and returns all unreadable product metadata
    /// fields and invalid tolerance values.
    pub fn apply_to(&self, tolerances: &mut Tolerances) -> HeaderDiagnostics {
        let invalid_tolerances = self.state_tolerances(tolerances);
        let unreadable_fields = self.unreadable_product_fields().collect();
        HeaderDiagnostics {
            unreadable_fields,
            invalid_tolerances,
        }
    }

    /// Validates the header's product metadata and tolerances without mutating
    /// an IR tolerance record, for inspection and report passes.
    #[must_use]
    pub fn diagnostics(&self) -> HeaderDiagnostics {
        let mut tolerances = Tolerances::default();
        self.apply_to(&mut tolerances)
    }

    /// Major component of the encoded ACIS save-format version.
    pub fn save_format_major(&self) -> Option<u32> {
        self.save_format_version.map(|version| version / 100)
    }

    /// Minor component of the encoded ACIS save-format version.
    pub fn save_format_minor(&self) -> Option<u32> {
        self.save_format_version.map(|version| version % 100)
    }

    /// Whether the save format is one of [`EXTENDED_ACIS_SAVE_FORMATS`].
    pub fn has_extended_records(&self) -> bool {
        self.save_format_version
            .is_some_and(|version| EXTENDED_ACIS_SAVE_FORMATS.contains(&version))
    }

    /// Whether the stream header declares a construction-history partition.
    pub fn has_history_partition(&self) -> bool {
        self.flags
            .is_some_and(|flags| flags & HISTORY_PARTITION_FLAG != 0)
    }
}

pub(crate) struct HeaderRegion {
    pub(crate) strings: [Option<String>; 3],
    pub(crate) doubles: [Option<f64>; 3],
}

pub(crate) fn read_string_region(bytes: &[u8], start: usize) -> HeaderRegion {
    let mut cur = start;
    let mut strings = [None, None, None];
    for slot in &mut strings {
        match read_u8_string_span(bytes, cur) {
            Some((value, next)) => {
                if let Ok(value) = std::str::from_utf8(value) {
                    *slot = Some(value.to_owned());
                }
                cur = next;
            }
            None => break,
        }
    }
    let mut doubles = [None, None, None];
    for slot in &mut doubles {
        match read_tagged_f64(bytes, cur) {
            Some((value, next)) => {
                *slot = Some(value);
                cur = next;
            }
            None => break,
        }
    }
    HeaderRegion { strings, doubles }
}

pub(crate) fn scan_string_region(bytes: &[u8], start: usize) -> (usize, usize, usize) {
    let mut cur = start;
    let mut strings = 0;
    while strings < 3 {
        let Some((_, next)) = read_u8_string_span(bytes, cur) else {
            break;
        };
        strings += 1;
        cur = next;
    }
    let mut doubles = 0;
    while doubles < 3 {
        let Some((_, next)) = read_tagged_f64(bytes, cur) else {
            break;
        };
        doubles += 1;
        cur = next;
    }
    (strings, doubles, cur)
}

fn read_u8_string_span(bytes: &[u8], at: usize) -> Option<(&[u8], usize)> {
    if *bytes.get(at)? != 0x07 {
        return None;
    }
    let len = usize::from(*bytes.get(at + 1)?);
    let start = at + 2;
    let value = bytes.get(start..start + len)?;
    Some((value, start + len))
}

fn read_tagged_f64(bytes: &[u8], at: usize) -> Option<(f64, usize)> {
    if *bytes.get(at)? != 0x06 {
        return None;
    }
    let value = View::f64_le_at(bytes, at + 1)?;
    Some((value, at + 9))
}

#[cfg(test)]
mod tests {
    #[test]
    fn binary_product_encoding_does_not_control_framing_or_other_fields() {
        for (magic, header_len) in [
            (
                b"ASM BinaryFile4".as_slice(),
                crate::layout::asmheader_binaryfile4::LEN,
            ),
            (
                b"ASM BinaryFile8".as_slice(),
                crate::layout::asmheader_binaryfile8::LEN,
            ),
            (
                b"ACIS BinaryFile".as_slice(),
                crate::layout::acisheader_binaryfile4::LEN,
            ),
        ] {
            let mut original = magic.to_vec();
            original.resize(header_len, 0);
            let mut positions = Vec::new();
            for value in [b"Family".as_slice(), b"Version", b"Date"] {
                positions.push(original.len() + 2);
                original.extend_from_slice(&[7, u8::try_from(value.len()).unwrap()]);
                original.extend_from_slice(value);
            }
            for value in [10.0_f64, 0.125, 0.25] {
                original.push(6);
                original.extend_from_slice(&value.to_le_bytes());
            }
            let record_start = original.len();
            original.extend_from_slice(b"records");
            let start =
                |bytes: &[u8]| super::BinaryHeader::parse(bytes)?.record_stream_start(bytes);
            for (index, position) in positions.iter().enumerate() {
                let mut bytes = original.clone();
                bytes[*position] = 0xff;
                assert_eq!(start(&bytes), Some(record_start));
                let header = super::BinaryHeader::parse(&bytes).unwrap();
                assert_eq!(header.metadata.linear, Some(0.125));
                assert_eq!(header.metadata.angular, Some(0.25));
                assert_eq!(
                    header
                        .metadata
                        .unreadable_product_fields()
                        .collect::<Vec<_>>(),
                    [["product family"], ["product version"], ["save date"]][index]
                );
                assert_eq!(&bytes[record_start..], &original[record_start..]);
            }
            let mut truncated = original[..record_start].to_vec();
            truncated[positions[0] - 1] = u8::MAX;
            assert_eq!(
                start(&truncated),
                None,
                "untrusted byte boundaries stay fatal"
            );
        }
    }

    #[test]
    fn partial_binary_headers_retain_linear_tolerance_without_angular() {
        for (magic, header_len) in [
            (
                b"ASM BinaryFile4".as_slice(),
                crate::layout::asmheader_binaryfile4::LEN,
            ),
            (
                b"ASM BinaryFile8".as_slice(),
                crate::layout::asmheader_binaryfile8::LEN,
            ),
            (
                b"ACIS BinaryFile".as_slice(),
                crate::layout::acisheader_binaryfile4::LEN,
            ),
        ] {
            let mut bytes = magic.to_vec();
            bytes.resize(header_len, 0);
            bytes.extend_from_slice(&[7, 0, 7, 0, 7, 0]);
            for value in [1.0_f64, 0.125] {
                bytes.push(6);
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            let parse = super::BinaryHeader::parse;
            let header = parse(&bytes).expect("recognized partial header");
            assert_eq!(header.metadata.linear, Some(0.125));
            assert_eq!(header.metadata.angular, None);
            bytes.push(6);
            bytes.extend_from_slice(&0.25_f64.to_le_bytes());
            let header = parse(&bytes).expect("recognized complete header");
            assert_eq!(header.metadata.linear, Some(0.125));
            assert_eq!(header.metadata.angular, Some(0.25));
        }
    }

    #[test]
    fn the_key_of_an_extended_save_format_precedes_the_first_record() {
        let record = b"\x0d\x09body%\x01\x00\x00\x00\x11";
        let stream = |save_format: u32, key: &[u8]| {
            let mut bytes = b"ACIS BinaryFile".to_vec();
            bytes.extend_from_slice(&save_format.to_le_bytes());
            bytes.resize(crate::layout::acisheader_binaryfile4::LEN, 0);
            bytes.extend_from_slice(&[7, 0, 7, 0, 7, 0]);
            for value in [10.0_f64, 0.125, 0.25] {
                bytes.push(6);
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            let key_at = bytes.len();
            bytes.extend_from_slice(key);
            bytes.extend_from_slice(record);
            let start = super::BinaryHeader::parse(&bytes)
                .unwrap()
                .record_stream_start(&bytes);
            (start, key_at)
        };
        for key in [b"\x0a\x07\x03key".as_slice(), b"\x0b", b""] {
            let (start, key_at) = stream(3200, key);
            assert_eq!(start, Some(key_at + key.len()), "{key:?}");
        }
        let (start, key_at) = stream(21_800, b"\x0b");
        assert_eq!(start, Some(key_at));
    }

    #[test]
    fn apply_to_and_diagnostics_report_unreadable_fields_and_invalid_tolerances() {
        let header = super::KernelHeader {
            save_format_version: Some(3200),
            entity_count: Some(1),
            flags: Some(0),
            product_family: None,
            product_version: Some("v1".to_owned()),
            save_date: None,
            scale: Some(10.0),
            linear: Some(2.0e-5),
            angular: Some(-1.0),
        };
        let mut tolerances = cadmpeg_ir::units::Tolerances::default();
        let applied = header.apply_to(&mut tolerances);
        assert_eq!(tolerances.linear.get(), 2.0e-4);
        assert_eq!(
            tolerances.angular,
            cadmpeg_ir::units::Tolerances::default().angular
        );
        assert_eq!(
            applied.unreadable_fields,
            vec!["product family", "save date"]
        );
        assert_eq!(applied.invalid_tolerances, vec![("angular", -1.0)]);
        assert_eq!(header.diagnostics(), applied);
    }
}
