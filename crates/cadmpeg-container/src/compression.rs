// SPDX-License-Identifier: Apache-2.0
//! Compression helpers shared by container codecs.

use std::io::Read;

use cadmpeg_core::decode::{DecodeContext, ExpandSpec, ExpandWriter, View};
use cadmpeg_core::CodecError;
use flate2::bufread::MultiGzDecoder;
use flate2::read::DeflateDecoder;
use flate2::{Decompress, FlushDecompress, Status};

const INFLATE_CHUNK: usize = 8192;
const OUTPUT_CHUNK: usize = 16 * 1024;
/// The most bytes that a detection probe reads or expands to judge a stream.
pub(crate) const PROBE_BYTES: usize = 4096;

/// Inflates one zlib member that starts at `source`.
///
/// `source` may extend past the member. The walk stops at zlib `StreamEnd` and
/// returns the expanded view plus the compressed byte count consumed.
/// `spec` is charged through [`DecodeContext::begin_expand`].
pub fn inflate_zlib_member<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'_>,
    spec: ExpandSpec,
) -> Result<(View<'a>, usize), CodecError> {
    let (writer, consumed) = inflate_zlib_writer(ctx, source, spec)?;
    Ok((writer.finalize()?, consumed))
}

/// Inflates one zlib member into an owned buffer without copying arena output.
pub fn inflate_zlib_member_owned(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    spec: ExpandSpec,
) -> Result<(Vec<u8>, usize), CodecError> {
    let (writer, consumed) = inflate_zlib_writer(ctx, source, spec)?;
    Ok((writer.finalize_owned()?, consumed))
}

fn inflate_zlib_writer<'ctx, 'a>(
    ctx: &'ctx DecodeContext<'a>,
    source: View<'_>,
    spec: ExpandSpec,
) -> Result<(ExpandWriter<'ctx, 'a>, usize), CodecError> {
    let mut writer = ctx.begin_expand(spec)?;
    let consumed = inflate_zlib_stream(source.window(), |chunk| writer.write(chunk))?;
    Ok((writer, consumed))
}

fn inflate_zlib_stream(
    input: &[u8],
    mut write: impl FnMut(&[u8]) -> Result<(), CodecError>,
) -> Result<usize, CodecError> {
    let mut decoder = Decompress::new(true);
    let mut chunk = [0_u8; INFLATE_CHUNK];
    let mut source_offset = 0usize;
    loop {
        let before_in = decoder.total_in();
        let before_out = decoder.total_out();
        let source_end = source_offset
            .checked_add(INFLATE_CHUNK)
            .ok_or_else(|| CodecError::Malformed("zlib input overflow".into()))?
            .min(input.len());
        let status = decoder
            .decompress(
                &input[source_offset..source_end],
                &mut chunk,
                FlushDecompress::None,
            )
            .map_err(|error| CodecError::malformed(format_args!("invalid zlib member: {error}")))?;
        let consumed = usize::try_from(decoder.total_in() - before_in)
            .map_err(|_| CodecError::Malformed("zlib input overflow".into()))?;
        source_offset = source_offset
            .checked_add(consumed)
            .ok_or_else(|| CodecError::Malformed("zlib input overflow".into()))?;
        let produced = usize::try_from(decoder.total_out() - before_out)
            .map_err(|_| CodecError::Malformed("zlib output overflow".into()))?;
        write(&chunk[..produced])?;
        if status == Status::StreamEnd {
            break;
        }
        if consumed == 0 && produced == 0 {
            return Err(CodecError::Malformed("truncated zlib member".into()));
        }
    }
    Ok(source_offset)
}

const DCL_LITERAL_RUNS: [u8; 98] = [
    11, 124, 8, 7, 28, 7, 188, 13, 76, 4, 10, 8, 12, 10, 12, 10, 8, 23, 8, 9, 7, 6, 7, 8, 7, 6, 55,
    8, 23, 24, 12, 11, 7, 9, 11, 12, 6, 7, 22, 5, 7, 24, 6, 11, 9, 6, 7, 22, 7, 11, 38, 7, 9, 8,
    25, 11, 8, 11, 9, 12, 8, 12, 5, 38, 5, 38, 5, 11, 7, 5, 6, 21, 6, 10, 53, 8, 7, 24, 10, 27, 44,
    253, 253, 253, 252, 252, 252, 13, 12, 45, 12, 45, 12, 61, 12, 45, 44, 173,
];
const DCL_LENGTH_RUNS: [u8; 6] = [2, 35, 36, 53, 38, 23];
const DCL_DISTANCE_RUNS: [u8; 7] = [2, 20, 53, 230, 247, 151, 248];
const DCL_LENGTH_BASE: [u16; 16] = [3, 2, 4, 5, 6, 7, 8, 9, 10, 12, 16, 24, 40, 72, 136, 264];
const DCL_LENGTH_EXTRA: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
const DCL_END_LENGTH: u16 = 519;
const DCL_MAX_CODE_BITS: usize = 13;
const DCL_WINDOW: usize = 4096;

/// Explodes one PKWARE Data Compression Library "implode" member that starts
/// at `source`.
///
/// The member is a literal-mode byte (`0` stores each literal in 8 bits, `1`
/// codes literals with the fixed literal code), a dictionary-size byte (`4`,
/// `5` or `6`: a 1, 2 or 4 KiB window), and an LSB-first bit stream of
/// literals and copies that ends at the copy length 519. `source` may extend
/// past the member. The output is charged as [`ExpandSpec::Unknown`] through
/// [`DecodeContext::begin_expand`].
pub fn explode_dcl_owned(ctx: &DecodeContext<'_>, source: View<'_>) -> Result<Vec<u8>, CodecError> {
    let mut bits = DclBits::new(source.window());
    let literal_mode = bits.take(8)?;
    if literal_mode > 1 {
        return Err(CodecError::malformed(format_args!(
            "DCL implode header names literal mode {literal_mode}"
        )));
    }
    let dictionary = bits.take(8)?;
    if !(4..=6).contains(&dictionary) {
        return Err(CodecError::malformed(format_args!(
            "DCL implode header names dictionary code {dictionary}"
        )));
    }
    let literals = (literal_mode == 1).then(|| DclCode::new(&DCL_LITERAL_RUNS));
    let lengths = DclCode::new(&DCL_LENGTH_RUNS);
    let distances = DclCode::new(&DCL_DISTANCE_RUNS);
    let mut output = DclOutput::new(ctx.begin_expand(ExpandSpec::Unknown)?);
    loop {
        if bits.take(1)? == 0 {
            let literal = match &literals {
                Some(code) => code.decode(&mut bits)?,
                None => bits.take(8)?,
            };
            output.push(literal)?;
            continue;
        }
        let symbol = usize::from(lengths.decode(&mut bits)?);
        let length = DCL_LENGTH_BASE[symbol] + u16::from(bits.take(DCL_LENGTH_EXTRA[symbol])?);
        if length == DCL_END_LENGTH {
            break;
        }
        let low_bits = if length == 2 { 2 } else { dictionary };
        let distance = (usize::from(distances.decode(&mut bits)?) << low_bits)
            + usize::from(bits.take(low_bits)?)
            + 1;
        output.copy(distance, usize::from(length))?;
    }
    output.finish()
}

struct DclBits<'a> {
    input: &'a [u8],
    position: usize,
}

impl<'a> DclBits<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self { input, position: 0 }
    }

    fn take(&mut self, need: u8) -> Result<u8, CodecError> {
        let mut value = 0;
        for shift in 0..need {
            let byte = self
                .input
                .get(self.position / 8)
                .ok_or_else(|| CodecError::Malformed("truncated DCL implode member".into()))?;
            value |= ((byte >> (self.position % 8)) & 1) << shift;
            self.position += 1;
        }
        Ok(value)
    }
}

struct DclCode {
    counts: [u16; DCL_MAX_CODE_BITS + 1],
    symbols: [u8; 256],
}

impl DclCode {
    fn new(runs: &[u8]) -> Self {
        let mut lengths = [0_u8; 256];
        let mut symbol_count = 0;
        for &run in runs {
            for _ in 0..=run >> 4 {
                lengths[symbol_count] = run & 15;
                symbol_count += 1;
            }
        }
        let lengths = &lengths[..symbol_count];
        let mut counts = [0_u16; DCL_MAX_CODE_BITS + 1];
        for &length in lengths {
            counts[usize::from(length)] += 1;
        }
        let mut offsets = [0_u16; DCL_MAX_CODE_BITS + 1];
        let mut next = 0;
        for (offset, &count) in offsets.iter_mut().zip(&counts).skip(1) {
            *offset = next;
            next += count;
        }
        let mut symbols = [0_u8; 256];
        for (symbol, &length) in (0..=u8::MAX).zip(lengths) {
            let slot = &mut offsets[usize::from(length)];
            symbols[usize::from(*slot)] = symbol;
            *slot += 1;
        }
        Self { counts, symbols }
    }

    fn decode(&self, bits: &mut DclBits<'_>) -> Result<u8, CodecError> {
        let mut code = 0_u16;
        let mut first = 0_u16;
        let mut index = 0_u16;
        for &count in &self.counts[1..] {
            code |= u16::from(bits.take(1)? ^ 1);
            if code < first + count {
                return Ok(self.symbols[usize::from(index + code - first)]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(CodecError::Malformed(
            "DCL code names no symbol of its table".into(),
        ))
    }
}

struct DclOutput<'ctx, 'a> {
    writer: ExpandWriter<'ctx, 'a>,
    window: [u8; DCL_WINDOW],
    pending: [u8; INFLATE_CHUNK],
    pending_len: usize,
    produced: usize,
}

impl<'ctx, 'a> DclOutput<'ctx, 'a> {
    fn new(writer: ExpandWriter<'ctx, 'a>) -> Self {
        Self {
            writer,
            window: [0; DCL_WINDOW],
            pending: [0; INFLATE_CHUNK],
            pending_len: 0,
            produced: 0,
        }
    }

    fn push(&mut self, byte: u8) -> Result<(), CodecError> {
        self.window[self.produced % DCL_WINDOW] = byte;
        self.produced += 1;
        self.pending[self.pending_len] = byte;
        self.pending_len += 1;
        if self.pending_len == INFLATE_CHUNK {
            self.writer.write(&self.pending)?;
            self.pending_len = 0;
        }
        Ok(())
    }

    fn copy(&mut self, distance: usize, length: usize) -> Result<(), CodecError> {
        if distance > self.produced {
            return Err(CodecError::malformed(format_args!(
                "DCL copy distance {distance} reaches before the start of the {}-byte output",
                self.produced
            )));
        }
        for _ in 0..length {
            self.push(self.window[(self.produced - distance) % DCL_WINDOW])?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<u8>, CodecError> {
        self.writer.write(&self.pending[..self.pending_len])?;
        self.writer.finalize_owned()
    }
}

/// Why an exact zlib member inflation failed.
#[derive(Debug)]
pub enum ExactZlibError {
    /// A decode resource ceiling refused the expansion.
    ResourceLimit(cadmpeg_core::decode::ResourceLimit),
    /// The bytes do not decode as a valid zlib member of the stated length.
    Invalid(CodecError),
    /// A valid zlib member ended before the end of its declared span.
    Trailing {
        /// Declared compressed span length in bytes.
        declared: usize,
        /// Compressed bytes consumed by the zlib member.
        actual: usize,
    },
}

impl ExactZlibError {
    /// Converts this failure into the flat [`CodecError`] reported when
    /// trailing-length detail is not needed.
    pub fn into_codec_error(self) -> CodecError {
        match self {
            Self::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
            Self::Invalid(error) => error,
            Self::Trailing { .. } => {
                CodecError::Malformed("zlib member does not exhaust its declared input".into())
            }
        }
    }
}

fn classify_zlib_error(error: CodecError) -> ExactZlibError {
    match error {
        CodecError::ResourceLimit(limit) => ExactZlibError::ResourceLimit(limit),
        other => ExactZlibError::Invalid(other),
    }
}

/// Inflates the one zlib member that fills `source`, reporting typed failure
/// causes including declared and consumed lengths when trailing bytes remain.
pub fn inflate_zlib_exact_checked<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'_>,
    spec: ExpandSpec,
) -> Result<View<'a>, ExactZlibError> {
    let declared = source.window().len();
    let (writer, consumed) = inflate_zlib_writer(ctx, source, spec).map_err(classify_zlib_error)?;
    let view = writer.finalize().map_err(classify_zlib_error)?;
    if consumed != declared {
        return Err(ExactZlibError::Trailing {
            declared,
            actual: consumed,
        });
    }
    Ok(view)
}

/// [`inflate_zlib_exact_checked`] into an owned buffer.
pub fn inflate_zlib_exact_owned_checked(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    spec: ExpandSpec,
) -> Result<Vec<u8>, ExactZlibError> {
    let declared = source.window().len();
    let (writer, consumed) = inflate_zlib_writer(ctx, source, spec).map_err(classify_zlib_error)?;
    let output = writer.finalize_owned().map_err(classify_zlib_error)?;
    if consumed != declared {
        return Err(ExactZlibError::Trailing {
            declared,
            actual: consumed,
        });
    }
    Ok(output)
}

/// Inflates the one zlib member that fills `bytes` without a decode context,
/// capping expanded output at `limit` bytes and checking `expected` when
/// stated.
pub fn inflate_zlib_exact_capped(
    bytes: &[u8],
    expected: Option<usize>,
    limit: usize,
) -> Result<Vec<u8>, ExactZlibError> {
    use cadmpeg_core::decode::{u64_from_index, LimitScope, ResourceDimension, ResourceLimit};

    let limit_error = |used: usize, additional: usize| {
        CodecError::ResourceLimit(
            ResourceLimit::budget_exceeded(
                ResourceDimension::DecompressedBytes,
                u64_from_index(limit),
                u64_from_index(used),
                u64_from_index(additional),
                "capped zlib inflation",
            )
            .with_scope(LimitScope::Part),
        )
    };
    if let Some(expected) = expected.filter(|&expected| expected > limit) {
        return Err(classify_zlib_error(limit_error(0, expected)));
    }
    let mut output = Vec::new();
    let consumed = inflate_zlib_stream(bytes, |chunk| {
        if output
            .len()
            .checked_add(chunk.len())
            .is_none_or(|next| next > limit)
        {
            return Err(limit_error(output.len(), chunk.len()));
        }
        output.extend_from_slice(chunk);
        Ok(())
    })
    .map_err(classify_zlib_error)?;
    if let Some(expected) = expected.filter(|&expected| output.len() != expected) {
        return Err(ExactZlibError::Invalid(CodecError::malformed(
            format_args!(
                "zlib member expanded to {} bytes, expected {expected}",
                output.len()
            ),
        )));
    }
    if consumed != bytes.len() {
        return Err(ExactZlibError::Trailing {
            declared: bytes.len(),
            actual: consumed,
        });
    }
    Ok(output)
}

/// Inflates the one zlib member that fills `source`. Truncation and bytes after
/// the member's end are errors. `spec` is the stated expanded size, if any.
pub fn inflate_zlib_exact<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'_>,
    spec: ExpandSpec,
) -> Result<View<'a>, CodecError> {
    inflate_zlib_exact_checked(ctx, source, spec).map_err(ExactZlibError::into_codec_error)
}

/// [`inflate_zlib_exact`] into an owned buffer.
pub fn inflate_zlib_exact_owned(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    spec: ExpandSpec,
) -> Result<Vec<u8>, CodecError> {
    inflate_zlib_exact_owned_checked(ctx, source, spec).map_err(ExactZlibError::into_codec_error)
}

/// Inflates exactly one Zstandard data frame through the shared bounded decoder.
/// Rejects skippable frames, concatenated frames, truncation and trailing input.
pub fn inflate_zstd_exact<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<View<'a>, CodecError> {
    match cadmpeg_core::decode::zstd::data_frame_len(source)? {
        Some(length) if length == source.window().len() => {}
        Some(_) => {
            return Err(CodecError::Malformed(
                "Zstandard frame does not exhaust its declared input".into(),
            ))
        }
        None => {
            return Err(CodecError::Malformed(
                "expected one Zstandard data frame".into(),
            ))
        }
    }
    zstd_writer(ctx, source, ExpandSpec::Unknown)?.finalize()
}

pub(crate) fn zstd_writer<'ctx, 'a>(
    ctx: &'ctx DecodeContext<'a>,
    source: View<'a>,
    spec: ExpandSpec,
) -> Result<ExpandWriter<'ctx, 'a>, CodecError> {
    let mut decoder = ctx.open_zstd(source)?;
    let mut writer = ctx.begin_expand(spec)?;
    write_chunks(&mut writer, |chunk| decoder.read_chunk(chunk))?;
    Ok(writer)
}

pub(crate) fn write_chunks(
    writer: &mut ExpandWriter<'_, '_>,
    mut read_chunk: impl FnMut(&mut [u8]) -> Result<usize, CodecError>,
) -> Result<(), CodecError> {
    let mut chunk = [0_u8; OUTPUT_CHUNK];
    loop {
        let read = read_chunk(&mut chunk)?;
        if read == 0 {
            return Ok(());
        }
        writer.write(&chunk[..read])?;
    }
}

/// Inflates a raw-DEFLATE member that occupies all of `source`.
///
/// `spec` is charged through [`DecodeContext::begin_expand`].
pub fn inflate_deflate<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'_>,
    spec: ExpandSpec,
) -> Result<View<'a>, CodecError> {
    whole_deflate_writer(ctx, source, spec)?.finalize()
}

/// Inflates a raw-DEFLATE member into an owned buffer without copying arena output.
pub fn inflate_deflate_owned(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    spec: ExpandSpec,
) -> Result<Vec<u8>, CodecError> {
    whole_deflate_writer(ctx, source, spec)?.finalize_owned()
}

fn whole_deflate_writer<'ctx, 'a>(
    ctx: &'ctx DecodeContext<'a>,
    source: View<'_>,
    spec: ExpandSpec,
) -> Result<ExpandWriter<'ctx, 'a>, CodecError> {
    let (writer, exhausted) = deflate_writer(ctx, source, spec, |error| {
        CodecError::malformed(format_args!("invalid raw-DEFLATE member: {error}"))
    })?;
    if !exhausted {
        return Err(CodecError::Malformed(
            "raw-DEFLATE member does not exhaust its declared input".into(),
        ));
    }
    Ok(writer)
}

/// The expansion of the raw-DEFLATE member that starts at `source`, and
/// whether it ends at the end of `source`. `invalid` states a stream error.
pub(crate) fn deflate_writer<'ctx, 'a>(
    ctx: &'ctx DecodeContext<'a>,
    source: View<'_>,
    spec: ExpandSpec,
    invalid: impl Fn(std::io::Error) -> CodecError,
) -> Result<(ExpandWriter<'ctx, 'a>, bool), CodecError> {
    let mut decoder = DeflateDecoder::new(source.window());
    let mut writer = ctx.begin_expand(spec)?;
    write_chunks(&mut writer, |chunk| decoder.read(chunk).map_err(&invalid))?;
    let whole = cadmpeg_core::decode::u64_from_index(source.window().len());
    Ok((writer, decoder.total_in() == whole))
}

/// Whether `source` starts with the GZIP signature
/// ([RFC 1952](https://www.rfc-editor.org/rfc/rfc1952)).
pub fn is_gzip(source: &[u8]) -> bool {
    source.starts_with(&[0x1f, 0x8b])
}

/// The first expanded bytes of the GZIP stream that starts at `source`, for
/// detection. `source` can end inside the stream. Bytes that start no GZIP
/// stream expand to nothing.
pub fn gzip_start(source: &[u8]) -> Vec<u8> {
    let mut decoder = MultiGzDecoder::new(source);
    let mut start = [0_u8; PROBE_BYTES];
    let mut filled = 0;
    while let Ok(read @ 1..) = decoder.read(&mut start[filled..]) {
        filled += read;
    }
    start[..filled].to_vec()
}

/// Expands the GZIP members that fill `source`. A header or trailer that does
/// not match, truncation, and bytes after the last member are errors.
///
/// The output is charged as [`ExpandSpec::Unknown`] through
/// [`DecodeContext::begin_expand`].
pub fn inflate_gzip<'a>(ctx: &DecodeContext<'a>, source: View<'_>) -> Result<View<'a>, CodecError> {
    let mut decoder = MultiGzDecoder::new(source.window());
    let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
    write_chunks(&mut writer, |chunk| {
        decoder
            .read(chunk)
            .map_err(|error| CodecError::malformed(format_args!("invalid GZIP stream: {error}")))
    })?;
    writer.finalize()
}

/// Expands one ZIP member stored as Zstandard (method 93) into an owned buffer.
///
/// For a caller that reads members through `zip`: the workspace builds `zip`
/// without its `zstd` feature (a libzstd binding), so `zip` cannot expand
/// method 93 and the member is read as stored, through `by_index_raw`, and
/// expanded here by `cadmpeg-core`'s decoder, the one [`crate::ArchiveSnapshot`]
/// uses. The output is held to `spec` and to the member's `crc32`, the checks
/// `zip` makes on a member it expands itself.
///
/// `stored` is copied into `ctx` first, so the caller's buffer need not be
/// one of `ctx`'s views.
pub fn expand_zstd_member_owned(
    ctx: &DecodeContext<'_>,
    stored: &[u8],
    spec: ExpandSpec,
    crc32: u32,
) -> Result<Vec<u8>, CodecError> {
    let mut source = ctx.begin_expand(ExpandSpec::Exact(cadmpeg_core::decode::u64_from_index(
        stored.len(),
    )))?;
    source.write(stored)?;
    let bytes = zstd_writer(ctx, source.finalize()?, spec)?.finalize_owned()?;
    if crc32fast::hash(&bytes) != crc32 {
        return Err(CodecError::Malformed(
            "Zstandard ZIP member fails its CRC-32".into(),
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use cadmpeg_core::decode::{
        DecodeArena, DecodeContext, DecodePolicy, ExpandSpec, ResourceDimension, View,
    };
    use cadmpeg_core::CodecError;
    use flate2::{write::DeflateEncoder, write::ZlibEncoder, Compression};

    use super::{
        expand_zstd_member_owned, inflate_deflate, inflate_deflate_owned, inflate_zlib_exact,
        inflate_zlib_exact_capped, inflate_zlib_exact_checked, inflate_zlib_exact_owned,
        inflate_zlib_exact_owned_checked, inflate_zlib_member, inflate_zlib_member_owned,
        ExactZlibError,
    };

    mod chunks;
    mod explode;
    mod gzip;
    mod zstd;

    fn zlib_of(payload: &[u8]) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(payload).expect("write test member");
        encoder.finish().expect("finish test member")
    }

    fn deflate_of(payload: &[u8]) -> Vec<u8> {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(payload).expect("write test member");
        encoder.finish().expect("finish test member")
    }

    fn with_root(
        input: &[u8],
        policy: &DecodePolicy,
        test: impl FnOnce(&DecodeContext<'_>, View<'_>),
    ) {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(input, &arena, policy).expect("root");
        test(&ctx, root);
    }

    #[track_caller]
    fn assert_refused_past_11_bytes<T: std::fmt::Debug>(
        compressed: &[u8],
        expand: impl FnOnce(&DecodeContext<'_>, View<'_>) -> Result<T, CodecError>,
    ) {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_decompressed_bytes_per_expand = 11;
        let (ctx, root) =
            DecodeContext::from_root_bytes(compressed, &arena, &policy).expect("root");
        let error = expand(&ctx, root).expect_err("the per-expansion limit refuses the output");
        assert!(matches!(error, CodecError::ResourceLimit(limit)
            if limit.dimension == ResourceDimension::DecompressedBytes && limit.limit == 11));
    }

    #[test]
    fn owned_deflate_expansion_refuses_per_expand_limit() {
        let compressed = deflate_of(b"owned output");
        assert_refused_past_11_bytes(&compressed, |ctx, root| {
            inflate_deflate_owned(ctx, root, ExpandSpec::Exact(12))
        });
        with_root(&compressed, &DecodePolicy::service(), |ctx, root| {
            assert_eq!(
                inflate_deflate_owned(ctx, root, ExpandSpec::Exact(12)).expect("owned expansion"),
                b"owned output"
            );
        });
    }

    #[test]
    fn owned_zlib_expansion_refuses_per_expand_limit() {
        let compressed = zlib_of(b"owned member");
        assert_refused_past_11_bytes(&compressed, |ctx, root| {
            inflate_zlib_member_owned(ctx, root, ExpandSpec::Exact(12))
        });
        with_root(&compressed, &DecodePolicy::service(), |ctx, root| {
            let (output, consumed) = inflate_zlib_member_owned(ctx, root, ExpandSpec::Exact(12))
                .expect("owned expansion");
            assert_eq!(output, b"owned member");
            assert_eq!(consumed, compressed.len());
        });
    }

    #[test]
    fn exact_inflate_rejects_trailing_bytes() {
        let valid = zlib_of(b"one member");
        let mut compressed = valid.clone();
        compressed.extend_from_slice(b"suffix");
        with_root(&compressed, &DecodePolicy::default(), |ctx, root| {
            assert!(matches!(
                inflate_zlib_exact(ctx, root, ExpandSpec::Unknown),
                Err(CodecError::Malformed(_))
            ));
            assert!(matches!(
                inflate_zlib_exact_owned(ctx, root, ExpandSpec::Exact(10)),
                Err(CodecError::Malformed(_))
            ));
            assert!(matches!(
                inflate_zlib_exact_checked(ctx, root, ExpandSpec::Exact(10)),
                Err(ExactZlibError::Trailing { declared, actual })
                    if declared == compressed.len() && actual == valid.len()
            ));
            assert!(matches!(
                inflate_zlib_exact_owned_checked(ctx, root, ExpandSpec::Exact(10)),
                Err(ExactZlibError::Trailing { declared, actual })
                    if declared == compressed.len() && actual == valid.len()
            ));
        });
        assert_eq!(
            inflate_zlib_exact_capped(&valid, Some(10), 64).expect("capped exact inflate"),
            b"one member"
        );
        assert!(matches!(
            inflate_zlib_exact_capped(&compressed, Some(10), 64),
            Err(ExactZlibError::Trailing { declared, actual })
                if declared == compressed.len() && actual == valid.len()
        ));
        assert!(matches!(
            inflate_zlib_exact_capped(&valid, Some(9), 64),
            Err(ExactZlibError::Invalid(CodecError::Malformed(_)))
        ));
        assert!(matches!(
            inflate_zlib_exact_capped(&valid, None, 9),
            Err(ExactZlibError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::DecompressedBytes && limit.limit == 9
        ));
    }

    #[test]
    fn exact_inflate_accepts_one_complete_member() {
        let compressed = zlib_of(b"one member");
        with_root(&compressed, &DecodePolicy::default(), |ctx, root| {
            assert_eq!(
                inflate_zlib_exact(ctx, root, ExpandSpec::Unknown)
                    .expect("complete member inflates")
                    .window(),
                b"one member"
            );
            assert_eq!(
                inflate_zlib_exact_owned(ctx, root, ExpandSpec::Exact(10))
                    .expect("complete member inflates to its stated size"),
                b"one member"
            );
            assert!(matches!(
                inflate_zlib_exact_owned(ctx, root, ExpandSpec::Exact(9)),
                Err(CodecError::Malformed(_))
            ));
        });
    }

    #[test]
    fn zlib_member_reports_extent_before_a_large_unconsumed_suffix() {
        let mut compressed = zlib_of(b"one member");
        let member_len = compressed.len();
        compressed.resize(member_len + 1024 * 1024, 0x55);
        with_root(&compressed, &DecodePolicy::service(), |ctx, root| {
            let (expanded, consumed) = inflate_zlib_member(ctx, root, ExpandSpec::Unknown)
                .expect("a complete member inflates despite the unrelated suffix");
            assert_eq!(expanded.window(), b"one member");
            assert_eq!(consumed, member_len);
        });
    }

    #[test]
    fn invalid_zlib_candidate_reports_malformed_with_a_large_suffix() {
        let mut compressed = vec![0x78, 0x9c, 0x07];
        compressed.resize(1024 * 1024, 0x55);
        with_root(&compressed, &DecodePolicy::service(), |ctx, root| {
            assert!(matches!(
                inflate_zlib_member(ctx, root, ExpandSpec::Unknown),
                Err(CodecError::Malformed(_))
            ));
        });
    }

    #[test]
    fn large_zlib_member_preserves_consumed_extent_and_requires_its_checksum() {
        let payload = (0..65_537)
            .map(|index| u8::try_from(index % 251).expect("remainder fits in one byte"))
            .collect::<Vec<_>>();
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::none());
        encoder.write_all(&payload).expect("write member");
        let compressed = encoder.finish().expect("finish member");
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&compressed, &arena, &DecodePolicy::service())
                .expect("root");
        let (expanded, consumed) =
            inflate_zlib_member(&ctx, root, ExpandSpec::Unknown).expect("large member");
        assert_eq!(expanded.window(), payload);
        assert_eq!(consumed, compressed.len());
        for missing in [1, 4] {
            let truncated = root
                .child(0, compressed.len() - missing)
                .expect("truncated view");
            assert!(matches!(
                inflate_zlib_member(&ctx, truncated, ExpandSpec::Unknown),
                Err(CodecError::Malformed(_))
            ));
        }
    }

    #[test]
    fn deflate_inflate_accepts_declared_output() {
        let compressed = deflate_of(b"Document.xml");
        with_root(&compressed, &DecodePolicy::default(), |ctx, root| {
            assert_eq!(
                inflate_deflate(ctx, root, ExpandSpec::Exact(12))
                    .expect("declared raw-DEFLATE member inflates")
                    .window(),
                b"Document.xml"
            );
        });
    }

    #[test]
    fn raw_deflate_helper_rejects_trailing_declared_bytes() {
        let mut compressed = deflate_of(b"one member");
        compressed.extend_from_slice(b"suffix");
        with_root(&compressed, &DecodePolicy::service(), |ctx, root| {
            assert!(matches!(
                inflate_deflate(ctx, root, ExpandSpec::Exact(10)),
                Err(CodecError::Malformed(message))
                    if message == "raw-DEFLATE member does not exhaust its declared input"
            ));
        });
    }

    /// A Zstandard member is held to its record: the reference frame expands, and a declared
    /// size or CRC-32 that does not match the frame is refused rather than believed.
    #[test]
    fn a_zstandard_member_is_held_to_its_declared_size_and_crc() {
        let frame = cadmpeg_test_support::zip_fixture::ZSTD_GOLDEN_FRAME;
        let plain = cadmpeg_test_support::zip_fixture::zstd_golden_plaintext();
        let size = u64::try_from(plain.len()).expect("plaintext length fits u64");
        let crc = crc32fast::hash(&plain);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
            .expect("empty root");

        assert_eq!(
            expand_zstd_member_owned(&ctx, frame, ExpandSpec::Exact(size), crc)
                .expect("the reference frame expands"),
            plain
        );
        assert!(matches!(
            expand_zstd_member_owned(&ctx, frame, ExpandSpec::Exact(size), crc ^ 1),
            Err(CodecError::Malformed(message)) if message.contains("CRC-32")
        ));
        for wrong in [size - 1, size + 1] {
            assert!(
                matches!(
                    expand_zstd_member_owned(&ctx, frame, ExpandSpec::Exact(wrong), crc),
                    Err(CodecError::Malformed(_))
                ),
                "a declared size of {wrong} for {size} bytes was accepted"
            );
        }
    }
}
