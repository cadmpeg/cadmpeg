// SPDX-License-Identifier: Apache-2.0
//! Parasolid stream framing.

use cadmpeg_core::decode::{ParseError, View};
use cadmpeg_core::CodecError;

#[derive(Debug)]
pub(crate) struct PartitionError(CodecError);

impl From<ParseError> for PartitionError {
    fn from(error: ParseError) -> Self {
        Self(error.into())
    }
}

impl From<PartitionError> for CodecError {
    fn from(error: PartitionError) -> Self {
        error.0
    }
}

pub(crate) fn payload(mut stream: View<'_>) -> Result<View<'_>, PartitionError> {
    if stream.window().starts_with(b"PS") {
        return Ok(stream);
    }
    let marker = b"**END_OF_HEADER";
    let bytes = stream.window();
    let start = bytes
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .ok_or_else(|| {
            PartitionError(CodecError::Malformed(
                "Parasolid text header is incomplete".into(),
            ))
        })?;
    let end = bytes
        .get(start..)
        .and_then(|bytes| bytes.iter().position(|byte| *byte == b'\n'))
        .and_then(|length| start.checked_add(length + 1))
        .ok_or_else(|| {
            PartitionError(CodecError::Malformed(
                "Parasolid header line is incomplete".into(),
            ))
        })?;
    stream.req_take(end)?;
    let payload = stream.req_take_child(stream.remaining())?;
    if !payload.window().starts_with(b"PS") {
        return Err(PartitionError(CodecError::Malformed(
            "Parasolid binary signature is absent".into(),
        )));
    }
    Ok(payload)
}

pub(crate) fn schema(
    mut payload: View<'_>,
) -> Result<cadmpeg_parasolid::OwnedSchemaToken, PartitionError> {
    payload.req_take(2)?;
    let description_len = payload.req_u32_be()?;
    let count = payload
        .counted(u64::from(description_len), 1)
        .ok_or_else(|| {
            PartitionError(CodecError::Malformed(
                "invalid Parasolid description length".into(),
            ))
        })?;
    payload.req_take(count.get())?;
    let schema_len = payload.req_u32_be()?;
    let count = payload.counted(u64::from(schema_len), 1).ok_or_else(|| {
        PartitionError(CodecError::Malformed(
            "invalid Parasolid schema length".into(),
        ))
    })?;
    let bytes = payload.req_take(count.get())?;
    cadmpeg_parasolid::find_schema_token(bytes)
        .filter(|token| token.value().len() == bytes.len())
        .map(Into::into)
        .ok_or_else(|| {
            PartitionError(CodecError::Malformed(
                "invalid Parasolid schema declaration".into(),
            ))
        })
}

/// What the bodies of a saved partition or transmit are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Content {
    /// `STREAM<n>`: the body state of the document.
    Primary,
    /// `CNSTRCT<n>`: construction bodies only.
    Construction,
}

/// The framing kind of a saved kernel body stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A `.P_B` partition stream.
    Partition,
    /// A `.X_B` part transmit stream.
    Transmit,
}

/// One classified kernel body stream under `PARASOLID/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stream<'a> {
    pub(crate) content: Content,
    pub(crate) kind: Kind,
    pub(crate) index: &'a str,
}

/// Classify the saved partition or transmit stream at `path`.
pub(crate) fn classify(path: &str) -> Option<Stream<'_>> {
    let (storage, name) = path.split_once('/')?;
    if !storage.eq_ignore_ascii_case("PARASOLID") {
        return None;
    }
    let split = name.len().checked_sub(4)?;
    let stem = name.get(..split)?;
    let ext = name.get(split..)?;
    let kind = if ext.eq_ignore_ascii_case(".P_B") {
        Kind::Partition
    } else if ext.eq_ignore_ascii_case(".X_B") {
        Kind::Transmit
    } else {
        return None;
    };
    let is_digits = |s: &str| !s.is_empty() && s.bytes().all(|byte| byte.is_ascii_digit());
    let prefix_match = |prefix: &str| {
        (stem.len() > prefix.len() && stem[..prefix.len()].eq_ignore_ascii_case(prefix))
            .then(|| &stem[prefix.len()..])
            .filter(|index| is_digits(index))
    };
    if let Some(index) = prefix_match("STREAM") {
        return Some(Stream {
            content: Content::Primary,
            kind,
            index,
        });
    }
    if kind == Kind::Partition {
        if let Some(index) = prefix_match("CNSTRCT") {
            return Some(Stream {
                content: Content::Construction,
                kind,
                index,
            });
        }
    }
    None
}

/// The content of the saved partition or transmit at `path`, or `None` for another stream.
pub(crate) fn content(path: &str) -> Option<Content> {
    classify(path).map(|stream| stream.content)
}

/// Role classification of a non-primary partition or transmit stream under
/// `PARASOLID/` (§10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OtherKind {
    /// `SKETCH.P_B`: wire or general-body cache of sketch curves.
    SketchCache,
    /// `DESIGNREGIONS.P_B`: sheet-body cache of planar sketch and face regions.
    DesignRegionsCache,
    /// `STREAM<n>S<m>.P_B`: simplified body state.
    Simplified,
    /// `STREAM<n>FLAT<m>.P_B`: flat-pattern body state.
    FlatPattern,
    /// `REFERENCE.P_B`: reference body partition.
    Reference,
    /// `SVSKETCH.P_B`: section-view sketch wire body.
    SectionViewSketch,
    /// Any other non-primary `.P_B` or `.X_B` stream.
    Other,
}

fn has_stream_subindex(stem: &str, marker: char) -> bool {
    let Some(rest) = stem.strip_prefix("STREAM") else {
        return false;
    };
    let Some((first, second)) = rest.split_once(marker) else {
        return false;
    };
    !first.is_empty()
        && first.bytes().all(|byte| byte.is_ascii_digit())
        && !second.is_empty()
        && second.bytes().all(|byte| byte.is_ascii_digit())
}

fn has_stream_flat(stem: &str) -> bool {
    let Some(rest) = stem.strip_prefix("STREAM") else {
        return false;
    };
    let Some((first, second)) = rest.split_once("FLAT") else {
        return false;
    };
    !first.is_empty()
        && first.bytes().all(|byte| byte.is_ascii_digit())
        && !second.is_empty()
        && second.bytes().all(|byte| byte.is_ascii_digit())
}

/// Classify a non-primary partition or transmit stream under `PARASOLID/`.
pub(crate) fn classify_other(path: &str) -> Option<OtherKind> {
    let upper = path.to_ascii_uppercase();
    let rest = upper.strip_prefix("PARASOLID/")?;
    if !(rest.ends_with(".P_B") || rest.ends_with(".X_B")) || content(&upper).is_some() {
        return None;
    }
    if rest.contains('/') {
        return Some(OtherKind::Other);
    }
    let Some(stem) = rest.strip_suffix(".P_B") else {
        return Some(OtherKind::Other);
    };
    Some(match stem {
        "SKETCH" => OtherKind::SketchCache,
        "DESIGNREGIONS" => OtherKind::DesignRegionsCache,
        "REFERENCE" => OtherKind::Reference,
        "SVSKETCH" => OtherKind::SectionViewSketch,
        _ if has_stream_subindex(stem, 'S') => OtherKind::Simplified,
        _ if has_stream_flat(stem) => OtherKind::FlatPattern,
        _ => OtherKind::Other,
    })
}

/// Whether `path` names a partition or transmit stream of another role than [`Content`].
#[cfg(test)]
pub(crate) fn is_other(path: &str) -> bool {
    classify_other(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_parasolid::test_support::transmit::transmit_prefix;

    #[test]
    fn header_length_follows_its_terminal_line() {
        for prefix in [b"**PART1;\n".as_slice(), b"**PART1;\nKEY=STREAM12;\n"] {
            let mut bytes = prefix.to_vec();
            bytes.extend_from_slice(b"**END_OF_HEADER****\nPS\0\0");
            let root = View::over_retained(&bytes);
            let inner = payload(root).expect("complete transmit header");
            assert_eq!(inner.window(), b"PS\0\0");
            assert_eq!(inner.location().space, root.location().space);
        }
        assert!(payload(View::over_retained(b"**END_OF_HEADER")).is_err());
        assert!(payload(View::over_retained(b"**END_OF_HEADER\nZZ")).is_err());
    }

    #[test]
    fn schema_uses_the_declared_header_field() {
        let description = b": TRANSMIT FILE (partition) SCH_DESCRIPTION";
        let declared = b"SCH_999_13006";
        let bytes = transmit_prefix(description, declared);
        assert_eq!(
            schema(View::over_retained(&bytes))
                .expect("schema field")
                .value(),
            "SCH_999_13006"
        );
    }

    #[test]
    fn other_partitions_are_classified_by_role() {
        assert_eq!(
            classify_other("PARASOLID/SKETCH.P_B"),
            Some(OtherKind::SketchCache)
        );
        assert_eq!(
            classify_other("parasolid/designregions.p_b"),
            Some(OtherKind::DesignRegionsCache)
        );
        assert_eq!(
            classify_other("parasolid/stream0s2.p_b"),
            Some(OtherKind::Simplified)
        );
        assert_eq!(
            classify_other("parasolid/stream0flat1.p_b"),
            Some(OtherKind::FlatPattern)
        );
        assert_eq!(
            classify_other("PARASOLID/REFERENCE.P_B"),
            Some(OtherKind::Reference)
        );
        assert_eq!(
            classify_other("PARASOLID/SVSKETCH.P_B"),
            Some(OtherKind::SectionViewSketch)
        );
        assert_eq!(
            classify_other("PARASOLID/SKETCH.X_B"),
            Some(OtherKind::Other)
        );
        assert_eq!(
            classify_other("PARASOLID/CNSTRCT0.X_B"),
            Some(OtherKind::Other)
        );
        assert_eq!(
            classify_other("PARASOLID/sub/SKETCH.P_B"),
            Some(OtherKind::Other)
        );
        assert_eq!(classify_other("PARASOLID/STREAM0.P_B"), None);
    }

    #[test]
    fn other_partitions_are_kernel_partitions_without_a_stream_index() {
        for path in [
            "PARASOLID/SKETCH.P_B",
            "PARASOLID/SKETCH.X_B",
            "PARASOLID/CNSTRCT0.X_B",
            "parasolid/stream0flat1.p_b",
            "parasolid/stream0s2.p_b",
            "PARASOLID/sub/STREAM0.P_B",
        ] {
            assert!(is_other(path), "{path}");
        }
        for path in [
            "PARASOLID/STREAM0.P_B",
            "PARASOLID/STREAM0.X_B",
            "PARASOLID/CNSTRCT0.P_B",
            "PARASOLID/STREAM0.D_B",
            "PARASOLID/SKETCH.D_B",
            "other/SKETCH.P_B",
        ] {
            assert!(!is_other(path), "{path}");
        }
    }

    #[test]
    fn partition_paths_have_a_numeric_stream_index() {
        for path in ["PARASOLID/STREAM0.P_B", "parasolid/stream12.p_b"] {
            assert_eq!(content(path), Some(Content::Primary));
            assert_eq!(
                classify(path).map(|stream| stream.kind),
                Some(Kind::Partition)
            );
        }
        for path in ["PARASOLID/STREAM0.X_B", "parasolid/stream12.x_b"] {
            assert_eq!(content(path), Some(Content::Primary));
            assert_eq!(
                classify(path).map(|stream| stream.kind),
                Some(Kind::Transmit)
            );
        }
        for path in ["PARASOLID/CNSTRCT0.P_B", "parasolid/cnstrct12.p_b"] {
            assert_eq!(content(path), Some(Content::Construction));
        }
        for path in [
            "STREAM0.P_B",
            "STREAM0.X_B",
            "PARASOLID/STREAM.P_B",
            "PARASOLID/STREAM.X_B",
            "PARASOLID/STREAM0.D_B",
            "PARASOLID/STREAM0A.P_B",
            "PARASOLID/STREAM0A.X_B",
            "PARASOLID/STREAM0.P_B.bak",
            "PARASOLID/STREAM0.X_B.bak",
            "PARASOLID/sub/STREAM0.P_B",
            "PARASOLID/sub/STREAM0.X_B",
            "other/STREAM0.P_B",
            "other/STREAM0.X_B",
            "PARASOLID/CNSTRCT.P_B",
            "PARASOLID/CNSTRCT0.X_B",
            "PARASOLID/CNSTRCT0.D_B",
            "PARASOLID/SKETCH.P_B",
            "PARASOLID/a\u{00e9}bxy",
        ] {
            assert_eq!(content(path), None, "{path}");
        }
    }
}
