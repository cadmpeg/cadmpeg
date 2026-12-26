// SPDX-License-Identifier: Apache-2.0
//! Host helpers for the shared XT per-stream parse cache.
//!
//! The cache lives in `cadmpeg_parasolid::xt::graph`. This module keeps the NX
//! test helper that maps a container scan to its semantic stream bytes.

#[cfg(test)]
pub(crate) fn topology_streams<'a>(
    scan: &'a crate::decode::Scan<'_>,
) -> Result<Vec<&'a [u8]>, cadmpeg_core::CodecError> {
    let streams = crate::parasolid::xt_streams(&scan.streams);
    Ok(
        cadmpeg_parasolid::xt::graph::prepare_topology_streams(&streams)?
            .into_iter()
            .map(|stream| stream.source)
            .collect(),
    )
}
