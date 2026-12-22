use super::named_object_after_values;
use crate::carchive::reader::Reader;
use crate::test_support::carchive::declaration;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// Values that hold the bytes `00 81` (the class tag of map index `0x100`), then a declared
/// reference plane and its name object when `named`.
fn values_then_plane(named: bool) -> (Vec<u8>, usize) {
    let mut bytes = vec![0x3f, 0x00, 0x81, 0x9e, 0xe4, 0x1a, 0xd6, 0x27];
    bytes.extend([0; 8]);
    let at = bytes.len();
    bytes.extend(declaration("moRefPlane_c"));
    if named {
        bytes.extend(declaration("moNodeName_c"));
    }
    bytes.extend([0; 8]);
    (bytes, at)
}

fn next_named(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(0x100, Arc::<str>::from("moContextChainComponent_c"))]);
    let reader = Reader::new(&ctx, bytes, 0, known, 0x200, None);
    named_object_after_values(&reader, 0, bytes.len()).expect("the search reads")
}

#[test]
fn a_named_object_after_values_passes_a_class_tag_in_the_values() {
    let (bytes, at) = values_then_plane(true);
    assert_eq!(next_named(&bytes), Some(at));
    assert_eq!(next_named(&values_then_plane(false).0), None);
}

/// An angle (f64), a byte `flag` and a declared object.
fn angle_then_object(angle: f64, flag: u8) -> Vec<u8> {
    let mut bytes = angle.to_le_bytes().to_vec();
    bytes.push(flag);
    bytes.extend(declaration("moPlaneRef_w"));
    bytes
}

fn angle_reads(bytes: &[u8]) -> bool {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::<u32, Arc<str>>::new(), 0, None);
    super::angle_at(&reader)
}

#[test]
fn an_angle_plane_writes_its_angle_and_a_byte_zero_or_one() {
    assert!(angle_reads(&angle_then_object(0.206, 0)));
    assert!(angle_reads(&angle_then_object(0.206, 1)));
    assert!(!angle_reads(&angle_then_object(0.206, 2)));
    assert!(!angle_reads(&angle_then_object(f64::NAN, 0)));
}

#[test]
fn a_plane_by_references_can_end_with_a_zero_word_and_an_object_pointer() {
    let ends = |index: u16, next: &[u8]| {
        let bytes = [&[0, 0][..], &index.to_le_bytes(), next].concat();
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0x200, None);
        super::end_pointer_at(&reader, 0)
    };
    let object = declaration("moProfileFeature_c");
    assert!(ends(0, &[]));
    assert!(ends(0x1ff, &object));
    assert!(!ends(0, &[0]));
    assert!(!ends(0, &object));
    assert!(!ends(0x1ff, &[]));
    assert!(!ends(0x200, &object));
    // The component form's u16 `1` is no object index.
    assert!(!ends(1, &object));
}
