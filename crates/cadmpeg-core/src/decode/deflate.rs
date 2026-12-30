// SPDX-License-Identifier: Apache-2.0
//! Bounded DEFLATE output for detection.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{DecodeContext, View};
use crate::CodecError;
use flate2::{Decompress, FlushDecompress, Status};

impl DecodeContext<'_> {
    /// Inflates the first `cap` bytes of one raw or zlib member, or the whole
    /// of a shorter one. `source` can end inside the member. A malformed
    /// member supplies no evidence. Resource refusals remain typed.
    pub fn inflate_probe(
        &self,
        source: View<'_>,
        cap: usize,
        zlib: bool,
    ) -> Result<Option<Vec<u8>>, CodecError> {
        if let Some(limit) = self.resource_refusal() {
            return Err(CodecError::ResourceLimit(limit));
        }
        let mut decoder = Decompress::new(zlib);
        let mut output = Vec::new();
        let mut chunk = [0_u8; 1024];
        let mut offset = 0;
        loop {
            let before_in = decoder.total_in();
            let before_out = decoder.total_out();
            let unread = source.window().get(offset..).ok_or_else(|| {
                CodecError::Malformed("DEFLATE probe offset out of bounds".into())
            })?;
            let Ok(status) = decoder.decompress(unread, &mut chunk, FlushDecompress::None) else {
                return Ok(None);
            };
            let consumed = decoder
                .total_in()
                .checked_sub(before_in)
                .ok_or_else(|| {
                    CodecError::Malformed("DEFLATE probe input counter went backwards".into())
                })
                .and_then(|delta| {
                    usize::try_from(delta)
                        .map_err(|_| CodecError::Malformed("DEFLATE probe input overflow".into()))
                })?;
            let produced = decoder
                .total_out()
                .checked_sub(before_out)
                .ok_or_else(|| {
                    CodecError::Malformed("DEFLATE probe output counter went backwards".into())
                })
                .and_then(|delta| {
                    usize::try_from(delta)
                        .map_err(|_| CodecError::Malformed("DEFLATE probe output overflow".into()))
                })?;
            offset = offset
                .checked_add(consumed)
                .ok_or_else(|| CodecError::Malformed("DEFLATE probe offset overflow".into()))?;
            output.extend_from_slice(&chunk[..produced.min(cap.abs_diff(output.len()))]);
            if output.len() == cap
                || status == Status::StreamEnd
                || (consumed == 0 && produced == 0)
            {
                return Ok(Some(output));
            }
        }
    }
}
