//! The children of a sheet-metal sketched bend (`moSM3dBend_c`) after its counted ones.

use super::super::super::reader::{Ptr, Reader, Res};
use super::{isclass, next_named_object};

const FURTHER_CHILDREN: &[&str] = &["moFoldUpDownFeatXformData_c", "moOneBend_c"];

pub(super) fn further_children(reader: &mut Reader<'_>, kids: &mut Vec<Ptr>) -> Res<bool> {
    while isclass(reader, reader.p, FURTHER_CHILDREN)? {
        kids.push(reader.ptr(None)?);
        if next_named_object(reader, reader.p, 1)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}
