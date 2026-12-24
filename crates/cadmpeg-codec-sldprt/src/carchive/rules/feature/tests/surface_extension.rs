use crate::carchive::reader::{WalkedEntity, WalkedExtension};
use crate::test_support::carchive::{inline_declaration, read_with};

/// The extension that data with no edges and the bytes `own` before the next object gives.
fn walked(own: &[u8]) -> WalkedExtension {
    let mut bytes = vec![0, 0];
    bytes.extend_from_slice(own);
    let end = bytes.len();
    bytes.extend(inline_declaration("moConstSurfRef_w"));
    read_with(&bytes, Some(11000), |reader| {
        super::super::extenddata(reader).expect("the data reads");
        assert_eq!(reader.p, end);
        let [walked] = &reader.extensions[..] else {
            panic!("one extension")
        };
        walked.clone()
    })
}

#[test]
fn the_end_type_of_a_surface_extension_stands_after_the_count_of_its_distances() {
    let mut own = vec![0; 74];
    for (end, up_to) in [(0, false), (1, true), (2, true)] {
        own[70] = end;
        let walked = walked(&own);
        assert_eq!((walked.at, walked.up_to), (76, up_to), "{end}");
        assert_eq!(walked.edges, Vec::<Option<WalkedEntity>>::new());
        assert!(!walked.own_faces);
    }
    let mut distance = vec![0; 66];
    distance[64] = 2;
    assert!(!walked(&distance).up_to);
}
