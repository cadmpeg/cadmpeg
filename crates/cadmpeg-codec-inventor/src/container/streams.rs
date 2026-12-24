// SPDX-License-Identifier: Apache-2.0
//! Inventor compound streams as parts.

use cadmpeg_container::compound::CompoundStreamEntry;
use cadmpeg_core::decode::ArenaClass;
use cadmpeg_ir::unknown::part::Part;

/// Names the stream `entry` as a part of `kind`.
pub(crate) fn stream_part<'e, 'a>(
    entry: &'e CompoundStreamEntry,
    kind: &'static str,
) -> impl FnOnce(&'a [u8]) -> Part<'a> + use<'e, 'a> {
    move |bytes| {
        let holds = match kind {
            "rse-table" | "rse-metadata" | "rse-bulk" => {
                &[ArenaClass::Model, ArenaClass::Design][..]
            }
            _ => &[ArenaClass::Model][..],
        };
        Part::at("inventor", kind, 0, bytes, holds.iter().copied())
            .in_stream(cadmpeg_ir::stream_name!("inventor:").with_suffix(entry.path()))
    }
}
