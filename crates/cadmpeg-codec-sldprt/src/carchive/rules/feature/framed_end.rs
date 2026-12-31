//! Where a framed feature block ends at the next named feature.

use super::super::super::reader::{Reader, Res};
use super::{isclass, next_named_object, DISPLAY};

pub(super) fn named_end(
    r: &Reader<'_>,
    first_next: Option<usize>,
    frame: Option<usize>,
) -> Res<Option<usize>> {
    let Some(next) = first_next else {
        return Ok(None);
    };
    Ok((frame.is_none_or(|frame| next < frame)
        && !isclass(r, next, DISPLAY)?
        && next_named_object(r, next, 1)? == Some(next))
    .then_some(next))
}
