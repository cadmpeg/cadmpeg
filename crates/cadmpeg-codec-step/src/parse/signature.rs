// SPDX-License-Identifier: Apache-2.0
//! Structural validation for detached CMS signatures in Part 21.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::parse::ParseError;

enum SigErr {
    Syntax(&'static str),
    Resource(CodecError),
}

impl From<&'static str> for SigErr {
    fn from(message: &'static str) -> Self {
        Self::Syntax(message)
    }
}

impl From<CodecError> for SigErr {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

pub(super) fn decode_payload(
    input: &[u8],
    payload: &Range<usize>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<u8>, ParseError> {
    let mut compact = Vec::new();

    let mut at: usize = payload.start;
    while at < payload.end {
        if input[at].is_ascii_control() || input[at] == b' ' {
            at = at.checked_add(1).ok_or_else(|| ParseError::Syntax {
                offset: payload.start,
                message: "SIGNATURE cursor overflow".into(),
            })?;
            continue;
        }
        if let Some(end) = cadmpeg_ir::part21::lex::print_control_end(input, at) {
            if end <= payload.end {
                at = end;
                continue;
            }
        }
        if let Some(body) = at.checked_add(2) {
            if input.get(at..body) == Some(b"/*") {
                if let Some(end) = input[body..payload.end]
                    .windows(2)
                    .position(|window| window == b"*/")
                {
                    at = body
                        .checked_add(end)
                        .and_then(|pos| pos.checked_add(2))
                        .ok_or_else(|| ParseError::Syntax {
                            offset: payload.start,
                            message: "SIGNATURE cursor overflow".into(),
                        })?;
                    continue;
                }
            }
        }

        compact.push(input[at]);
        at = at.checked_add(1).ok_or_else(|| ParseError::Syntax {
            offset: payload.start,
            message: "SIGNATURE cursor overflow".into(),
        })?;
    }
    let estimate = base64::decoded_len_estimate(compact.len());

    let mut cms = ctx.alloc_filled(estimate, 0_u8, "step_signature_cms_bytes")?;
    let decoded =
        STANDARD
            .decode_slice(&compact, &mut cms)
            .map_err(|error| ParseError::Syntax {
                offset: payload.start,
                message: format!("invalid SIGNATURE Base64 payload: {error}"),
            })?;
    cms.truncate(decoded);
    // SG-04: this is a structural detached-CMS gate. It does not compute the
    // Part 21 alphabet digest, verify a signer key, or apply caller policy;
    // the codec retains an admitted signature as opaque source data.
    validate_detached_cms(&cms, ctx).map_err(|error| match error {
        SigErr::Syntax(message) => ParseError::Syntax {
            offset: payload.start,
            message: format!("invalid detached CMS SIGNATURE payload: {message}"),
        },
        SigErr::Resource(error) => ParseError::Resource(error),
    })?;
    Ok(cms)
}

const CMS_SIGNED_DATA_OID: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];

enum BerLen {
    Definite(usize),
    Indefinite,
}

struct Ber<'a, 'c, 'b> {
    input: &'a [u8],
    at: usize,
    indefinite: bool,
    ctx: &'c DecodeContext<'b>,
}

impl<'a, 'c, 'b> Ber<'a, 'c, 'b> {
    fn new(input: &'a [u8], ctx: &'c DecodeContext<'b>) -> Self {
        Self {
            input,
            at: 0,
            indefinite: false,
            ctx,
        }
    }

    fn is_empty(&self) -> Result<bool, SigErr> {
        if self.at > self.input.len() {
            return Err("BER cursor exceeds input".into());
        }
        if self.indefinite {
            Ok(self.input[self.at..].starts_with(&[0, 0]))
        } else {
            Ok(self.at == self.input.len())
        }
    }

    fn peek_tag(&self) -> Option<u8> {
        self.input.get(self.at).copied()
    }

    fn finish(self) -> Result<usize, SigErr> {
        if !self.is_empty()? {
            return Err("trailing BER value".into());
        }
        if self.indefinite {
            self.at
                .checked_add(2)
                .ok_or_else(|| "BER end-of-contents overflow".into())
        } else {
            Ok(self.at)
        }
    }

    fn consume_bytes(&mut self) -> Result<&'a [u8], SigErr> {
        if self.indefinite {
            return Err("indefinite length on primitive CMS value".into());
        }
        let bytes = self
            .input
            .get(self.at..)
            .ok_or("BER cursor exceeds input")?;
        self.at = self.input.len();
        Ok(bytes)
    }

    fn take_header(&mut self) -> Result<(u8, BerLen), SigErr> {
        let tag = self.take_tag_octet()?;
        let first_length = *self.input.get(self.at).ok_or("missing BER length")?;
        self.at = self.at.checked_add(1).ok_or("BER cursor overflow")?;
        if first_length == 0x80 {
            if tag & 0x20 == 0 {
                return Err("indefinite length on primitive CMS value".into());
            }
            return Ok((tag, BerLen::Indefinite));
        }
        let length = if first_length & 0x80 == 0 {
            usize::from(first_length)
        } else {
            let octets = usize::from(first_length & 0x7f);
            if octets == 0 || octets > std::mem::size_of::<usize>() {
                return Err("unsupported BER length".into());
            }
            let bytes = cadmpeg_core::bytes::take_at_checked(self.input, &mut self.at, octets)
                .map_err(|error| match error {
                    cadmpeg_core::bytes::RangeError::Truncated => "truncated BER length",
                    _ => "BER length overflow",
                })?;
            bytes.iter().try_fold(0usize, |value, byte| {
                value
                    .checked_shl(8)
                    .and_then(|value| value.checked_add(usize::from(*byte)))
                    .ok_or("BER length overflow")
            })?
        };
        Ok((tag, BerLen::Definite(length)))
    }

    fn take_tag_octet(&mut self) -> Result<u8, SigErr> {
        const TAG_OCTET_LIMIT: usize = std::mem::size_of::<usize>() * 8;
        let tag = *self.input.get(self.at).ok_or("missing BER tag")?;
        self.at = self.at.checked_add(1).ok_or("BER cursor overflow")?;
        if tag & 0x1f == 0x1f {
            let mut octets = 0_usize;
            loop {
                let byte = *self.input.get(self.at).ok_or("truncated BER tag")?;
                self.at = self.at.checked_add(1).ok_or("BER cursor overflow")?;
                octets = octets.checked_add(1).ok_or("BER tag is too long")?;
                if octets > TAG_OCTET_LIMIT {
                    return Err("BER tag is too long".into());
                }
                if byte & 0x80 == 0 {
                    break;
                }
            }
        }
        Ok(tag)
    }

    fn with_next<T>(
        &mut self,
        f: impl FnOnce(u8, &mut Ber<'a, 'c, 'b>) -> Result<T, SigErr>,
    ) -> Result<T, SigErr> {
        let _depth = self.ctx.enter_nested("step_signature_ber")?;
        let (tag, len) = self.take_header()?;
        match len {
            BerLen::Definite(length) => {
                let slice = cadmpeg_core::bytes::take_at_checked(self.input, &mut self.at, length)
                    .map_err(|error| match error {
                        cadmpeg_core::bytes::RangeError::Truncated => "truncated BER value",
                        _ => "BER value overflow",
                    })?;
                let mut child = Ber::new(slice, self.ctx);
                let out = f(tag, &mut child)?;
                child.finish()?;
                Ok(out)
            }
            BerLen::Indefinite => {
                let slice = self
                    .input
                    .get(self.at..)
                    .ok_or("BER cursor exceeds input")?;
                let mut child = Ber {
                    input: slice,
                    at: 0,
                    indefinite: true,
                    ctx: self.ctx,
                };
                let out = f(tag, &mut child)?;
                let consumed = child.finish()?;
                self.at = self
                    .at
                    .checked_add(consumed)
                    .ok_or("BER end-of-contents overflow")?;
                Ok(out)
            }
        }
    }

    fn with_tag<T>(
        &mut self,
        expected: u8,
        f: impl FnOnce(&mut Ber<'a, 'c, 'b>) -> Result<T, SigErr>,
    ) -> Result<T, SigErr> {
        self.with_next(|tag, child| {
            if tag != expected {
                return Err("unexpected BER tag".into());
            }
            f(child)
        })
    }

    fn take_bytes_tag(&mut self, expected: u8) -> Result<&'a [u8], SigErr> {
        self.with_tag(expected, Ber::consume_bytes)
    }

    fn skip_next(&mut self) -> Result<(), SigErr> {
        let root = self.ctx.enter_nested("step_signature_ber")?;
        let (_, len) = self.take_header()?;
        match len {
            BerLen::Definite(length) => {
                let end = self.at.checked_add(length).ok_or("BER value overflow")?;
                if end > self.input.len() {
                    return Err("truncated BER value".into());
                }
                self.at = end;
                Ok(())
            }
            BerLen::Indefinite => {
                let mut guards = vec![root];
                while !guards.is_empty() {
                    if self
                        .input
                        .get(self.at..)
                        .is_some_and(|remaining| remaining.starts_with(&[0, 0]))
                    {
                        self.at = self
                            .at
                            .checked_add(2)
                            .ok_or("BER end-of-contents overflow")?;
                        guards.pop();
                        continue;
                    }
                    if self.at >= self.input.len() {
                        return Err("unterminated BER indefinite value".into());
                    }
                    let (_, inner_len) = self.take_header()?;
                    match inner_len {
                        BerLen::Definite(length) => {
                            let end = self.at.checked_add(length).ok_or("BER value overflow")?;
                            if end > self.input.len() {
                                return Err("truncated BER value".into());
                            }
                            self.at = end;
                        }
                        BerLen::Indefinite => {
                            guards.push(self.ctx.enter_nested("step_signature_ber")?);
                        }
                    }
                }
                Ok(())
            }
        }
    }

    fn skip_rest(&mut self) -> Result<(), SigErr> {
        while !self.is_empty()? {
            self.skip_next()?;
        }
        Ok(())
    }
}

fn validate_integer(value: &[u8]) -> Result<(), SigErr> {
    if value.is_empty() {
        return Err("empty CMS integer".into());
    }
    if value.len() > 1
        && ((value[0] == 0 && value[1] & 0x80 == 0) || (value[0] == 0xff && value[1] & 0x80 != 0))
    {
        return Err("non-minimal CMS integer".into());
    }
    Ok(())
}

fn validate_algorithm_identifier(algorithm: &mut Ber<'_, '_, '_>) -> Result<(), SigErr> {
    if algorithm.take_bytes_tag(0x06)?.is_empty() {
        return Err("empty CMS algorithm OID".into());
    }
    if !algorithm.is_empty()? {
        algorithm.skip_next()?;
        if !algorithm.is_empty()? {
            return Err("CMS algorithm identifier has multiple parameters".into());
        }
    }
    Ok(())
}

fn validate_tagged_octet_string(
    tag: u8,
    body: &mut Ber<'_, '_, '_>,
    primitive_tag: u8,
    invalid: &'static str,
) -> Result<(), SigErr> {
    if tag == primitive_tag {
        body.consume_bytes()?;
        Ok(())
    } else if tag == primitive_tag | 0x20 {
        while !body.is_empty()? {
            body.with_next(|chunk_tag, chunk| {
                validate_tagged_octet_string(chunk_tag, chunk, 0x04, "invalid CMS OCTET STRING")
            })?;
        }
        Ok(())
    } else {
        Err(invalid.into())
    }
}

fn validate_sequences(
    members: &mut Ber<'_, '_, '_>,
    empty: &'static str,
    validate: fn(&mut Ber<'_, '_, '_>) -> Result<(), SigErr>,
) -> Result<(), SigErr> {
    if members.is_empty()? {
        return Err(empty.into());
    }
    while !members.is_empty()? {
        members.with_tag(0x30, validate)?;
    }
    Ok(())
}

fn validate_signer_identifier(tag: u8, body: &mut Ber<'_, '_, '_>) -> Result<(), SigErr> {
    match tag {
        0x30 => {
            body.with_tag(0x30, Ber::skip_rest)?;
            validate_integer(body.take_bytes_tag(0x02)?)
        }
        0x80 | 0xa0 => {
            validate_tagged_octet_string(tag, body, 0x80, "invalid CMS subject key identifier")
        }
        _ => Err("invalid CMS signer identifier".into()),
    }
}

fn validate_signer_info(signer: &mut Ber<'_, '_, '_>) -> Result<(), SigErr> {
    validate_integer(signer.take_bytes_tag(0x02)?)?;
    signer.with_next(validate_signer_identifier)?;
    signer.with_tag(0x30, validate_algorithm_identifier)?;
    if signer.peek_tag() == Some(0xa0) {
        signer.skip_next()?;
    }
    signer.with_tag(0x30, validate_algorithm_identifier)?;
    signer.with_next(|tag, body| {
        validate_tagged_octet_string(tag, body, 0x04, "invalid CMS OCTET STRING")
    })?;
    if signer.peek_tag() == Some(0xa1) {
        signer.skip_next()?;
    }
    Ok(())
}

fn validate_detached_cms(input: &[u8], ctx: &DecodeContext<'_>) -> Result<(), SigErr> {
    let mut root = Ber::new(input, ctx);
    root.with_tag(0x30, |content_info| {
        if content_info.take_bytes_tag(0x06)? != CMS_SIGNED_DATA_OID {
            return Err("CMS content type is not signedData".into());
        }
        content_info.with_tag(0xa0, |wrapper| {
            wrapper.with_tag(0x30, |signed_data| {
                validate_integer(signed_data.take_bytes_tag(0x02)?)?;
                signed_data.with_tag(0x31, |digests| {
                    validate_sequences(
                        digests,
                        "CMS SignedData has no digest algorithm",
                        validate_algorithm_identifier,
                    )
                })?;
                signed_data.with_tag(0x30, |encap_content_info| {
                    encap_content_info.take_bytes_tag(0x06)?;
                    if !encap_content_info.is_empty()? {
                        return Err("CMS SignedData is not detached".into());
                    }
                    Ok(())
                })?;

                let mut optional_stage = 0;
                while !signed_data.is_empty()? {
                    let done = signed_data.with_next(|tag, body| match tag {
                        0xa0 | 0xa1 => {
                            let stage = if tag == 0xa0 { 1 } else { 2 };
                            if stage <= optional_stage {
                                return Err("CMS optional fields are out of order".into());
                            }
                            optional_stage = stage;
                            body.skip_rest()?;
                            Ok(false)
                        }
                        0x31 => {
                            validate_sequences(
                                body,
                                "CMS SignedData has no signer",
                                validate_signer_info,
                            )?;
                            Ok(true)
                        }
                        _ => Err("unexpected CMS SignedData field".into()),
                    })?;
                    if done {
                        return Ok(());
                    }
                }
                Err("CMS SignedData has no signer set".into())
            })
        })
    })?;
    root.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests;
