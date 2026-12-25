use crate::records::SketchInputKind;
use crate::records::SketchRelationKind;
use crate::resolved_features::endpoints::coordinate_roster_curve_endpoint_markers;
use crate::resolved_features::endpoints::coordinate_roster_endpoint_offset;
use crate::resolved_features::endpoints::current_referenced_compact_curve_uses_marker_roster;
use crate::resolved_features::endpoints::extended_selector44_indexed_line;
use crate::resolved_features::endpoints::extended_terminal_profile_line;
use crate::resolved_features::LEGACY_EXTENDED_SKETCH_MARKER;
use crate::resolved_features::SKETCH_MARKER;
use crate::test_support::sketch_records::{lane_marker, marker_payload};
use cadmpeg_test_support::bytes::set_fields;

#[test]
fn current_referenced_compact_line_uses_complete_one_based_marker_roster() {
    let curve_offset = 100;
    let mut payload = vec![0; curve_offset + 104 + SKETCH_MARKER.len()];
    payload[curve_offset..curve_offset + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    payload[curve_offset + 5..curve_offset + 13].fill(0xff);
    set_fields(
        &mut payload[curve_offset..],
        "@13 00 00 80 bf u32:2 @23 04 00 02 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 \
             f64:1.0 u16:1 u16:3 u32:1 f64:-1.0 i32:1 u16:22",
    );
    for relative in [78, 82, 86, 90] {
        payload[curve_offset + relative..curve_offset + relative + 4]
            .copy_from_slice(&(-2i32).to_le_bytes());
    }
    payload[curve_offset + 96..curve_offset + 100].copy_from_slice(&13u32.to_le_bytes());
    payload[curve_offset + 100..curve_offset + 104].copy_from_slice(&7u32.to_le_bytes());
    payload[curve_offset + 104..].copy_from_slice(SKETCH_MARKER);

    let marker = |id: &str, offset, kind, coordinates_m: Option<[f64; 2]>| {
        lane_marker(id, "sketch", 0, offset, kind, coordinates_m)
    };
    let entities = [
        marker("first", 0, SketchInputKind::Point, Some([1.0, 2.0])),
        marker(
            "relation",
            10,
            SketchInputKind::Relation(SketchRelationKind::Horizontal),
            None,
        ),
        marker("second", 20, SketchInputKind::Point, Some([3.0, 4.0])),
        marker("curve", 100, SketchInputKind::Arc, None),
    ];
    let markers = entities.iter().collect::<Vec<_>>();

    assert!(current_referenced_compact_curve_uses_marker_roster(
        &payload,
        curve_offset
    ));
    assert_eq!(
        coordinate_roster_curve_endpoint_markers(&payload, &entities[3], &markers)
            .iter()
            .map(|marker| marker.id())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );

    let compact_104 = payload.clone();
    payload[curve_offset + 17..curve_offset + 21].copy_from_slice(&1u32.to_le_bytes());
    payload[curve_offset + 72..curve_offset + 76].copy_from_slice(&(-1i32).to_le_bytes());
    assert!(current_referenced_compact_curve_uses_marker_roster(
        &payload,
        curve_offset
    ));
    assert_eq!(
        coordinate_roster_curve_endpoint_markers(&payload, &entities[3], &markers)
            .iter()
            .map(|marker| marker.id())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );

    payload = compact_104.clone();
    payload[curve_offset + 72..curve_offset + 104].fill(0);
    payload[curve_offset + 76..curve_offset + 80].copy_from_slice(&8u32.to_le_bytes());
    payload[curve_offset + 80..curve_offset + 84].copy_from_slice(&7u32.to_le_bytes());
    payload[curve_offset + 84..curve_offset + 84 + SKETCH_MARKER.len()]
        .copy_from_slice(SKETCH_MARKER);
    assert!(current_referenced_compact_curve_uses_marker_roster(
        &payload,
        curve_offset
    ));
    assert_eq!(
        coordinate_roster_curve_endpoint_markers(&payload, &entities[3], &markers)
            .iter()
            .map(|marker| marker.id())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );

    set_fields(&mut payload[curve_offset..], "@17 u32:1 @56 u16:0 u16:1");
    assert!(current_referenced_compact_curve_uses_marker_roster(
        &payload,
        curve_offset
    ));
    assert_eq!(
        coordinate_roster_curve_endpoint_markers(&payload, &entities[3], &markers)
            .iter()
            .map(|marker| marker.id())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );

    payload[curve_offset + 17..curve_offset + 21].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(
        coordinate_roster_curve_endpoint_markers(&payload, &entities[3], &markers)
            .iter()
            .map(|marker| marker.id())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    payload = compact_104.clone();
    payload[curve_offset + 72..curve_offset + 104].fill(0);
    set_fields(&mut payload[curve_offset..], "@82 u16:12 @88 u32:19 u32:1");
    payload[curve_offset + 96..curve_offset + 96 + SKETCH_MARKER.len()]
        .copy_from_slice(SKETCH_MARKER);
    assert!(current_referenced_compact_curve_uses_marker_roster(
        &payload,
        curve_offset
    ));
    assert_eq!(
        coordinate_roster_curve_endpoint_markers(&payload, &entities[3], &markers)
            .iter()
            .map(|marker| marker.id())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );

    payload = compact_104;
    payload[curve_offset + 100..curve_offset + 104].copy_from_slice(&13u32.to_le_bytes());
    assert!(!current_referenced_compact_curve_uses_marker_roster(
        &payload,
        curve_offset
    ));
}

#[test]
fn extended_terminal_profile_record_is_a_line() {
    let mut payload = marker_payload(LEGACY_EXTENDED_SKETCH_MARKER, 170);
    set_fields(
        &mut payload,
        "@23 05 00 01 00 01 00 01 00 00 00 80 bf 00 00 04 00 @48 f64:1.0 @58 u16:1 u32:1 \
             f64:-1.0 @142 08 80 @154 01 00 01 00 02 00 00 00 03 00 00 00 02 00 00 00",
    );

    assert!(extended_terminal_profile_line(&payload, 0));

    payload[142..144].fill(0);
    assert!(!extended_terminal_profile_line(&payload, 0));
}

#[test]
fn extended_selector44_indexed_line_requires_a_known_body_ending() {
    let base = |size, locus| {
        let mut payload = vec![0; size];
        payload[..LEGACY_EXTENDED_SKETCH_MARKER.len()]
            .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
        payload[5..13].fill(0xff);
        payload[13..17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
        payload[23..27].copy_from_slice(locus);
        set_fields(
            &mut payload,
            "@27 01 00 01 00 00 00 80 bf 00 00 44 00 @48 f64:1.0 u16:0 u16:1 u32:1 f64:-1.0",
        );
        payload
    };

    let mut continuation = base(
        84 + LEGACY_EXTENDED_SKETCH_MARKER.len(),
        &[0x04, 0x00, 0x02, 0x00],
    );
    continuation[39..48].copy_from_slice(&[0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    continuation[72..84].copy_from_slice(&[
        0x00, 0x00, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00,
    ]);
    continuation[84..89].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    assert!(extended_selector44_indexed_line(&continuation, 0));
    assert_eq!(
        coordinate_roster_endpoint_offset(&continuation, 0),
        Some(56)
    );

    let mut counted = base(144, &[0x05, 0x00, 0x01, 0x00]);
    counted[128..132].copy_from_slice(&2u32.to_le_bytes());
    counted[138..142].fill(0xff);
    assert!(extended_selector44_indexed_line(&counted, 0));
    assert_eq!(coordinate_roster_endpoint_offset(&counted, 0), Some(56));
    counted[128..132].fill(0);
    assert!(!extended_selector44_indexed_line(&counted, 0));

    let mut control = base(170, &[0x05, 0x00, 0x01, 0x00]);
    set_fields(
        &mut control,
        "@142 08 80 @154 01 00 01 00 02 00 00 00 03 00 00 00 02 00 00 00",
    );
    assert!(extended_selector44_indexed_line(&control, 0));
    assert_eq!(coordinate_roster_endpoint_offset(&control, 0), Some(56));
    control[37] = 0x04;
    assert!(!extended_selector44_indexed_line(&control, 0));
}
