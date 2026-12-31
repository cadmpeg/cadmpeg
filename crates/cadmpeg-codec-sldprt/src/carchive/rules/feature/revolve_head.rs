//! The bytes before a revolve's axis list.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{isclass, next_object_tag, Reader, Res};
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

const REACH: usize = 128;

/// Where a revolve's axis list (`suObList`) stands when a `CString` (a GUID) and values without
/// objects stand before it: the `CString` within [`REACH`] bytes, and the list within [`REACH`]
/// bytes of the string's end.
pub(super) fn axis_list_after_text(reader: &mut Reader<'_>) -> Res<Option<usize>> {
    let Some(text_limit) = reader.p.checked_add(REACH) else {
        return Ok(None);
    };
    let Some(text) = reader.find(&STRING_MARKER, reader.p, text_limit) else {
        return Ok(None);
    };
    reader.look_ahead(|reader| {
        reader.p = text;
        if reader.cstring().is_err() {
            return Ok(None);
        }
        let Some(list_limit) = reader.p.checked_add(REACH) else {
            return Ok(None);
        };
        Ok(next_object_tag(reader, reader.p)?
            .filter(|&at| at <= list_limit)
            .filter(|&at| isclass(reader, at, &["suObList"]).unwrap_or(false)))
    })
}
