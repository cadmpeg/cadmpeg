// SPDX-License-Identifier: Apache-2.0
//! The container of an NX file and the Parasolid streams that it embeds.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::container::{self, Container};
use crate::parasolid::{self, Stream, StreamKind};

pub(crate) struct Scan<'a> {
    pub(crate) container: Container<'a>,
    pub(crate) streams: Vec<Stream>,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

/// The content of a file that has no inline Parasolid stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodylessContent {
    /// The geometry is in the parts that the external references name.
    Assembly,
    /// The part has no body.
    Part,
    /// The file does not state where its geometry is.
    Unstated,
}

impl Scan<'_> {
    pub(crate) fn count(&self, kind: StreamKind) -> usize {
        self.streams.iter().filter(|s| s.kind() == kind).count()
    }

    pub(crate) fn has_parasolid(&self) -> bool {
        self.streams.iter().any(|s| s.kind().is_parasolid())
    }
}

pub(crate) fn scan<'a>(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Scan<'a>, CodecError> {
    let mut losses = Vec::new();
    let (container, streams) = if container::looks_like_nx(root.window()) {
        let container = container::scan_bytes(root.window())?;
        let streams = parasolid::extract_streams(ctx, root, &container, &mut losses)?;
        (container, streams)
    } else {
        let (container, part) = container::scan_legacy(ctx, root)?;
        let streams = parasolid::extract_legacy_streams(ctx, part, &mut losses)?;
        (container, streams)
    };
    Ok(Scan {
        container,
        streams,
        losses,
    })
}
