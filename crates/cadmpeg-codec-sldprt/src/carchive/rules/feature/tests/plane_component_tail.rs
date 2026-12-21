//! The component tail of a plane by references.

use crate::carchive::reader::Stop;

/// A tail of u16 `0`, u16 `1`, a component and values (a copy of the face's
/// geometry) ends at the next named object; a declaration among the values
/// refuses it.
#[test]
fn a_plane_by_references_tail_with_a_component_ends_at_the_next_named_object() {
    let next = super::declaration("moProfileFeature_c");
    let tail = |values: &[u8]| {
        let mut tail = vec![0, 0, 1, 0];
        tail.extend(super::declaration("moGlobalVarRefWrapper_c"));
        tail.extend(values);
        tail.extend(&next);
        tail
    };
    let mut values = Vec::new();
    for value in [1.0_f64, 0.0, -0.25, 0.5, 1.0] {
        values.extend(value.to_le_bytes());
    }
    let bytes = super::plane_by_references(&tail(&values));
    assert_eq!(
        super::read_plane_by_references(&bytes),
        Ok(bytes.len() - 102 - next.len())
    );
    let mut held = values.clone();
    held.extend(super::declaration("moCompFace_c"));
    let bytes = super::plane_by_references(&tail(&held));
    assert!(matches!(
        super::read_plane_by_references(&bytes),
        Err(Stop::Bad(_))
    ));
}
