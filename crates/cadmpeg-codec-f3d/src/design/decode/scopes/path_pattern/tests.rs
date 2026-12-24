// SPDX-License-Identifier: Apache-2.0
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::indexed_header;
use crate::test_support::push_marked_reference;

/// The scope reference table of the fixture: both path-start records, the path
/// group and the parameter owners.
const MEMBERS: [u32; 5] = [319, 320, 333, 331, 341];

/// Byte-level choices for a synthetic `PathPattern` scope frame.
#[derive(Clone, Copy)]
struct PathPatternFrame {
    compact_prefix: bool,
    distance_type: u8,
    flip: u8,
    symmetric: u8,
    /// Marked references between the fixed settings and the controls.
    references: u32,
    instances: u32,
    elements: u32,
    marker: u8,
    distance_marker: [u8; 4],
    settings_tail: usize,
    start_fraction: f64,
    start_parameter: f64,
    foreign_start_frame: bool,
}

impl Default for PathPatternFrame {
    fn default() -> Self {
        Self {
            compact_prefix: false,
            distance_type: 1,
            flip: 1,
            symmetric: 0,
            references: 0,
            instances: 2,
            elements: 3,
            marker: 1,
            distance_marker: [0xff; 4],
            settings_tail: 0,
            start_fraction: 0.5,
            start_parameter: 0.5,
            foreign_start_frame: false,
        }
    }
}

/// A `PathPattern` scope frame, its settings record 322 naming path group
/// 333, count owner 331 and distance owner 341, and path-start records 319 and
/// 320.
fn path_pattern_frame(frame: PathPatternFrame) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", 315);
    if frame.compact_prefix {
        bytes.extend_from_slice(&[0; 10]);
    } else {
        bytes.extend_from_slice(&[0; 9]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(0);
    }
    push_marked_reference(&mut bytes, 322);
    bytes.resize(60, 0);
    let settings_at = bytes.len();
    indexed_header(&mut bytes, *b"301", 322);
    bytes.resize(settings_at + 24, 0);
    push_marked_reference(&mut bytes, 331);
    bytes.resize(settings_at + 39, 0);
    push_marked_reference(&mut bytes, 341);
    bytes.resize(settings_at + 79, 0);
    bytes.extend([frame.marker, frame.flip, 0, frame.symmetric]);
    push_marked_reference(&mut bytes, 333);
    bytes.extend((-0.25f64).to_le_bytes());
    bytes.resize(settings_at + 124, 0);
    bytes.extend(frame.start_fraction.to_le_bytes());
    let references = |bytes: &mut Vec<u8>, count: u32| {
        bytes.extend(count.to_le_bytes());
        for _ in 0..count {
            push_marked_reference(bytes, 292);
        }
    };
    references(&mut bytes, frame.references);
    bytes.extend([0; 8]);
    bytes.extend(2u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(frame.distance_marker);
    bytes.push(frame.distance_type);
    bytes.extend(frame.instances.to_le_bytes());
    for ordinal in 1..=u64::from(frame.instances) {
        bytes.extend(ordinal.to_le_bytes());
        bytes.extend((ordinal + 300).to_le_bytes());
    }
    references(&mut bytes, frame.elements);
    for record in [331, 315, 335] {
        push_marked_reference(&mut bytes, record);
    }
    bytes.resize(bytes.len() + 4 + frame.settings_tail, 0);
    if frame.foreign_start_frame {
        let foreign_at = bytes.len();
        indexed_header(&mut bytes, *b"305", 319);
        bytes.resize(foreign_at + 20, 0);
    }
    for (record_index, class_tag) in [(319, *b"302"), (320, *b"304")] {
        let start_at = bytes.len();
        indexed_header(&mut bytes, class_tag, record_index);
        bytes.resize(start_at + 197, 0);
        bytes[start_at + 25..start_at + 33].copy_from_slice(&frame.start_parameter.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"303", 330);
    bytes
}

#[test]
fn path_pattern_settings_read_the_settings_and_path_start_records() {
    use crate::records::entity_header::SegmentType;

    let segment_type = |guid: &str, version: u32, entities| {
        SegmentType::try_new(
            crate::ids::native_design_type_id("FusionAssetName[Active]/Design1/MetaStream.dat", 0),
            crate::design::test_support::design_type(guid, None, version, "Fusion", entities),
        )
        .unwrap()
    };
    let settings = segment_type("BE1FB171-D98A-4A4D-99C2-3738627CF79C", 4, vec![322]);
    let old_settings = segment_type("BE1FB171-D98A-4A4D-99C2-3738627CF79C", 3, vec![322]);
    let start = segment_type("69EE2FA7-BCC7-449E-9CA9-976CEFDFED44", 3, vec![319, 320]);
    let newer_start = segment_type("69EE2FA7-BCC7-449E-9CA9-976CEFDFED44", 4, vec![320]);
    let other = segment_type("5A1BF548-241F-46FD-9FB5-E4B05126EB9D", 1, vec![320]);
    let unregistered = segment_type("69EE2FA7-BCC7-449E-9CA9-976CEFDFED44", 3, vec![320]);
    let scope = |members: Vec<u32>| {
        let mut scope = DesignParameterScope::empty(
            "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-parameter-scope#0",
            crate::records::feature::scope::DesignFeatureKind::PathPattern,
            315,
        );
        scope
            .try_edit(|draft| {
                draft.reference_count_offset = 40;
                draft.reference_members =
                    crate::records::identity::ReferenceRun::unlocated(members);
                draft.paired_byte_offset = 200;
                draft.frame_length = 200;
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope
    };
    let read = |frame: PathPatternFrame,
                settings_type: &SegmentType,
                second_start: &SegmentType,
                members: Vec<u32>| {
        let bytes = path_pattern_frame(frame);
        let class_types = std::collections::HashMap::from([
            (301, settings_type),
            (302, &start),
            (304, second_start),
        ]);
        super::exact_path_pattern_settings(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &scope(members),
            &class_types,
        )
    };
    let valid = |frame: PathPatternFrame| read(frame, &settings, &other, MEMBERS.to_vec());
    let bytes = path_pattern_frame(PathPatternFrame::default());
    let classes =
        std::collections::HashMap::from([(301, &settings), (302, &unregistered), (304, &other)]);
    let partial = super::exact_path_pattern_settings(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope(vec![319, 333, 331, 341]),
        &classes,
    )
    .unwrap();
    assert!(partial.start_record_index.is_none() && partial.start_parameter.is_none());
    assert!(partial.flipped.is_some());
    for compact_prefix in [false, true] {
        let settings_read = valid(PathPatternFrame {
            compact_prefix,
            ..PathPatternFrame::default()
        })
        .expect("path-pattern settings");
        assert_eq!(settings_read.settings_record_index, Some(322));
        assert!(settings_read.total_extent.unwrap().value);
        assert!(settings_read.flipped.unwrap().value);
        assert!(!settings_read.path_oriented.unwrap().value);
        assert!(!settings_read.symmetric.unwrap().value);
        assert!(!settings_read.reordered_owners && !settings_read.assumed_frame);
        assert_eq!(settings_read.compute_option.unwrap().value, 2);
        assert_eq!(settings_read.first_distance.unwrap().value.get(), -0.25);
        assert_eq!(settings_read.start_fraction.unwrap().value.get(), 0.5);
        assert_eq!(settings_read.path_group_record_index, Some(333));
        assert_eq!(settings_read.start_record_index, Some(319));
        assert_eq!(settings_read.start_frame_end, Some(524));
        assert!((settings_read.start_parameter.unwrap().value.get() - 0.5).abs() <= f64::EPSILON);
    }
    assert!(valid(PathPatternFrame {
        distance_type: 0,
        ..PathPatternFrame::default()
    })
    .is_some_and(|read| !read.total_extent.unwrap().value));
    // The counted lists before and after the controls set the frame length.
    for (references, instances, elements) in [(1, 2, 3), (1, 3, 4), (1, 1, 2), (0, 6, 0)] {
        for distance_type in [0, 1] {
            let read = valid(PathPatternFrame {
                references,
                instances,
                elements,
                distance_type,
                symmetric: 1,
                ..PathPatternFrame::default()
            })
            .unwrap();
            assert_eq!(read.total_extent.unwrap().value, distance_type == 1);
            assert_eq!(read.compute_option.unwrap().value, 2);
            assert!(read.symmetric.unwrap().value && !read.assumed_frame);
        }
    }
    let members =
        |members: Vec<u32>| read(PathPatternFrame::default(), &settings, &other, members).unwrap();
    let reordered = members(vec![319, 331, 341, 333]);
    assert!(reordered.reordered_owners);
    assert!(reordered.total_extent.unwrap().value);
    assert_eq!(reordered.start_parameter.unwrap().value.get(), 0.5);
    let apart = members(vec![319, 331, 333, 341]);
    assert!(!apart.reordered_owners && apart.settings_record_index == Some(322));
    // Records of 267 and 298 bytes keep the place of their controls when their
    // owners or their lists do not agree with it.
    for unlinked in [vec![319, 341, 331, 333], vec![319, 333]] {
        let fixed = members(unlinked.clone());
        assert!(fixed.assumed_frame && !fixed.reordered_owners);
        assert!(fixed.total_extent.is_some() && fixed.flipped.is_some());
        let listed = PathPatternFrame {
            references: 1,
            ..PathPatternFrame::default()
        };
        let other_length = read(listed, &settings, &other, unlinked).unwrap();
        assert!(other_length.start_parameter.is_some());
        assert!(other_length.settings_record_index.is_none());
    }
    let unclosed = valid(PathPatternFrame {
        instances: 1,
        settings_tail: 16,
        ..PathPatternFrame::default()
    })
    .unwrap();
    assert!(unclosed.assumed_frame && unclosed.total_extent.unwrap().value);
    assert!(unclosed.flipped.unwrap().value && unclosed.path_oriented.is_some());
    let long = PathPatternFrame {
        settings_tail: 31,
        ..PathPatternFrame::default()
    };
    let unclosed = read(long, &settings, &other, vec![319, 331, 341, 333]).unwrap();
    assert!(unclosed.assumed_frame && unclosed.reordered_owners);
    assert!(unclosed.total_extent.unwrap().value && unclosed.flipped.unwrap().value);
    assert!(valid(long).is_some_and(|read| read.settings_record_index.is_none()));
    for frame in [
        PathPatternFrame {
            distance_type: 2,
            ..PathPatternFrame::default()
        },
        PathPatternFrame {
            distance_marker: [0; 4],
            ..PathPatternFrame::default()
        },
    ] {
        let retained = valid(frame).unwrap();
        assert!(retained.total_extent.is_none());
        assert!(retained.flipped.is_some());
        assert!(retained.start_parameter.is_some());
    }
    let retained = valid(PathPatternFrame {
        flip: 2,
        ..PathPatternFrame::default()
    })
    .unwrap();
    assert!(retained.flipped.is_none());
    assert!(retained.total_extent.is_some());
    for frame in [
        PathPatternFrame {
            start_parameter: f64::NAN,
            ..PathPatternFrame::default()
        },
        PathPatternFrame {
            foreign_start_frame: true,
            ..PathPatternFrame::default()
        },
    ] {
        let retained = valid(frame).unwrap();
        assert!(retained.start_parameter.is_none());
        assert!(retained.total_extent.is_some());
        assert!(retained.flipped.is_some());
    }
    for frame in [
        PathPatternFrame {
            marker: 0,
            ..PathPatternFrame::default()
        },
        PathPatternFrame {
            settings_tail: 1,
            ..PathPatternFrame::default()
        },
    ] {
        let retained = valid(frame).unwrap();
        assert!(retained.start_parameter.is_some());
        assert!(retained.flipped.is_none());
    }
    assert!(read(
        PathPatternFrame::default(),
        &old_settings,
        &other,
        MEMBERS.to_vec()
    )
    .is_some_and(|read| read.start_parameter.is_some() && read.settings_record_index.is_none()));
    assert!(read(
        PathPatternFrame::default(),
        &settings,
        &start,
        MEMBERS.to_vec()
    )
    .is_some_and(|settings| settings.start_parameter.is_none() && settings.flipped.is_some()));
    assert!(read(
        PathPatternFrame::default(),
        &settings,
        &newer_start,
        MEMBERS.to_vec()
    )
    .is_some_and(|settings| settings.start_parameter.is_none() && settings.flipped.is_some()));
    assert!(read(
        PathPatternFrame::default(),
        &settings,
        &other,
        vec![320, 333, 331, 341]
    )
    .is_some_and(|settings| settings.start_parameter.is_none() && settings.flipped.is_some()));
    assert!(read(
        PathPatternFrame::default(),
        &settings,
        &other,
        vec![319, 320, 331, 341]
    )
    .is_some_and(|settings| settings.path_group_record_index == Some(333)
        && settings.start_parameter.is_some()));
}
