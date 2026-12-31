// SPDX-License-Identifier: Apache-2.0
use super::{parse_value, Parse, Shape, ValueKind, PMI_PARSE_WORK_PER_PAYLOAD_BYTE};
use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use rmp::Marker;

struct FieldSpan {
    start: usize,
    data_offset: usize,
    is_bool: bool,
}

fn dimension_field(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    offset: u64,
    field: &str,
) -> Result<FieldSpan, CodecError> {
    let invalid = || {
        CodecError::malformed(format_args!(
            "DimSemData {field} has an invalid patch field"
        ))
    };
    let mut cursor = usize::try_from(offset).map_err(|_| invalid())?;
    let work_limit = payload
        .len()
        .checked_mul(PMI_PARSE_WORK_PER_PAYLOAD_BYTE)
        .ok_or_else(invalid)?;
    let work = WorkBudget::new(work_limit);
    let parse = Parse {
        shape: Shape::Record,
        work: &work,
    };
    let outer = parse_value(ctx, payload, &mut cursor, 0, parse)?.ok_or_else(invalid)?;
    let ValueKind::Map(outer) = outer.kind else {
        return Err(invalid());
    };
    let ValueKind::Array { first, .. } = &outer.get("dimItems").ok_or_else(invalid)?.kind else {
        return Err(invalid());
    };
    let ValueKind::Map(item) = &first.as_deref().ok_or_else(invalid)?.kind else {
        return Err(invalid());
    };
    let value = item.get(field).ok_or_else(invalid)?;
    Ok(FieldSpan {
        start: value.start,
        data_offset: value.data_offset,
        is_bool: matches!(value.kind, ValueKind::Bool(_)),
    })
}

pub(super) fn write_f64(
    payload: &mut [u8],
    offset: u64,
    value: f64,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let invalid = || CodecError::malformed("DimSemData value has an invalid f64 patch slot");
    let field = dimension_field(ctx, payload, offset, "value")?;
    if payload.get(field.start) != Some(&Marker::F64.to_u8()) {
        return Err(invalid());
    }
    cadmpeg_core::bytes::overwrite(payload, field.data_offset, &value.to_be_bytes())
        .map_err(|_| invalid())
}

pub(super) fn write_bool(
    payload: &mut [u8],
    offset: u64,
    name: &str,
    value: bool,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let invalid = || {
        CodecError::malformed(format_args!(
            "DimSemData {name} has an invalid boolean patch slot"
        ))
    };
    let field = dimension_field(ctx, payload, offset, name)?;
    if !field.is_bool {
        return Err(invalid());
    }
    cadmpeg_core::bytes::overwrite(
        payload,
        field.data_offset,
        &[if value { 0xc3 } else { 0xc2 }],
    )
    .map_err(|_| invalid())
}

pub(super) fn write_i64(
    payload: &mut [u8],
    offset: u64,
    name: &str,
    value: i64,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let invalid_slot = || {
        CodecError::malformed(format_args!(
            "DimSemData {name} has an invalid integer patch slot"
        ))
    };
    let invalid_value =
        || CodecError::malformed("DimSemData valPrecision exceeds its integer encoding");
    let field = dimension_field(ctx, payload, offset, name)?;
    let marker = Marker::from_u8(*payload.get(field.start).ok_or_else(invalid_slot)?);
    macro_rules! encode {
        ($ty:ty) => {
            <$ty>::try_from(value)
                .map_err(|_| invalid_value())?
                .to_be_bytes()
        };
    }
    let result = match marker {
        Marker::FixPos(_) | Marker::FixNeg(_) => {
            if !(-32..=127).contains(&value) {
                return Err(invalid_value());
            }
            let byte = i8::try_from(value)
                .map_err(|_| invalid_value())?
                .cast_unsigned();
            cadmpeg_core::bytes::overwrite(payload, field.data_offset, &[byte])
        }
        Marker::U8 => cadmpeg_core::bytes::overwrite(payload, field.data_offset, &encode!(u8)),
        Marker::U16 => cadmpeg_core::bytes::overwrite(payload, field.data_offset, &encode!(u16)),
        Marker::U32 => cadmpeg_core::bytes::overwrite(payload, field.data_offset, &encode!(u32)),
        Marker::U64 => cadmpeg_core::bytes::overwrite(payload, field.data_offset, &encode!(u64)),
        Marker::I8 => cadmpeg_core::bytes::overwrite(payload, field.data_offset, &encode!(i8)),
        Marker::I16 => cadmpeg_core::bytes::overwrite(payload, field.data_offset, &encode!(i16)),
        Marker::I32 => cadmpeg_core::bytes::overwrite(payload, field.data_offset, &encode!(i32)),
        Marker::I64 => {
            cadmpeg_core::bytes::overwrite(payload, field.data_offset, &value.to_be_bytes())
        }
        _ => return Err(invalid_slot()),
    };
    result.map_err(|_| invalid_slot())
}

#[cfg(test)]
pub(super) fn field_offset(payload: &[u8], offset: u64, field: &str) -> Result<usize, CodecError> {
    dimension_field(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        payload,
        offset,
        field,
    )
    .map(|value| value.data_offset)
}
