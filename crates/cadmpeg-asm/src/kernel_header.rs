// SPDX-License-Identifier: Apache-2.0
//! Kernel header metadata shared by binary ASM, binary ACIS, and text streams.

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::{PositiveAngle, PositiveLength};
use cadmpeg_ir::units::Tolerances;

use crate::units::tolerance_length;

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
        Self::BOTH
            .into_iter()
            .find(|family| family.end_record() == name)
    }

    /// The name of the record that opens a history partition of the family.
    #[must_use]
    pub const fn history_preamble(self) -> &'static str {
        match self {
            Self::Acis => "Begin-of-ACIS-History-Data",
            Self::Asm => "Begin-of-ASM-History-Data",
        }
    }

    /// The name of the record between the last state of a history and its
    /// snapshot.
    #[must_use]
    pub const fn history_section_end(self) -> &'static str {
        match self {
            Self::Acis => "End-of-ACIS-History-Section",
            Self::Asm => "End-of-ASM-History-Section",
        }
    }

    /// The family that writes a record of `name` before a snapshot.
    #[must_use]
    pub fn of_history_section_end(name: &str) -> Option<Self> {
        Self::BOTH
            .into_iter()
            .find(|family| family.history_section_end() == name)
    }

    /// Every family.
    pub const BOTH: [Self; 2] = [Self::Acis, Self::Asm];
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

/// Flag bit selecting the optional construction-history partition.
pub const HISTORY_PARTITION_FLAG: u64 = 1;

/// Save formats whose ACIS binary stream stores the extended entity base,
/// interns its identifiers and ends its header with the optional key string.
pub const EXTENDED_ACIS_SAVE_FORMATS: std::ops::Range<u32> = 1100..10_000;

/// Flag bits 1 to 7, which hold the save format's revision number.
pub const FORMAT_REVISION_FLAGS: u64 = 0xfe;

/// Tolerance for comparing a declared header scale against [`crate::units::LEN_TO_MM`].
const HEADER_SCALE_TOLERANCE: f64 = 1e-9;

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

    /// The absolute distance tolerance in millimetres, where the stored value
    /// is positive and finite.
    #[must_use]
    pub fn linear_tolerance(&self) -> Option<PositiveLength> {
        tolerance_length(self.linear?)
    }

    /// The normal tolerance, where the stored value is positive and finite.
    #[must_use]
    pub fn angular_tolerance(&self) -> Option<PositiveAngle> {
        PositiveAngle::new(self.angular?)
    }

    /// The name and the stored value of each stated tolerance that is not
    /// positive and finite.
    pub fn refused_tolerances(&self) -> impl Iterator<Item = (&'static str, f64)> {
        let linear = self.linear.filter(|_| self.linear_tolerance().is_none());
        let angular = self.angular.filter(|_| self.angular_tolerance().is_none());
        [("linear", linear), ("angular", angular)]
            .into_iter()
            .filter_map(|(name, value)| Some((name, value?)))
    }

    /// Returns the declared header scale when it is not within `1e-9` of
    /// [`crate::units::LEN_TO_MM`].
    #[must_use]
    pub fn unverified_scale(&self) -> Option<f64> {
        let scale = self.scale?;
        (!scale.is_finite() || (scale - crate::units::LEN_TO_MM).abs() > HEADER_SCALE_TOLERANCE)
            .then_some(scale)
    }

    /// States the two tolerances of the header in `tolerances`. One that the
    /// header does not state, or that is refused, keeps its default.
    pub fn state_tolerances(&self, tolerances: &mut Tolerances) {
        tolerances.linear = self.linear_tolerance().unwrap_or(tolerances.linear);
        tolerances.angular = self.angular_tolerance().unwrap_or(tolerances.angular);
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

pub(crate) struct HeaderRegion<'a> {
    pub(crate) strings: [Option<&'a [u8]>; 3],
    pub(crate) doubles: [Option<f64>; 3],
    pub(crate) end: usize,
}

impl HeaderRegion<'_> {
    /// The product strings that are UTF-8.
    pub(crate) fn text(&self) -> [Option<String>; 3] {
        self.strings
            .map(|value| Some(std::str::from_utf8(value?).ok()?.to_owned()))
    }
}

/// Walk the three tagged strings and the three tagged doubles from `start`.
pub(crate) fn read_string_region(bytes: &[u8], start: usize) -> HeaderRegion<'_> {
    let mut end = start;
    let strings = tagged_run(&mut end, |at| read_u8_string_span(bytes, at));
    let doubles = tagged_run(&mut end, |at| read_tagged_f64(bytes, at));
    HeaderRegion {
        strings,
        doubles,
        end,
    }
}

fn tagged_run<T>(at: &mut usize, read: impl Fn(usize) -> Option<(T, usize)>) -> [Option<T>; 3] {
    [(); 3].map(|()| {
        let (value, next) = read(*at)?;
        *at = next;
        Some(value)
    })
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
    fn a_refused_tolerance_keeps_its_default_beside_a_stated_one() {
        let default = cadmpeg_ir::units::Tolerances::default();
        for (linear, angular, refused) in [
            (Some(2.0e-5), Some(-1.0), vec![("angular", -1.0)]),
            (Some(0.0), Some(1.0e-3), vec![("linear", 0.0)]),
            (Some(f64::MAX), None, vec![("linear", f64::MAX)]),
            (None, None, vec![]),
        ] {
            let header = super::KernelHeader {
                save_format_version: None,
                entity_count: None,
                flags: None,
                product_family: None,
                product_version: None,
                save_date: None,
                scale: None,
                linear,
                angular,
            };
            let mut tolerances = default;
            header.state_tolerances(&mut tolerances);
            let stated = |name| refused.iter().all(|(held, _)| *held != name);
            let expected_linear = linear.filter(|_| stated("linear"));
            let expected_angular = angular.filter(|_| stated("angular"));
            assert_eq!(
                tolerances.linear.get(),
                expected_linear.map_or(default.linear.get(), |value| value * 10.0)
            );
            assert_eq!(
                tolerances.angular.get(),
                expected_angular.unwrap_or(default.angular.get())
            );
            assert_eq!(header.refused_tolerances().collect::<Vec<_>>(), refused);
        }
    }

    #[test]
    fn unverified_scale_accepts_centimetres_and_flags_other_or_non_finite_values() {
        let header = |scale| super::KernelHeader {
            save_format_version: None,
            entity_count: None,
            flags: None,
            product_family: None,
            product_version: None,
            save_date: None,
            scale,
            linear: None,
            angular: None,
        };
        assert_eq!(header(None).unverified_scale(), None);
        assert_eq!(header(Some(10.0)).unverified_scale(), None);
        assert_eq!(header(Some(10.0 + 5e-10)).unverified_scale(), None);
        assert_eq!(header(Some(1.0)).unverified_scale(), Some(1.0));
        assert_eq!(header(Some(25.4)).unverified_scale(), Some(25.4));
        assert_eq!(
            header(Some(f64::INFINITY)).unverified_scale(),
            Some(f64::INFINITY)
        );
        assert!(header(Some(f64::NAN))
            .unverified_scale()
            .is_some_and(f64::is_nan));
    }
}
