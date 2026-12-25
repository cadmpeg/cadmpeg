// SPDX-License-Identifier: Apache-2.0
//! Text reads shared by Design record decoders.

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

pub(in crate::design::decode) fn class_tag_from_view(
    value: &str,
) -> Result<cadmpeg_f3d_native::records::references::DesignClassTag, String> {
    if value.len() != 3 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("class_tag must contain three ASCII digits".into());
    }
    cadmpeg_f3d_native::records::references::DesignClassTag::try_from(value.to_owned())
}

pub(in crate::design::decode) fn design_record_id(
    stream: &str,
    suffix: &'static str,
    offset: u64,
) -> String {
    format!(
        "{}{suffix}{offset}",
        cadmpeg_f3d_native::ids::native_scope(stream)
    )
}

pub(in crate::design::decode) fn fixed_guid_ascii(
    bytes: &[u8],
    count_at: usize,
) -> Option<([u8; 36], usize)> {
    (View::u32_le_at(bytes, count_at)? == 36).then_some(())?;
    let start = count_at.checked_add(4)?;
    let end = start.checked_add(72)?;
    let mut guid = [0; 36];
    for (slot, unit) in guid.iter_mut().zip(bytes.get(start..end)?.chunks_exact(2)) {
        if unit[1] != 0 || !(unit[0].is_ascii_alphanumeric() || matches!(unit[0], b'-' | b'_')) {
            return None;
        }
        *slot = unit[0];
    }
    Some((guid, end))
}

pub(in crate::design::decode) fn unbraced_guid(
    text: String,
    units_at: usize,
) -> Option<(String, usize)> {
    match text
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        Some(inner) if inner.len() == 36 => Some((inner.to_owned(), units_at.checked_add(2)?)),
        Some(_) => None,
        None => Some((text, units_at)),
    }
}

pub(in crate::design::decode) fn fixed_relaxed_guid_text(
    bytes: &[u8],
    count_at: usize,
) -> Result<
    Option<(
        cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
        usize,
    )>,
    CodecError,
> {
    let Some((guid, end)) = fixed_guid_ascii(bytes, count_at) else {
        return Ok(None);
    };
    let guid = std::str::from_utf8(&guid)
        .map_err(|_| CodecError::malformed("validated F3D relaxed GUID is not ASCII"))?;
    let text = guid.to_owned();
    let value = cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(text)
        .map_err(CodecError::malformed)?;
    Ok(Some((value, end)))
}

/// Read an LP-UTF16 occurrence key: a positive decimal key or an exact
/// 36-code-unit relaxed GUID.
pub(in crate::design::decode) fn occurrence_key_text(
    bytes: &[u8],
    count_at: usize,
) -> Result<
    Option<(
        cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey,
        usize,
    )>,
    CodecError,
> {
    if let Some((key, end)) = cadmpeg_f3d_native::bytes::lp_utf16_bounded(bytes, count_at, 1..=9) {
        if cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey::is_decimal_key(&key) {
            let key = cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey::try_from(key)
                .map_err(CodecError::malformed)?;
            return Ok(Some((key, end)));
        }
    }
    Ok(fixed_relaxed_guid_text(bytes, count_at)?.map(|(guid, end)| (guid.into(), end)))
}

pub(in crate::design::decode) fn fixed_guid_end(bytes: &[u8], count_at: usize) -> Option<usize> {
    fixed_guid_ascii(bytes, count_at).map(|(_, end)| end)
}

pub(in crate::design::decode) fn relaxed_guid_end(bytes: &[u8], count_at: usize) -> Option<usize> {
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    if !(36..=38).contains(&count) {
        return None;
    }
    let start = count_at.checked_add(4)?;
    let end = start.checked_add(count.checked_mul(2)?)?;
    bytes
        .get(start..end)?
        .chunks_exact(2)
        .all(|unit| {
            unit[1] == 0 && (unit[0].is_ascii_alphanumeric() || matches!(unit[0], b'-' | b'_'))
        })
        .then_some(end)
}

pub(in crate::design::decode) fn fixed_utf16_ascii_eq(
    bytes: &[u8],
    count_at: usize,
    expected: &str,
) -> Option<usize> {
    if !expected.is_ascii()
        || usize::try_from(View::u32_le_at(bytes, count_at)?).ok()? != expected.len()
    {
        return None;
    }
    let start = count_at.checked_add(4)?;
    let end = start.checked_add(expected.len().checked_mul(2)?)?;
    bytes
        .get(start..end)?
        .chunks_exact(2)
        .zip(expected.bytes())
        .all(|(unit, expected_byte)| unit == [expected_byte, 0])
        .then_some(end)
}

#[cfg(test)]
mod tests {
    use super::relaxed_guid_end;
    use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;

    #[test]
    fn relaxed_guid_scan_matches_owned_validation_at_each_admitted_length() {
        for value in [
            "00000000-0000-0000-0000-000000000000",
            "00000000-0000-0000-0000-000000000000A",
            "00000000-0000-0000-0000-000000000000AB",
            "00000000-0000-0000-0000-000000000000ABC",
            "00000000-0000-0000-0000-00000000000!",
        ] {
            let mut bytes = Vec::new();
            crate::test_support::lp_utf16(&mut bytes, value);
            let owned = cadmpeg_f3d_native::bytes::lp_utf16_bounded(&bytes, 0, 1..=256).and_then(
                |(value, end)| cadmpeg_f3d_native::bytes::is_guid_relaxed(&value).then_some(end),
            );
            assert_eq!(relaxed_guid_end(&bytes, 0), owned);
        }
    }

    #[test]
    fn borrowed_ascii_reader_matches_owned_reader() {
        let fields: [&[u8]; 6] = [b"", b"123", b"EntityGenesis", b"a-b_", b"\0", b"\x80"];
        for field in fields {
            let mut bytes = u32::try_from(field.len()).unwrap().to_le_bytes().to_vec();
            bytes.extend_from_slice(field);
            for bounds in [0..=2000, 3..=3] {
                let predicates: [fn(&u8) -> bool; 2] = [u8::is_ascii_graphic, u8::is_ascii_digit];
                for allowed in predicates {
                    let original =
                        cadmpeg_f3d_native::bytes::lp_ascii_strict(&bytes, 0, bounds.clone())
                            .filter(|(text, _)| text.as_bytes().iter().all(allowed));
                    let borrowed = lp_ascii_filtered_view(&bytes, 0, bounds.clone(), allowed);
                    assert_eq!(borrowed, original);
                    bytes.pop();
                    assert_eq!(
                        lp_ascii_filtered_view(&bytes, 0, bounds.clone(), allowed),
                        None
                    );
                    bytes.push(*field.last().unwrap_or(&0));
                }
            }
        }
    }
}
