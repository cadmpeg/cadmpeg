//! A plane's face reference written without its reference class, and the plane data class of a
//! plane parallel to a plane and tangent to a cylinder.

use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::ref_plane::{bare_face_context_at, bare_face_end};
use crate::carchive::rules::rule;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The class index of `moContextChainComponent_c` in the test's class map.
const CONTEXT: u32 = 0x72;

fn with_context_class(bytes: &[u8], check: impl FnOnce(&mut Reader<'_>)) {
    let known = HashMap::from([(CONTEXT, Arc::<str>::from("moContextChainComponent_c"))]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    check(&mut Reader::new(&ctx, bytes, 0, known, 0, None));
}

#[test]
fn a_bare_face_context_is_u16_zero_and_u16_one_before_a_context_component() {
    let tag = u16::try_from(0x8000 | CONTEXT).expect("tag").to_le_bytes();
    let mut bytes = vec![0, 0, 1, 0];
    bytes.extend(tag);
    bytes.extend([0; 8]);
    with_context_class(&bytes, |r| assert!(bare_face_context_at(r, 0)));
    bytes[2] = 0;
    with_context_class(&bytes, |r| assert!(!bare_face_context_at(r, 0)));
}

#[test]
fn a_plane_reference_without_a_bare_face_is_left_in_place() {
    let bytes = [0; 32];
    with_context_class(&bytes, |r| {
        assert_eq!(bare_face_end(r), Ok(None));
        assert_eq!(r.p, 0);
    });
}

#[test]
fn a_plane_parallel_to_a_plane_and_tangent_to_a_cylinder_has_a_rule() {
    assert!(rule("moConstraintPrllPlnTanOneCylinderRefplaneData_c").is_some());
}
