use super::super::dimension::{component_dimension_handle, featdimhandle};
use super::*;

fn component_handle(version: u32, gap: usize, following: &str) -> (Vec<u8>, usize) {
    let mut bytes = declaration("moUnitComponent_c");
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend([0; 2 + 39]);
    bytes.extend([0xff; 16]);
    bytes.extend(vec![
        0;
        if version < 12000 {
            8
        } else if version < 13000 {
            16
        } else {
            20
        }
    ]);
    bytes.extend(vec![
        0;
        if version < 12000 {
            2
        } else if version < 13000 {
            10
        } else {
            14
        }
    ]);
    bytes.extend([0, 0xff, 0xff, 0xff, 0xff]);
    bytes.extend([0; 6]);
    bytes.extend(7_u16.to_le_bytes());
    bytes.extend([0; 6]);
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0]);
    }
    bytes.extend(vec![0; gap]);
    bytes.extend([0xff, 0xfe, 0xff, 0]);
    bytes.extend([0; 40]);
    bytes.extend([0xff, 0xfe, 0xff, 0]);
    let end = bytes.len();
    bytes.extend(declaration(following));
    (bytes, end)
}

#[test]
fn a_component_dimension_prefix_counts_its_object_and_keeps_the_dimension_reference() {
    for version in [11000, 12000, 15000] {
        for gap in [234, 262] {
            let (bytes, end) = component_handle(version, gap, "moFavoriteHandle_c");
            let arena = DecodeArena::new();
            let (ctx, _root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
            let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 20, Some(version));
            let value = featdimhandle(&mut reader).unwrap();
            assert!(
                matches!(value, V::Ptr(pointer) if matches!(*pointer, crate::carchive::reader::Ptr::Ref { index: 7, .. }))
            );
            assert_eq!(reader.p, end);
            assert_eq!(reader.counter, 22);
            assert_eq!(reader.layout_assumptions.len(), 1);
        }
    }
}

#[test]
fn a_component_dimension_trial_requires_the_full_placement_and_favourite_frame() {
    for (gap, following) in [(235, "moFavoriteHandle_c"), (262, "moNodeName_c")] {
        let (bytes, _) = component_handle(15000, gap, following);
        let arena = DecodeArena::new();
        let (ctx, _root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 20, Some(15000));
        assert!(component_dimension_handle(&mut reader).unwrap().is_none());
        assert_eq!(reader.p, 0);
        assert_eq!(reader.counter, 20);
        assert!(reader.known.is_empty());
        assert!(reader.positions.is_empty());
        assert!(reader.layout_assumptions.is_empty());
    }
}
