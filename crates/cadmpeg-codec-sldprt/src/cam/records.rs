// SPDX-License-Identifier: Apache-2.0
use crate::layout::cam_box_geometry as box_layout;
use crate::layout::cam_class_declaration as declaration;
use crate::layout::cam_machine_label as machine_label_layout;
use crate::layout::cam_tool_crib_prefix as crib_prefix;
use cadmpeg_core::decode::View;

/// One class declaration of a CAM member: the schema the class stores, and
/// the body that the next declaration bounds.
pub(super) struct Declared<'a> {
    pub(super) schema: u16,
    pub(super) body: &'a [u8],
}

/// The class a declaration at `at` states: its schema and its name.
///
/// A mask word pair is the tag word and the schema word both `0xffff`, so a
/// record body that holds one holds no declaration. A class name holds one or
/// more letters, digits, and underscores, so a word pair inside a record body
/// that a text run follows is no declaration either.
fn declaration_at(bytes: &[u8], at: usize) -> Option<(u16, &str)> {
    if View::u16_le_at(bytes, at + declaration::TAG)? != u16::MAX {
        return None;
    }
    let schema = View::u16_le_at(bytes, at + declaration::SCHEMA)?;
    if schema == u16::MAX {
        return None;
    }
    let name_length = usize::from(View::u16_le_at(bytes, at + declaration::NAME_LENGTH)?);
    let start = at + declaration::LEN;
    let name = bytes.get(start..start.checked_add(name_length)?)?;
    if name.is_empty()
        || !name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    {
        return None;
    }
    std::str::from_utf8(name).ok().map(|name| (schema, name))
}

/// One declaration of a member: the class it names, the schema it stores, and
/// the extent of its body.
struct Entry<'a> {
    schema: u16,
    name: &'a str,
    start: usize,
    body_start: usize,
    body_end: usize,
}

/// The class declarations of one CAM member, in stream order, each body
/// bounded by the declaration that follows it. One scan of a member answers
/// every lookup on it.
pub(super) struct Declarations<'a> {
    bytes: &'a [u8],
    entries: Vec<Entry<'a>>,
}

impl<'a> Declarations<'a> {
    /// The declarations of `bytes`, in stream order.
    pub(super) fn of(bytes: &'a [u8]) -> Self {
        let finder = memchr::memmem::Finder::new(&[0xff, 0xff]);
        let mut entries = Vec::new();
        let mut at = 0;
        while let Some(found) = finder.find(bytes.get(at..).unwrap_or_default()) {
            let candidate = at + found;
            at = candidate + 1;
            let Some((schema, name)) = declaration_at(bytes, candidate) else {
                continue;
            };
            let body_start = candidate + declaration::LEN + name.len();
            entries.push(Entry {
                schema,
                name,
                start: candidate,
                body_start,
                body_end: body_start,
            });
            at = body_start;
        }
        let mut end = bytes.len();
        for entry in entries.iter_mut().rev() {
            entry.body_end = end;
            end = entry.start;
        }
        Self { bytes, entries }
    }

    /// The length of the member whose declarations these are.
    pub(super) fn payload_len(&self) -> usize {
        self.bytes.len()
    }

    /// The first declaration of `name`: the schema it stores and its body. The
    /// schema belongs to the class and differs between saves, so the class
    /// name selects the record.
    pub(super) fn declared(&self, name: &str) -> Option<Declared<'a>> {
        let entry = self.entries.iter().find(|entry| entry.name == name)?;
        Some(Declared {
            schema: entry.schema,
            body: self.bytes.get(entry.body_start..entry.body_end)?,
        })
    }

    /// Whether the member declares `name` more than once, so that its
    /// declaration selects one record of the class and no other.
    pub(super) fn declares_twice(&self, name: &str) -> bool {
        self.entries
            .iter()
            .filter(|entry| entry.name == name)
            .count()
            > 1
    }
}

/// The workpiece box record body: the six bounds and no other bytes.
const BOX_RECORD_BODY: usize = box_layout::Z_MAX + std::mem::size_of::<f64>();

pub(super) fn box_bounds(declarations: &Declarations<'_>) -> Option<[f64; 6]> {
    let record = declarations.declared("MWBoundingBoxGeometry")?;
    if record.body.len() != BOX_RECORD_BODY {
        return None;
    }
    let mut bounds = [0.; 6];
    for (offset, value) in [
        box_layout::X_MIN,
        box_layout::X_MAX,
        box_layout::Y_MIN,
        box_layout::Y_MAX,
        box_layout::Z_MIN,
        box_layout::Z_MAX,
    ]
    .into_iter()
    .zip(bounds.iter_mut())
    {
        *value = View::f64_le_at(record.body, offset)?;
        if !value.is_finite() {
            return None;
        }
    }
    bounds
        .chunks_exact(2)
        .all(|pair| pair[0] < pair[1])
        .then_some(bounds)
}

pub(super) fn crib(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    declarations: &Declarations<'_>,
) -> Result<Option<(u32, String)>, cadmpeg_core::CodecError> {
    let Some(record) = declarations.declared("CToolCribStruct") else {
        return Ok(None);
    };
    let Some(identity) = View::u32_le_at(record.body, crib_prefix::IDENTITY) else {
        return Ok(None);
    };
    let mut reader = crate::carchive::reader::Reader::new(
        ctx,
        record.body,
        crib_prefix::LEN,
        std::collections::HashMap::new(),
        1,
        None,
    );
    match reader.cstring() {
        Ok(name) => Ok(Some((identity, name))),
        Err(crate::carchive::reader::Stop::Refused(limit)) => {
            Err(cadmpeg_core::CodecError::ResourceLimit(limit))
        }
        Err(_) => Ok(None),
    }
}

pub(super) fn stock_offsets(declarations: &Declarations<'_>) -> Option<[f64; 6]> {
    use crate::layout::cam_workpiece_offset as layout;
    let record = declarations.declared("MWWorkpieceOffset")?;
    let mut offsets = [0.; 6];
    for (index, value) in offsets.iter_mut().enumerate() {
        *value = View::f64_le_at(record.body, layout::OFFSETS + index * 8)?;
        if !value.is_finite() {
            return None;
        }
    }
    Some(offsets)
}

pub(super) fn machine_label(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    declarations: &Declarations<'_>,
) -> Result<Option<String>, cadmpeg_core::CodecError> {
    for class in ["MWBaseMachine", "MWConfiguration"] {
        let Some(record) = declarations.declared(class) else {
            continue;
        };
        let body = record.body;
        let head = &body[..body.len().min(machine_label_layout::LEN)];
        let Some(at) = memchr::memmem::find(head, &[0xff, 0xfe, 0xff]) else {
            continue;
        };
        let mut reader = crate::carchive::reader::Reader::new(
            ctx,
            body,
            at,
            std::collections::HashMap::new(),
            1,
            None,
        );
        match reader.cstring() {
            Ok(name) if !name.trim().is_empty() => return Ok(Some(name)),
            Err(crate::carchive::reader::Stop::Refused(limit)) => {
                return Err(cadmpeg_core::CodecError::ResourceLimit(limit))
            }
            _ => {}
        }
    }
    Ok(None)
}

/// The declared classes that may carry the machine label, in reading order.
pub(super) fn label_declarations(declarations: &Declarations<'_>) -> Vec<&'static str> {
    let classes: Vec<_> = ["MWBaseMachine", "MWConfiguration"]
        .into_iter()
        .filter(|class| declarations.declared(class).is_some())
        .collect();
    if classes.is_empty() {
        vec!["MWMachine"]
    } else {
        classes
    }
}

pub(super) fn mill_dimensions(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    declarations: &Declarations<'_>,
) -> Result<Option<(u32, [f64; 3])>, cadmpeg_core::CodecError> {
    let Some(record) = declarations.declared("CMillcStruct") else {
        return Ok(None);
    };
    let mut reader = crate::carchive::reader::Reader::new(
        ctx,
        record.body,
        0,
        std::collections::HashMap::new(),
        1,
        None,
    );
    let read = (|| {
        let selector = reader.u32()?;
        reader.cstring()?;
        let values = [reader.f64()?, reader.f64()?, reader.f64()?];
        Ok::<_, crate::carchive::reader::Stop>((selector, values))
    })();
    match read {
        Ok((selector, values)) if values.iter().all(|v| v.is_finite() && *v > 0.) => {
            Ok(Some((selector, values)))
        }
        Err(crate::carchive::reader::Stop::Refused(limit)) => {
            Err(cadmpeg_core::CodecError::ResourceLimit(limit))
        }
        _ => Ok(None),
    }
}

/// A mill tail: its three selector words and its four scalars.
type MillTail = ([u32; 3], [f64; 4]);

pub(super) fn mill_tail(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    declarations: &Declarations<'_>,
) -> Result<Option<MillTail>, cadmpeg_core::CodecError> {
    let Some(record) = declarations.declared("CMillcStruct") else {
        return Ok(None);
    };
    let mut reader = crate::carchive::reader::Reader::new(
        ctx,
        record.body,
        0,
        std::collections::HashMap::new(),
        1,
        None,
    );
    let read = (|| {
        reader.u32()?;
        reader.cstring()?;
        for _ in 0..3 {
            reader.f64()?;
        }
        let selector = reader.u32()?;
        reader.cstring()?;
        let selectors = [selector, reader.u32()?, reader.u32()?];
        let scalar = reader.f64()?;
        reader.cstring()?;
        let values = [scalar, reader.f64()?, reader.f64()?, reader.f64()?];
        Ok::<_, crate::carchive::reader::Stop>((selectors, values))
    })();
    match read {
        Ok((selectors, values)) if values.iter().all(|value| value.is_finite()) => {
            Ok(Some((selectors, values)))
        }
        Err(crate::carchive::reader::Stop::Refused(limit)) => {
            Err(cadmpeg_core::CodecError::ResourceLimit(limit))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::{box_bounds, Declarations};

    fn declaration(name: &str, schema: u16, body: &[u8]) -> Vec<u8> {
        let mut bytes = u16::MAX.to_le_bytes().to_vec();
        bytes.extend(schema.to_le_bytes());
        bytes.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        bytes.extend(name.as_bytes());
        bytes.extend(body);
        bytes
    }

    #[test]
    fn mill_tail_keeps_zero_and_signed_scalars_without_assigning_roles() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let empty_cstring = [0xff, 0xfe, 0xff, 0];
        let mut body = 10_u32.to_le_bytes().to_vec();
        body.extend(empty_cstring);
        for value in [0.008_f64, 0.02, 0.06] {
            body.extend(value.to_le_bytes());
        }
        body.extend(2_u32.to_le_bytes());
        body.extend(empty_cstring);
        body.extend(3_u32.to_le_bytes());
        body.extend(1_u32.to_le_bytes());
        body.extend(0_f64.to_le_bytes());
        body.extend(empty_cstring);
        for value in [0.008_f64, -0.03, 0.02] {
            body.extend(value.to_le_bytes());
        }
        let bytes = declaration("CMillcStruct", 15, &body);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::desktop();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        assert_eq!(
            super::mill_tail(&ctx, &Declarations::of(&bytes)).unwrap(),
            Some(([2, 3, 1], [0., 0.008, -0.03, 0.02]))
        );
        for end in 0..bytes.len() {
            assert!(super::mill_tail(&ctx, &Declarations::of(&bytes[..end]))
                .unwrap()
                .is_none());
        }
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut invalid_bytes = bytes.clone();
            let end = invalid_bytes.len();
            invalid_bytes[end - 8..].copy_from_slice(&invalid.to_le_bytes());
            assert!(super::mill_tail(&ctx, &Declarations::of(&invalid_bytes))
                .unwrap()
                .is_none());
        }
    }

    #[test]
    fn mill_prefix_reads_lengths_after_a_counted_label() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let values = [0.006_f64, 0.019, 0.051];
        let mut body = 10_u32.to_le_bytes().to_vec();
        body.extend([0xff, 0xfe, 0xff, 1, b'M', 0]);
        for value in values {
            body.extend(value.to_le_bytes());
        }
        let bytes = declaration("CMillcStruct", 15, &body);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::desktop();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        assert_eq!(
            super::mill_dimensions(&ctx, &Declarations::of(&bytes)).unwrap(),
            Some((10, values))
        );
        for end in 0..bytes.len() {
            assert!(
                super::mill_dimensions(&ctx, &Declarations::of(&bytes[..end]))
                    .unwrap()
                    .is_none()
            );
        }
        for invalid in [f64::NAN, f64::INFINITY, -0.001, 0.] {
            let mut invalid_body = body.clone();
            let end = invalid_body.len();
            invalid_body[end - 8..].copy_from_slice(&invalid.to_le_bytes());
            let invalid_bytes = declaration("CMillcStruct", 15, &invalid_body);
            assert!(
                super::mill_dimensions(&ctx, &Declarations::of(&invalid_bytes))
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn bounding_box_uses_paired_axis_limits() {
        let bounds = [-0.04_f64, 0.06, -0.03, 0.05, 0.002, 0.019];
        let body: Vec<u8> = bounds.into_iter().flat_map(f64::to_le_bytes).collect();
        let bytes = declaration("MWBoundingBoxGeometry", 1, &body);
        assert_eq!(box_bounds(&Declarations::of(&bytes)), Some(bounds));
        for end in 0..bytes.len() {
            assert_eq!(box_bounds(&Declarations::of(&bytes[..end])), None);
        }
    }

    #[test]
    fn crib_identity_and_unicode_name_are_bounded() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let mut body = 9_u32.to_le_bytes().to_vec();
        body.extend([0xff, 0xfe, 0xff, 3]);
        for unit in "Box".encode_utf16() {
            body.extend(unit.to_le_bytes());
        }
        let bytes = declaration("CToolCribStruct", 4, &body);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::desktop();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        assert_eq!(
            super::crib(&ctx, &Declarations::of(&bytes)).unwrap(),
            Some((9, "Box".to_owned()))
        );
        for end in 0..bytes.len() {
            assert!(super::crib(&ctx, &Declarations::of(&bytes[..end]))
                .unwrap()
                .is_none());
        }
    }

    #[test]
    fn relative_offsets_keep_signed_lengths() {
        let offsets = [0.001_f64, -0.002, 0.003, -0.004, 0.005, -0.006];
        let mut body = 1_u16.to_le_bytes().to_vec();
        for value in offsets {
            body.extend(value.to_le_bytes());
        }
        assert_eq!(
            super::stock_offsets(&Declarations::of(&declaration(
                "MWWorkpieceOffset",
                1,
                &body
            ))),
            Some(offsets)
        );
    }

    #[test]
    fn machine_uses_its_own_name_before_the_configuration_label() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let mut bytes = Vec::new();
        for (class, schema, name) in [
            ("MWBaseMachine", 8, "Mill"),
            ("MWConfiguration", 3, "Other"),
        ] {
            let mut body = vec![0; 6];
            body.extend([0xff, 0xfe, 0xff, u8::try_from(name.len()).unwrap()]);
            for unit in name.encode_utf16() {
                body.extend(unit.to_le_bytes());
            }
            bytes.extend(declaration(class, schema, &body));
        }
        let arena = DecodeArena::new();
        let policy = DecodePolicy::desktop();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        assert_eq!(
            super::machine_label(&ctx, &Declarations::of(&bytes))
                .unwrap()
                .as_deref(),
            Some("Mill")
        );
    }

    #[test]
    fn class_name_without_a_declaration_prefix_is_not_a_record() {
        let name = b"MWBoundingBoxGeometry";
        assert!(Declarations::of(name)
            .declared("MWBoundingBoxGeometry")
            .is_none());
        assert!(
            Declarations::of(&declaration("MWBoundingBoxGeometry", 1, &[0; 48]))
                .declared("MWBox")
                .is_none()
        );
    }

    #[test]
    fn a_box_record_is_read_where_its_body_holds_the_six_bounds() {
        let bounds = [0.0_f64, 0.4, 0.0, 0.004, -0.35, 0.0];
        let body: Vec<u8> = bounds.into_iter().flat_map(f64::to_le_bytes).collect();
        assert_eq!(
            box_bounds(&Declarations::of(&declaration(
                "MWBoundingBoxGeometry",
                1,
                &body
            ))),
            Some(bounds)
        );
        assert_eq!(
            box_bounds(&Declarations::of(&declaration(
                "MWBoundingBoxGeometry",
                9,
                &body
            ))),
            Some(bounds)
        );
        let mut longer = body.clone();
        longer.extend([0; 8]);
        assert!(box_bounds(&Declarations::of(&declaration(
            "MWBoundingBoxGeometry",
            1,
            &longer
        )))
        .is_none());
    }

    #[test]
    fn a_class_declared_twice_keeps_the_body_before_the_second_declaration() {
        let mut bytes = declaration("MWPost", 5, &[0x11; 4]);
        bytes.extend(declaration("MWPost", 6, &[0x22; 4]));
        let declarations = Declarations::of(&bytes);
        assert_eq!(
            declarations
                .declared("MWPost")
                .map(|record| (record.schema, record.body.to_vec())),
            Some((5, vec![0x11; 4]))
        );
        assert!(declarations.declares_twice("MWPost"));
        assert!(!Declarations::of(&bytes[..10]).declares_twice("MWPost"));
    }

    #[test]
    fn a_word_pair_inside_a_record_body_is_no_class_declaration() {
        let tail = [0x22_u8; 16];
        // A word pair, then a length that admits a three-byte name, then a
        // UTF-16 run: no class name holds a zero byte.
        let mut body = vec![0xff, 0xff, 0x0b, 0x00, 0x03, 0x00, b'M', 0x00, b'i'];
        body.extend(tail);
        let bytes = declaration("MWPost", 5, &body);
        let record = Declarations::of(&bytes)
            .declared("MWPost")
            .expect("the declaration reads");
        assert_eq!(record.body, body.as_slice());
    }

    #[test]
    fn a_class_declaration_reads_at_any_schema_word_and_name_length() {
        for (name, schema) in [
            ("M", 0_u16),
            ("MWPost", 1),
            ("MWPost", 0x100),
            ("MWPost", 0x1234),
        ] {
            let bytes = declaration(name, schema, &[0x11; 4]);
            let record = Declarations::of(&bytes)
                .declared(name)
                .unwrap_or_else(|| panic!("{name} schema {schema} reads"));
            assert_eq!(record.schema, schema);
            assert_eq!(record.body, [0x11_u8; 4].as_slice());
        }
    }

    #[test]
    fn a_mask_word_pair_is_no_class_declaration() {
        let mut bytes = vec![0xff, 0xff, 0xff, 0xff, 0x05, 0x00];
        bytes.extend(b"Label");
        bytes.extend([0x11_u8; 4]);
        assert!(Declarations::of(&bytes).declared("Label").is_none());
    }

    #[test]
    fn a_mask_word_pair_does_not_bound_the_record_above_it() {
        let mut body = vec![0x11_u8; 4];
        body.extend([0xff, 0xff, 0xff, 0xff]);
        body.extend([0x22_u8; 4]);
        let bytes = declaration("MWPost", 5, &body);
        let record = Declarations::of(&bytes)
            .declared("MWPost")
            .expect("the declaration reads");
        assert_eq!(record.body, body.as_slice());
    }
}
