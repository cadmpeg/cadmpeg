//! The bytes before a revolve's axis list.

use super::{isclass, next_object_tag, Reader, Res, FFFEFF};

/// How far a revolve's axis list can stand from the reader's position, and from the end of a
/// `CString` before it.
const REACH: usize = 128;

/// Where a revolve's axis list (`suObList`) stands when a `CString` (a GUID) and values without
/// objects stand before it: the `CString` within [`REACH`] bytes, and the list within [`REACH`]
/// bytes of the string's end.
pub(super) fn axis_list_after_text(reader: &mut Reader<'_>) -> Res<Option<usize>> {
    let Some(text) = reader.find(&FFFEFF, reader.p, reader.p + REACH) else {
        return Ok(None);
    };
    let snapshot = reader.snapshot();
    reader.p = text;
    let at = match reader.cstring() {
        Ok(_) => next_object_tag(reader, reader.p)?
            .filter(|&at| at <= reader.p + REACH)
            .filter(|&at| isclass(reader, at, &["suObList"]).unwrap_or(false)),
        Err(_) => None,
    };
    reader.restore(snapshot);
    Ok(at)
}

#[cfg(test)]
mod tests;
