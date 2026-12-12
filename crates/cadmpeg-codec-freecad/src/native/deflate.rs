// SPDX-License-Identifier: Apache-2.0
//! Expanding the raw-DEFLATE stream an entry record stores.

use flate2::{Decompress, FlushDecompress, Status};

/// Bytes expanded at a time.
const CHUNK: usize = 1 << 15;

/// Give the bytes raw-DEFLATE `stream` expands to to `sink`, in order and in
/// chunks. The stream must end at its last byte and expand to no more than
/// `byte_len` bytes.
pub(crate) fn expand(
    stream: &[u8],
    byte_len: u64,
    mut sink: impl FnMut(&[u8]),
) -> Result<(), String> {
    let mut decoder = Decompress::new(false);
    let mut chunk = vec![0_u8; CHUNK];
    loop {
        let consumed = usize::try_from(decoder.total_in())
            .map_err(|_| "entry data stream offset does not fit memory".to_owned())?;
        let input = stream.get(consumed..).unwrap_or_default();
        let before = decoder.total_out();
        let status = decoder
            .decompress(input, &mut chunk, FlushDecompress::None)
            .map_err(|error| format!("entry data is no raw-DEFLATE stream: {error}"))?;
        if decoder.total_out() > byte_len {
            return Err("entry data expands past its byte_len".to_owned());
        }
        let produced = usize::try_from(decoder.total_out() - before)
            .map_err(|_| "entry data chunk does not fit memory".to_owned())?;
        sink(&chunk[..produced]);
        if status == Status::StreamEnd {
            break;
        }
        let progressed =
            produced > 0 || usize::try_from(decoder.total_in()).is_ok_and(|total| total > consumed);
        if !progressed {
            return Err("entry data ends inside its raw-DEFLATE stream".to_owned());
        }
    }
    if decoder.total_in() != cadmpeg_core::decode::u64_from_index(stream.len()) {
        return Err("entry data continues past its raw-DEFLATE stream".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::expand;
    use crate::test_support::deflate;

    fn expanded(stream: &[u8], byte_len: u64) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        expand(stream, byte_len, |chunk| bytes.extend_from_slice(chunk))?;
        Ok(bytes)
    }

    #[test]
    fn a_stream_expands_in_chunks_to_its_bytes() {
        let bytes = (0..=255_u8).cycle().take(200_000).collect::<Vec<_>>();
        let stream = deflate(&bytes);
        assert_eq!(expanded(&stream, 200_000), Ok(bytes));
        assert_eq!(expanded(&deflate(&[]), 0), Ok(Vec::new()));
    }

    #[test]
    fn a_stream_that_overruns_truncates_or_trails_is_refused() {
        let bytes = vec![7_u8; 100_000];
        let stream = deflate(&bytes);
        assert!(expanded(&stream, 99_999).is_err());
        assert!(expanded(&stream[..stream.len() - 1], 100_000).is_err());
        let mut trailing = stream.clone();
        trailing.push(0);
        assert!(expanded(&trailing, 100_000).is_err());
        assert!(expanded(b"\xff\xff\xff", 100_000).is_err());
    }
}
