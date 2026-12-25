use crate::carchive::reader::{WalkedEntity, WalkedExtension};
use crate::test_support::carchive::{inline_declaration, read_with};

/// The extension that data with no edges and the bytes `own` before the next object gives.
fn walked(own: &[u8]) -> WalkedExtension {
    walked_with(&[], own)
}

/// The extension that data with the edge objects `edges` and the bytes `own` before the next
/// object gives.
fn walked_with(edges: &[Vec<u8>], own: &[u8]) -> WalkedExtension {
    let mut bytes = u16::try_from(edges.len()).unwrap().to_le_bytes().to_vec();
    bytes.extend(edges.concat());
    bytes.extend_from_slice(own);
    let end = bytes.len();
    bytes.extend(inline_declaration("moConstSurfRef_w"));
    read_with(&bytes, Some(11000), |reader| {
        super::super::surface_extension::extenddata(reader).expect("the data reads");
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
    // Displayed distances, or another word before the end type, state no end at an entity.
    own[70] = 1;
    for at in [0, 64, 66] {
        let mut other = own.clone();
        other[at] = 2;
        assert!(!walked(&other).up_to, "{at}");
    }
}

/// An edge can name the face of an earlier extension. That face is none of this one.
#[test]
fn a_face_that_an_edge_names_is_no_face_of_the_extension() {
    let words = [61_u32, 11, 3, 4, 5].map(u32::to_le_bytes).concat();
    let hop = [
        &inline_declaration("moExtensionSurfIdRep_c")[..],
        &[0, 0],
        &inline_declaration("moFR_c"),
        &[0, 0],
        &words,
    ];
    let walked = walked_with(&[hop.concat()], &[0; 74]);
    assert!(!walked.own_faces);
}
