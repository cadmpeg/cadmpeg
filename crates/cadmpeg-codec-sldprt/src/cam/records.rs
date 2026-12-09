// SPDX-License-Identifier: Apache-2.0
use crate::layout::cam_box_geometry as box_layout;
use crate::layout::cam_class_declaration as declaration;
use crate::layout::cam_machine_label as machine_label_layout;
use crate::layout::cam_tool_crib_prefix as crib_prefix;
use cadmpeg_core::decode::View;

pub(super) fn declared_body<'a>(bytes: &'a [u8], name: &str, schema: u16) -> Option<&'a [u8]> {
    memchr::memmem::find_iter(bytes, name.as_bytes()).find_map(|at| {
        let header = at.checked_sub(declaration::LEN)?;
        if View::u16_le_at(bytes, header + declaration::TAG)? == u16::MAX
            && View::u16_le_at(bytes, header + declaration::SCHEMA)? == schema
            && usize::from(View::u16_le_at(bytes, header + declaration::NAME_LENGTH)?) == name.len()
        {
            bytes.get(at + name.len()..)
        } else {
            None
        }
    })
}

pub(super) fn box_bounds(bytes: &[u8]) -> Option<[f64; 6]> {
    let body = declared_body(bytes, "MWBoundingBoxGeometry", 1)?;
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
        *value = View::f64_le_at(body, offset)?;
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
    bytes: &[u8],
) -> Result<Option<(u32, String)>, cadmpeg_core::CodecError> {
    let Some(body) = declared_body(bytes, "CToolCribStruct", 4) else {
        return Ok(None);
    };
    let Some(identity) = View::u32_le_at(body, crib_prefix::IDENTITY) else {
        return Ok(None);
    };
    let mut reader = crate::carchive::reader::Reader::new(
        ctx,
        body,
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

pub(super) fn stock_offsets(bytes: &[u8]) -> Option<[f64; 6]> {
    use crate::layout::cam_workpiece_offset as layout;
    let body = declared_body(bytes, "MWWorkpieceOffset", 1)?;
    let mut offsets = [0.; 6];
    for (index, value) in offsets.iter_mut().enumerate() {
        *value = View::f64_le_at(body, layout::OFFSETS + index * 8)?;
        if !value.is_finite() {
            return None;
        }
    }
    Some(offsets)
}

pub(super) fn machine_label(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<String>, cadmpeg_core::CodecError> {
    for (class, schema) in [("MWBaseMachine", 8), ("MWConfiguration", 3)] {
        let Some(body) = declared_body(bytes, class, schema) else {
            continue;
        };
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
pub(super) fn label_declarations(bytes: &[u8]) -> Vec<&'static str> {
    let declared: Vec<_> = [("MWBaseMachine", 8), ("MWConfiguration", 3)]
        .into_iter()
        .filter_map(|(class, schema)| declared_body(bytes, class, schema).map(|_| class))
        .collect();
    if declared.is_empty() {
        vec!["MWMachine"]
    } else {
        declared
    }
}

pub(super) fn mill_dimensions(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<(u32, [f64; 3])>, cadmpeg_core::CodecError> {
    let Some(body) = declared_body(bytes, "CMillcStruct", 15) else {
        return Ok(None);
    };
    let mut reader = crate::carchive::reader::Reader::new(
        ctx,
        body,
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
    bytes: &[u8],
) -> Result<Option<MillTail>, cadmpeg_core::CodecError> {
    let Some(body) = declared_body(bytes, "CMillcStruct", 15) else {
        return Ok(None);
    };
    let mut reader = crate::carchive::reader::Reader::new(
        ctx,
        body,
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
    use super::{box_bounds, declared_body};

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
            super::mill_tail(&ctx, &bytes).unwrap(),
            Some(([2, 3, 1], [0., 0.008, -0.03, 0.02]))
        );
        for end in 0..bytes.len() {
            assert!(super::mill_tail(&ctx, &bytes[..end]).unwrap().is_none());
        }
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut invalid_bytes = bytes.clone();
            let end = invalid_bytes.len();
            invalid_bytes[end - 8..].copy_from_slice(&invalid.to_le_bytes());
            assert!(super::mill_tail(&ctx, &invalid_bytes).unwrap().is_none());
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
            super::mill_dimensions(&ctx, &bytes).unwrap(),
            Some((10, values))
        );
        for end in 0..bytes.len() {
            assert!(super::mill_dimensions(&ctx, &bytes[..end])
                .unwrap()
                .is_none());
        }
        for invalid in [f64::NAN, f64::INFINITY, -0.001, 0.] {
            let mut invalid_body = body.clone();
            let end = invalid_body.len();
            invalid_body[end - 8..].copy_from_slice(&invalid.to_le_bytes());
            let invalid_bytes = declaration("CMillcStruct", 15, &invalid_body);
            assert!(super::mill_dimensions(&ctx, &invalid_bytes)
                .unwrap()
                .is_none());
        }
    }

    #[test]
    fn bounding_box_uses_paired_axis_limits() {
        let bounds = [-0.04_f64, 0.06, -0.03, 0.05, 0.002, 0.019];
        let body: Vec<u8> = bounds.into_iter().flat_map(f64::to_le_bytes).collect();
        let bytes = declaration("MWBoundingBoxGeometry", 1, &body);
        assert_eq!(box_bounds(&bytes), Some(bounds));
        for end in 0..bytes.len() {
            assert_eq!(box_bounds(&bytes[..end]), None);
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
            super::crib(&ctx, &bytes).unwrap(),
            Some((9, "Box".to_owned()))
        );
        for end in 0..bytes.len() {
            assert!(super::crib(&ctx, &bytes[..end]).unwrap().is_none());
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
            super::stock_offsets(&declaration("MWWorkpieceOffset", 1, &body)),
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
            super::machine_label(&ctx, &bytes).unwrap().as_deref(),
            Some("Mill")
        );
    }

    #[test]
    fn class_name_without_a_matching_declaration_is_not_a_record() {
        assert!(declared_body(b"MWBoundingBoxGeometry", "MWBoundingBoxGeometry", 1).is_none());
        assert!(box_bounds(&declaration("MWBoundingBoxGeometry", 2, &[0; 48])).is_none());
    }
}
