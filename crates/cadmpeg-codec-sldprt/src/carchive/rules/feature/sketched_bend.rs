//! The children of a sheet-metal sketched bend (`moSM3dBend_c`) after its counted ones.

use super::super::super::reader::{Ptr, Reader, Res};
use super::{isclass, next_named_object};

/// The classes of a sketched bend's children after its counted ones: the fold's feature
/// transform and the bend (`moOneBend_c`) it makes.
const FURTHER_CHILDREN: &[&str] = &["moFoldUpDownFeatXformData_c", "moOneBend_c"];

/// Reads a sketched bend's children after its counted ones into `kids`. Returns whether the next
/// named object follows them, which ends the bend's block: the bend child's own block holds the
/// fields up to it.
pub(super) fn further_children(reader: &mut Reader<'_>, kids: &mut Vec<Ptr>) -> Res<bool> {
    while isclass(reader, reader.p, FURTHER_CHILDREN)? {
        kids.push(reader.ptr(None)?);
        if next_named_object(reader, reader.p, 1)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
