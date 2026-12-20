//! Where a framed feature block ends at the next named feature.

use super::super::super::reader::{Reader, Res};
use super::{isclass, next_named_object, next_object_within, DISPLAY};

/// The next named feature within `reach`, before the block's frame, when no display object
/// stands there: it ends a framed block whose objects were read.
pub(super) fn named_end(r: &Reader<'_>, reach: usize, frame: Option<usize>) -> Res<Option<usize>> {
    let Some(next) = next_object_within(r, r.p, reach)? else {
        return Ok(None);
    };
    Ok((frame.is_none_or(|frame| next < frame)
        && !isclass(r, next, DISPLAY)?
        && next_named_object(r, next, 1)? == Some(next))
    .then_some(next))
}

#[cfg(test)]
mod tests;
