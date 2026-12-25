//! Legacy geometry-locus alternate profile-point marker tests.

use super::super::super::LEGACY_SKETCH_MARKER;
use super::{raw2, raw_link};
use crate::records::SketchInputKind;
use crate::resolved_features::markers::legacy_declared_handle_coordinates;
use crate::resolved_features::markers::legacy_geometry_locus_alternate_linked_profile_point;
use crate::resolved_features::markers::legacy_geometry_locus_alternate_profile_point_coordinates;
use crate::resolved_features::markers::marker_coordinates;
use crate::resolved_features::markers::sketch_input_entities;
use cadmpeg_test_support::bytes::set_fields;

#[test]
fn legacy_geometry_locus_alternate_point_records_decode() {
    fn header(size: usize, code: u32, tag: [u8; 2], coordinates: [f64; 2]) -> Vec<u8> {
        let mut payload = vec![0; size + LEGACY_SKETCH_MARKER.len()];
        payload[..LEGACY_SKETCH_MARKER.len()].copy_from_slice(LEGACY_SKETCH_MARKER);
        payload[5..13].fill(0xff);
        payload[13..17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
        payload[17..21].copy_from_slice(&code.to_le_bytes());
        set_fields(
            &mut payload,
            "@23 05 00 01 00 u16:1 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0",
        );
        payload[56..58].copy_from_slice(&tag);
        payload[58..66].copy_from_slice(&coordinates[0].to_le_bytes());
        payload[66..74].copy_from_slice(&coordinates[1].to_le_bytes());
        payload[size..].copy_from_slice(LEGACY_SKETCH_MARKER);
        payload
    }

    for (code, tag) in [(0, [0x12, 0x00]), (1, [0x13, 0x00]), (2, [0x16, 0x00])] {
        let mut payload = header(134, code, tag, [1.25, -2.5]);
        set_fields(&mut payload, "@74 u16:8 @84 i32:-2 @130 u32:9");

        assert_eq!(
            raw2(legacy_geometry_locus_alternate_profile_point_coordinates(
                &payload, 0
            )),
            Some([1.25, -2.5])
        );
        assert_eq!(raw2(marker_coordinates(&payload, 0)), Some([1.25, -2.5]));
        assert_eq!(
            sketch_input_entities(&payload, "lane")[0].kind(),
            SketchInputKind::Point
        );
    }

    let mut profile_vertex = header(134, 1, [0x13, 0x00], [-1.5, 0.75]);
    set_fields(&mut profile_vertex, "@76 u16:1 @82 u16:1 i32:-2 @130 u32:4");
    assert_eq!(
        raw2(marker_coordinates(&profile_vertex, 0)),
        Some([-1.5, 0.75])
    );
    assert_eq!(
        sketch_input_entities(&profile_vertex, "lane")[0].kind(),
        SketchInputKind::Point
    );

    let mut identity_variant = header(138, 1, [0x16, 0x00], [3.0, 4.0]);
    set_fields(
        &mut identity_variant,
        "@76 u16:1 @82 u16:1 i32:-2 @124 u32:5 @130 u32:1 u32:1",
    );
    assert_eq!(
        raw2(marker_coordinates(&identity_variant, 0)),
        Some([3.0, 4.0])
    );
    assert_eq!(
        sketch_input_entities(&identity_variant, "lane")[0].kind(),
        SketchInputKind::Point
    );

    let mut linked = header(154, 0, [0x12, 0x00], [5.0, 6.0]);
    linked[76..78].copy_from_slice(&2u16.to_le_bytes());
    for (relative, selector, identifier) in [(78, 0x8148u16, 0u16), (90, 0x814cu16, 4u16)] {
        linked[relative..relative + 2].copy_from_slice(&selector.to_le_bytes());
        linked[relative + 2..relative + 4].copy_from_slice(&identifier.to_le_bytes());
        linked[relative + 4..relative + 8].fill(0xff);
        linked[relative + 8..relative + 12].fill(0);
    }
    linked[102..108].copy_from_slice(&[0x00, 0x00, 0xfe, 0xff, 0xff, 0xff]);
    linked[150..154].copy_from_slice(&11u32.to_le_bytes());
    assert_eq!(raw2(marker_coordinates(&linked, 0)), Some([5.0, 6.0]));
    assert_eq!(
        raw_link(legacy_geometry_locus_alternate_linked_profile_point(
            &linked, 0
        )),
        Some(([5.0, 6.0], [(0x8148, 0), (0x814c, 4)]))
    );
    assert_eq!(
        sketch_input_entities(&linked, "lane")[0].kind(),
        SketchInputKind::Point
    );

    linked[102] = 1;
    assert_eq!(raw2(marker_coordinates(&linked, 0)), None);
    assert_eq!(
        sketch_input_entities(&linked, "lane")[0].kind(),
        SketchInputKind::LineOrCircle
    );

    let mut line_handle = header(170, 2, [0x13, 0x00], [7.0, 8.0]);
    line_handle[76..78].copy_from_slice(&2u16.to_le_bytes());
    line_handle[78..84].copy_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x0c, 0x00]);
    line_handle[84..96].copy_from_slice(b"sgLineHandle");
    line_handle[96..98].copy_from_slice(&3u16.to_le_bytes());
    line_handle[98..106].copy_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00]);
    line_handle[110..114].fill(0xff);
    line_handle[118..124].copy_from_slice(&[0x00, 0x00, 0xfe, 0xff, 0xff, 0xff]);
    line_handle[166..170].copy_from_slice(&12u32.to_le_bytes());
    assert_eq!(raw2(marker_coordinates(&line_handle, 0)), Some([7.0, 8.0]));
    assert_eq!(
        sketch_input_entities(&line_handle, "lane")[0].kind(),
        SketchInputKind::Point
    );

    let mut arc_handle = header(169, 1, [0x12, 0x00], [9.0, 10.0]);
    set_fields(
        &mut arc_handle,
        "@76 u16:2 48 81 00 00 ff ff ff ff 00 00 00 00 ff ff 01 00 0b 00",
    );
    arc_handle[96..107].copy_from_slice(b"sgArcHandle");
    set_fields(
        &mut arc_handle,
        "@109 ff ff ff ff 00 00 00 00 00 00 fe ff ff ff @165 u32:13",
    );
    assert_eq!(raw2(marker_coordinates(&arc_handle, 0)), Some([9.0, 10.0]));
    assert_eq!(
        sketch_input_entities(&arc_handle, "lane")[0].kind(),
        SketchInputKind::Point
    );

    arc_handle[56..58].copy_from_slice(&[0x14, 0x00]);
    assert_eq!(
        raw2(legacy_declared_handle_coordinates(&arc_handle, 0)),
        None
    );
    assert_eq!(raw2(marker_coordinates(&arc_handle, 0)), None);
}
