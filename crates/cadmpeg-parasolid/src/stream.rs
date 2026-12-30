// SPDX-License-Identifier: Apache-2.0
//! Parasolid transmit-header readings.
//!
//! Every reading reads the one neutral-binary prologue of `parasolid.md` §1.
//! [`TransmitForm::Transmit`] reads it whole; the other two readings admit
//! less of it, to locate or classify a stream. [`read`] exposes one struct:
//!
//! - [`TransmitForm::Transmit`]: the `records` reader. A `PS` signature at
//!   offset 0, a `u32` description length, a `u32` schema length with an exact
//!   token, an optional `u16` maximum in the embedded form, and the `u32`
//!   user-field word.
//! - [`TransmitForm::Windowed`]: a `PS\0\0` signature in the first 64 bytes,
//!   the low `u16` of the description length, and the schema token that its
//!   low length byte prefixes within 64 bytes. It frames no maximum and no
//!   user-field word.
//! - [`TransmitForm::Signature`]: `PS\0\0` at offset 0, a `u32` description
//!   length, and a `SCH_` scan in the first 512 bytes. It admits a payload
//!   whose description or schema does not frame.
//!
//! Description bytes come back as stored. Each host keeps its own text policy,
//! and [`description_kind`] classifies the bytes without one.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use crate::SchemaToken;

/// One Parasolid transmit header read from a stream prologue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransmitHeader<'a> {
    /// Description bytes as stored.
    pub description: &'a [u8],
    /// Schema token, when the form declares or contains one.
    pub schema: Option<SchemaToken<'a>>,
    /// Exclusive byte end of the schema token in the stream.
    pub schema_end: usize,
    body_offset: usize,
    pub(crate) embedded: bool,
    pub(crate) maximum: Option<u16>,
    pub(crate) user_fields: Option<u32>,
}

impl TransmitHeader<'_> {
    #[must_use]
    pub(crate) const fn body_offset(self) -> usize {
        self.body_offset
    }
}

/// One reading of the transmit-header prologue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransmitForm {
    /// The whole prologue: signature at offset 0, `u32` lengths.
    Transmit,
    /// Signature in the first 64 bytes, the low `u16` of the description
    /// length, and the token its low length byte prefixes.
    Windowed,
    /// `PS\0\0` at offset 0, `u32` description length, `SCH_` scan in the
    /// first 512 bytes.
    Signature,
}

/// Read one transmit header from `stream` with the reading `form`.
#[must_use]
pub fn read(stream: &[u8], form: TransmitForm) -> Option<TransmitHeader<'_>> {
    match form {
        TransmitForm::Transmit => read_transmit(stream),
        TransmitForm::Windowed => read_windowed(stream),
        TransmitForm::Signature => read_signature(stream),
    }
}

pub(crate) fn read_transmit_schema(stream: &[u8]) -> Option<(&[u8], SchemaToken<'_>, usize, bool)> {
    stream.starts_with(b"PS").then_some(())?;
    let description_length = usize::try_from(View::u32_be_at(stream, 2)?).ok()?;
    let description_start = 6usize;
    let description_end = description_start.checked_add(description_length)?;
    let description = stream.get(description_start..description_end)?;
    let schema_length = usize::try_from(View::u32_be_at(stream, description_end)?).ok()?;
    let schema_start = description_end.checked_add(4)?;
    let schema_end = schema_start.checked_add(schema_length)?;
    let schema_bytes = stream.get(schema_start..schema_end)?;
    let token = crate::find_schema_token(schema_bytes)?;
    (token.value().as_bytes() == schema_bytes).then_some(())?;
    let embedded = match token.value().split('_').count() {
        3 => false,
        4 => true,
        _ => return None,
    };
    Some((description, token, schema_end, embedded))
}

fn read_transmit(stream: &[u8]) -> Option<TransmitHeader<'_>> {
    let (description, token, schema_end, embedded) = read_transmit_schema(stream)?;
    let mut at = schema_end;
    let mut maximum = None;
    if embedded {
        maximum = Some(View::u16_be_at(stream, at)?);
        at = at.checked_add(2)?;
    }
    let user_fields = Some(View::u32_be_at(stream, at)?);
    let body_offset = at.checked_add(4)?;
    Some(TransmitHeader {
        description,
        schema: Some(token),
        schema_end,
        body_offset,
        embedded,
        maximum,
        user_fields,
    })
}

fn read_windowed(stream: &[u8]) -> Option<TransmitHeader<'_>> {
    let window = stream.get(..stream.len().min(64))?;
    let signature = cadmpeg_core::bytes::find(window, b"PS\0\0")?;
    let description_length_at = signature.checked_add(4)?;
    let description_length = usize::from(View::u16_be_at(stream, description_length_at)?);
    let description_start = description_length_at.checked_add(2)?;
    let description_end = description_start.checked_add(description_length)?;
    let description = stream.get(description_start..description_end)?;
    let token_window_end = description_end.checked_add(64)?.min(stream.len());
    let token = crate::find_u8_length_prefixed_schema_token(
        stream.get(description_end..token_window_end)?,
    )?;
    let schema_end = description_end.checked_add(token.end())?;
    Some(TransmitHeader {
        description,
        schema: Some(token),
        schema_end,
        body_offset: schema_end,
        embedded: token.value().split('_').count() == 4,
        maximum: None,
        user_fields: None,
    })
}

/// The signature reading: `PS\0\0` at offset 0, `u32` description length,
/// `SCH_` scan in the first 512 bytes.
///
/// A description length past the stream end leaves the description empty; the
/// host text policy and [`description_kind`] then report an unresolved form.
fn read_signature(stream: &[u8]) -> Option<TransmitHeader<'_>> {
    stream.starts_with(b"PS\0\0").then_some(())?;
    let description_length =
        View::u32_be_at(stream, 2).and_then(|length| usize::try_from(length).ok());
    let description = description_length
        .and_then(|length| 6usize.checked_add(length))
        .and_then(|end| stream.get(6..end))
        .unwrap_or_default();
    let window = stream.get(..stream.len().min(512))?;
    let schema = crate::find_schema_token(window);
    let schema_end = schema.map_or(0, SchemaToken::end);
    Some(TransmitHeader {
        description,
        schema,
        schema_end,
        body_offset: schema_end,
        embedded: false,
        maximum: None,
        user_fields: None,
    })
}

/// The body form a transmit description names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescriptionKind {
    /// A `(partition)` body snapshot.
    Partition,
    /// A `(deltas)` edit overlay.
    Deltas,
    /// A `TRANSMIT` body without a named subtype.
    Plain,
    /// A mesh node sequence that holds the facets of the MESH records of the
    /// transmit stream it follows.
    Mesh,
    /// No recognized body form.
    Unresolved,
}

pub(crate) const NODE_SEQUENCE_TERMINATOR: [u8; 4] = [0, 1, 0, 1];

/// Whether `stream` is a neutral-binary transmit stream whose node sequence
/// holds no node: the transmit header, zero user fields, and the terminator at
/// the stream end.
#[must_use]
pub fn holds_no_node(stream: &[u8]) -> bool {
    read_transmit(stream).is_some_and(|header| {
        header.user_fields == Some(0)
            && stream.get(header.body_offset()..) == Some(NODE_SEQUENCE_TERMINATOR.as_slice())
    })
}

/// Classify description bytes against the Parasolid body descriptions.
///
/// The caller applies its printable or UTF-8 policy first.
#[must_use]
pub fn description_kind(description: &[u8]) -> DescriptionKind {
    if description == b": TRANSMIT FILE (partition)"
        || description.starts_with(b": TRANSMIT FILE (partition) ")
    {
        DescriptionKind::Partition
    } else if description == b": TRANSMIT FILE (deltas)"
        || description.starts_with(b": TRANSMIT FILE (deltas) ")
    {
        DescriptionKind::Deltas
    } else if description.starts_with(b": TRANSMIT FILE created ") {
        DescriptionKind::Plain
    } else if description.starts_with(b": MESH FILE created ") {
        DescriptionKind::Mesh
    } else {
        DescriptionKind::Unresolved
    }
}

/// Return the non-transmit file guise named by a Parasolid stream description,
/// such as `"journal"` or `"schema"`, if any.
#[must_use]
pub fn non_transmit_description_guise(description: &[u8]) -> Option<&'static str> {
    if description.starts_with(b": JOURNAL FILE created ") {
        Some("journal")
    } else if description.starts_with(b": SCHEMA FILE created ") {
        Some("schema")
    } else {
        None
    }
}

/// The position, among the streams that follow a transmit stream in file order, of the mesh node
/// sequence whose meshes the MESH records of that stream receive.
///
/// The mesh node sequence follows its transmit stream, so another transmit stream between the two
/// receives the meshes in its place. A stream with no recognized body form does not part them.
#[must_use]
pub fn mesh_file_after(following: impl IntoIterator<Item = DescriptionKind>) -> Option<usize> {
    for (position, kind) in following.into_iter().enumerate() {
        match kind {
            DescriptionKind::Mesh => return Some(position),
            DescriptionKind::Partition | DescriptionKind::Deltas | DescriptionKind::Plain => {
                return None
            }
            DescriptionKind::Unresolved => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{
        description_kind, holds_no_node, mesh_file_after, non_transmit_description_guise, read,
        DescriptionKind, TransmitForm,
    };
    use crate::test_support::transmit::transmit_header_of;

    fn transmit_stream(body: &[u8]) -> Vec<u8> {
        let mut stream =
            transmit_header_of(b": TRANSMIT FILE created by test", b"SCH_999_13006", None);
        stream.extend_from_slice(body);
        stream
    }

    #[test]
    fn a_node_sequence_of_only_the_terminator_holds_no_node() {
        assert!(holds_no_node(&transmit_stream(&[0, 1, 0, 1])));
        for body in [
            &[][..],
            &[0, 1, 0, 1, 0][..],
            &[0, 1, 0, 2][..],
            &[0, 0x0c, 0, 2, 0, 1, 0, 1][..],
        ] {
            assert!(!holds_no_node(&transmit_stream(body)), "{body:?}");
        }
    }

    #[test]
    fn description_kind_matches_the_three_body_forms() {
        for (description, expected) in [
            (
                b": TRANSMIT FILE (partition)".as_slice(),
                DescriptionKind::Partition,
            ),
            (
                b": TRANSMIT FILE (partition) created by test".as_slice(),
                DescriptionKind::Partition,
            ),
            (
                b": TRANSMIT FILE (deltas)".as_slice(),
                DescriptionKind::Deltas,
            ),
            (
                b": TRANSMIT FILE (deltas) created by test".as_slice(),
                DescriptionKind::Deltas,
            ),
            (
                b": TRANSMIT FILE created by test".as_slice(),
                DescriptionKind::Plain,
            ),
            (
                b": MESH FILE created by test".as_slice(),
                DescriptionKind::Mesh,
            ),
            (
                b": TRANSMIT FILE (deltas)unknown".as_slice(),
                DescriptionKind::Unresolved,
            ),
            (
                b": UNKNOWN (deltas) created by test".as_slice(),
                DescriptionKind::Unresolved,
            ),
        ] {
            assert_eq!(description_kind(description), expected, "{description:?}");
        }
    }

    #[test]
    fn non_transmit_description_guise_matches_journal_and_schema() {
        assert_eq!(
            non_transmit_description_guise(b": JOURNAL FILE created by modeller version 1"),
            Some("journal")
        );
        assert_eq!(
            non_transmit_description_guise(b": SCHEMA FILE created by modeller version 1"),
            Some("schema")
        );
        assert_eq!(
            non_transmit_description_guise(b": TRANSMIT FILE created by modeller version 1"),
            None
        );
        assert_eq!(
            non_transmit_description_guise(b": MESH FILE created by modeller version 1"),
            None
        );
    }

    #[test]
    fn a_mesh_node_sequence_belongs_to_the_transmit_stream_before_it() {
        use DescriptionKind::{Deltas, Mesh, Partition, Plain, Unresolved};
        assert_eq!(mesh_file_after([Mesh, Mesh]), Some(0));
        assert_eq!(mesh_file_after([Unresolved, Mesh]), Some(1));
        for other in [Partition, Deltas, Plain] {
            assert_eq!(mesh_file_after([other, Mesh]), None, "{other:?}");
        }
        assert_eq!(mesh_file_after([Unresolved]), None);
    }

    #[test]
    fn transmit_reading_keeps_the_embedded_maximum_and_user_word() {
        let description = b": TRANSMIT FILE (partition) primary contract";
        let mut stream = b"PS".to_vec();
        stream.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
        stream.extend_from_slice(description);
        let schema = b"SCH_999_999_13006";
        stream.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
        stream.extend_from_slice(schema);
        stream.extend_from_slice(&250u16.to_be_bytes());
        stream.extend_from_slice(&0u32.to_be_bytes());
        stream.extend_from_slice(&[0, 1, 0, 1]);
        let header = read(&stream, TransmitForm::Transmit).unwrap();
        assert_eq!(header.schema.unwrap().value(), "SCH_999_999_13006");
        assert!(header.embedded);
        assert_eq!(header.maximum, Some(250));
        assert_eq!(header.user_fields, Some(0));
        assert_eq!(header.schema_end, 6 + description.len() + 4 + schema.len());
        assert_eq!(header.body_offset(), header.schema_end + 6);
        assert_eq!(
            description_kind(header.description),
            DescriptionKind::Partition
        );

        assert!(read(&stream[..4], TransmitForm::Transmit).is_none());
    }

    #[test]
    fn signature_reading_keeps_the_optional_token_scan() {
        let mut stream = b"PS".to_vec();
        stream.extend_from_slice(&7u32.to_be_bytes());
        stream.extend_from_slice(b": MESH ");
        stream.extend_from_slice(b"\0\0\0 SCH_SCAN_1_13006");
        let header = read(&stream, TransmitForm::Signature).unwrap();
        assert_eq!(header.schema.unwrap().value(), "SCH_SCAN_1_13006");
        assert_eq!(
            description_kind(header.description),
            DescriptionKind::Unresolved
        );

        let mut truncated = b"PS".to_vec();
        truncated.extend_from_slice(&65_535u32.to_be_bytes());
        let header = read(&truncated, TransmitForm::Signature).unwrap();
        assert_eq!(header.description, b"");
        assert!(header.schema.is_none());
        assert_eq!(
            description_kind(header.description),
            DescriptionKind::Unresolved
        );
    }

    #[test]
    fn windowed_reading_uses_the_u16_description_length_and_prefixed_token() {
        let mut stream = b"padding".to_vec();
        stream.extend_from_slice(b"PS\0\0");
        stream.extend_from_slice(&9u16.to_be_bytes());
        stream.extend_from_slice(b"partition\0\0\0");
        stream.push(18);
        stream.extend_from_slice(b"SCH_SW_33103_11000");
        stream.extend_from_slice(b"body");
        let header = read(&stream, TransmitForm::Windowed).unwrap();
        assert_eq!(header.description, b"partition");
        assert_eq!(header.schema.unwrap().value(), "SCH_SW_33103_11000");
        assert_eq!(
            header.schema_end,
            stream
                .windows(b"SCH_SW_33103_11000".len())
                .position(|window| window == b"SCH_SW_33103_11000")
                .unwrap()
                + b"SCH_SW_33103_11000".len()
        );
        assert!(header.embedded);
        assert_eq!(header.maximum, None);
        assert_eq!(header.user_fields, None);
        assert_eq!(header.body_offset(), header.schema_end);

        let mut direct = b"PS\0\0".to_vec();
        direct.extend_from_slice(&9u16.to_be_bytes());
        direct.extend_from_slice(b"partition");
        direct.push(13);
        direct.extend_from_slice(b"SCH_999_13006");
        let header = read(&direct, TransmitForm::Windowed).unwrap();
        assert_eq!(header.schema.unwrap().value(), "SCH_999_13006");
        assert!(!header.embedded);
        assert_eq!(header.body_offset(), header.schema_end);
    }
}
