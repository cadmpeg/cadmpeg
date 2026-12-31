// SPDX-License-Identifier: Apache-2.0

use super::{
    open, ColouredComponent, ComponentName, Components, DisplayState, DisplayStates, Stated,
};
use crate::carchive::reader::WalkedEntity;
use crate::test_support::visual_states::{Shown, State, VisualStates};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

const TWO: &[State<'_>] = &[(2, "<Default>_Display State 1"), (3, "Display State-2")];
const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// The components, or the offset where the reading stops.
fn read(bytes: &[u8], key: u32) -> (DisplayStates, Result<Vec<ColouredComponent>, usize>) {
    let (states, components) = components(bytes, Some(key));
    let read = components.stopped_at.map_or(Ok(components.read), Err);
    (states, read)
}

fn components(bytes: &[u8], key: Option<u32>) -> (DisplayStates, Components) {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service()).unwrap();
    let stream = open(&ctx, bytes).unwrap().unwrap();
    let states = stream.states.clone();
    (states, stream.components(key).unwrap())
}

/// Where the first object of `class` stands.
fn first_of(bytes: &[u8], class: &str) -> usize {
    let mut windows = bytes.windows(class.len());
    windows.position(|name| name == class.as_bytes()).unwrap() - 6
}

fn colours(bytes: &[u8], key: u32) -> Vec<Option<u32>> {
    let components = read(bytes, key).1.unwrap();
    components
        .iter()
        .map(|component| Some(component.colour.as_ref()?.packed))
        .collect()
}

#[test]
fn a_stream_lists_its_display_states_and_the_one_each_configuration_shows() {
    let bytes = VisualStates::new(&[(0, 2), (4, 3)], TWO).bytes();
    let state = |key, name: &str| DisplayState {
        key,
        name: name.into(),
    };
    assert_eq!(
        read(&bytes, 2).0,
        DisplayStates {
            shown: vec![(0, 2), (4, 3)],
            states: vec![
                state(2, "<Default>_Display State 1"),
                state(3, "Display State-2"),
            ],
        }
    );
}

#[test]
fn an_opaque_word_of_the_list_does_not_end_the_reading() {
    let bytes = VisualStates::single().part(&[Shown::Rgb(RED)]).bytes();
    let whole = read(&bytes, 1);
    let list = first_of(&bytes, "visStateKeyData_c") + 6 + "visStateKeyData_c".len();
    let list_end = first_of(&bytes, "moCompHolder_c") - 8;
    // The word, the link, the third word of the row, and the end.
    for at in [list, list + 4, list + 20, list_end] {
        let mut changed = bytes.clone();
        changed[at..at + 4].copy_from_slice(&7_u32.to_le_bytes());
        assert_ne!(changed, bytes);
        assert_eq!(read(&changed, 1), whole, "{at}");
    }
}

#[test]
fn the_version_of_the_stream_selects_the_words_of_a_display_state() {
    let new = |version| VisualStates::of_version(version, &[(0, 2), (4, 3)], TWO).bytes();
    let states = read(&new(14_000), 2).0;
    for version in [4700, 6000, 7000, 8000, 19_000] {
        let (read, components) = read(&new(version), 2);
        assert_eq!(read, states, "{version}");
        assert_eq!(components, Ok(Vec::new()), "{version}");
    }
}

#[test]
fn a_colour_ends_as_the_version_of_the_stream_selects() {
    let read_colours = |stream: VisualStates| {
        let shown = [Shown::Rgb(RED), Shown::Rgb(BLUE)];
        let stream = stream.part(&shown).feature(36, 10, &shown);
        colours(&stream.bytes(), 3)
    };
    let new = |version| VisualStates::of_version(version, &[(0, 2), (4, 3)], TWO);
    let blue = [Some(0xff_0000); 2];
    for version in [
        4700, 6000, 9000, 10_000, 11_000, 12_000, 13_000, 14_000, 15_000, 17_000, 19_000,
    ] {
        assert_eq!(read_colours(new(version)), blue, "{version}");
        assert_eq!(
            read_colours(new(version).with_appearance()),
            blue,
            "{version} with an appearance"
        );
    }
    assert_eq!(read_colours(new(13_000).with_earlier_end()), blue);
    for version in [12_000, 14_000, 15_000, 19_000] {
        let shown = [Shown::Rgb(RED), Shown::Rgb(BLUE)];
        let stream = new(version).with_earlier_end().part(&shown).bytes();
        let (_, components) = components(&stream, Some(3));
        assert!(components.read.is_empty(), "{version}");
        assert!(components.stopped_at.is_some(), "{version}");
    }
    assert_eq!(
        read_colours(new(13_000).with_earlier_end().with_appearance()),
        blue
    );
}

#[test]
fn a_component_states_a_colour_for_each_display_state() {
    let bytes = VisualStates::new(&[(0, 2), (4, 3)], TWO)
        .part(&[Shown::Rgb(RED), Shown::Rgb(BLUE)])
        .feature(36, 10, &[Shown::Before(1), Shown::Before(0)])
        .feature(37, 10, &[Shown::Nothing, Shown::Rgb(RED)])
        .bytes();
    assert_eq!(colours(&bytes, 2), [Some(0xff), Some(0xff_0000), None]);
    assert_eq!(
        colours(&bytes, 3),
        [Some(0xff_0000), Some(0xff), Some(0xff)]
    );
}

#[test]
fn a_component_names_the_part_a_feature_or_a_face() {
    let bytes = VisualStates::single()
        .part(&[Shown::Rgb(RED)])
        .feature(36, 10, &[Shown::Nothing])
        .face([36, 10], [2, 0, 7], &[Shown::Rgb(BLUE)])
        .feature(37, 11, &[Shown::Before(0)])
        .body(&[], &[Shown::Nothing])
        .body(&[107, 108], &[Shown::Rgb(RED)])
        .bytes();
    let components = read(&bytes, 1).1.unwrap();
    assert_eq!(components[0].names, ComponentName::Part);
    assert_eq!(
        components[1].names,
        ComponentName::Feature {
            source: 36,
            timestamp: 10
        }
    );
    let ComponentName::Entity(Some(WalkedEntity::Face(list))) = &components[2].names else {
        panic!("{:?}", components[2].names);
    };
    assert_eq!(list[1..3], [36, 10]);
    assert_eq!(components[3].colour, components[2].colour);
    for (component, ids) in components[4..].iter().zip([vec![], vec![107, 108]]) {
        let body = WalkedEntity::BodyIds(ids);
        assert_eq!(component.names, ComponentName::Entity(Some(body)));
    }
    let colour = components[5].colour.as_ref().unwrap();
    assert_eq!((colour.packed, &colour.image), (0xff, &None));
}

/// What can follow a face component, with a colour.
const FOLLOWING: [fn(VisualStates) -> VisualStates; 5] = [
    |stream| stream.part(&[Shown::Rgb(RED)]),
    |stream| stream.feature(36, 10, &[Shown::Rgb(RED)]),
    |stream| stream.solid_body(502, &[Shown::Rgb(RED)]),
    |stream| stream.surface_body(502, &[Shown::Rgb(RED)]),
    |stream| stream.face([36, 10], [2, 0, 8], &[Shown::Rgb(RED)]),
];

/// The colours in a stream of `version` that has the components of `add`, with the end of a face
/// and without it.
fn with_and_without_face_end(
    version: u32,
    add: impl Fn(VisualStates) -> VisualStates,
) -> [Vec<Option<u32>>; 2] {
    let stream = VisualStates::of_version(version, &[(0, 1)], &[(1, "A")]);
    [stream.clone(), stream.without_face_end()].map(|stream| colours(&add(stream).bytes(), 1))
}

#[test]
fn a_face_without_an_entry_does_not_end_the_reading() {
    let red = Some(0xff);
    let bare = |stream: VisualStates| stream.face([36, 10], [2, 0, 7], &[Shown::Absent]);
    for version in [4700, 8000, 11_000, 12_000, 13_000, 14_000, 15_000, 19_000] {
        for (at, follow) in FOLLOWING.iter().enumerate() {
            for (read, expected) in [
                (
                    with_and_without_face_end(version, |stream| follow(bare(stream))),
                    vec![None, red],
                ),
                (
                    with_and_without_face_end(version, |stream| follow(bare(bare(stream)))),
                    vec![None, None, red],
                ),
                (
                    with_and_without_face_end(version, |stream| bare(follow(stream))),
                    vec![red, None],
                ),
            ] {
                assert_eq!(read, [expected.clone(), expected], "{version}, {at}");
            }
        }
    }
}

#[test]
fn a_face_with_an_entry_reads_with_its_end_and_without_it() {
    let red = Some(0xff);
    for version in [4700, 8000, 12_000, 14_000, 19_000] {
        let read = with_and_without_face_end(version, |stream| {
            stream
                .face([36, 10], [2, 0, 7], &[Shown::Rgb(RED)])
                .face([36, 10], [2, 0, 8], &[Shown::Before(0)])
                .face([36, 10], [2, 0, 9], &[Shown::Nothing])
        });
        assert_eq!(read, [[red, red, None]; 2], "{version}");
    }
}

#[test]
fn the_last_face_without_an_entry_ends_before_any_number_of_strings() {
    for strings in [0, 1, 5, 0x80, 0x81, 0x100, 0x1_0000, 0x2_0000] {
        for version in [8000, 12_000, 14_000, 19_000] {
            let read = with_and_without_face_end(version, |stream| {
                stream
                    .with_string_count(strings)
                    .solid_body(502, &[Shown::Rgb(RED)])
                    .face([36, 10], [2, 0, 7], &[Shown::Absent])
            });
            assert_eq!(read, [[Some(0xff), None]; 2], "{version}, {strings:#x}");
        }
    }
}

#[test]
fn a_face_without_an_entry_leaves_a_wrong_end_of_the_list_a_stop() {
    let stream = VisualStates::single();
    for stream in [stream.clone(), stream.without_face_end()] {
        let face = |stream: VisualStates| stream.face([36, 10], [2, 0, 7], &[Shown::Absent]);
        let body = |stream: VisualStates| stream.solid_body(502, &[Shown::Rgb(RED)]);
        for stream in [
            // The end of the list and a part of the count are cut off.
            face(body(stream.clone())).without_the_last(11),
            face(body(stream.clone())).with_excess_count(1),
            body(face(body(stream.clone()))).with_excess_count(-1),
            face(body(stream.clone())).unknown(),
        ] {
            let components = components(&stream.bytes(), Some(1)).1;
            assert!(components.stopped_at.is_some());
            let body = components.read[0].colour.as_ref();
            assert_eq!(body.unwrap().packed, 0xff);
        }
        let whole = face(stream).without_the_last(4).bytes();
        assert_eq!(colours(&whole, 1), [None]);
    }
}

#[test]
fn a_display_state_that_a_component_states_twice_has_one_colour() {
    let twice = VisualStates::new(&[(0, 2)], &[(2, "A"), (2, "B")]);
    let same = twice.clone().part(&[Shown::Rgb(RED), Shown::Rgb(RED)]);
    assert_eq!(colours(&same.bytes(), 2), [Some(0xff)]);
    let two = twice.part(&[Shown::Rgb(RED), Shown::Rgb(BLUE)]).bytes();
    let components = read(&two, 2).1.unwrap();
    let reason = "the component states two colours for the display state";
    assert_eq!(components[0].stated, Stated::Unclear(reason));
    assert_eq!(components[0].colour, None);
}

#[test]
fn a_component_without_the_display_state_has_the_colour_of_all_its_states() {
    let bytes = VisualStates::new(&[(0, 2)], TWO)
        .part(&[Shown::Rgb(RED), Shown::Rgb(BLUE)])
        .feature(36, 10, &[Shown::Rgb(RED), Shown::Before(0)])
        .feature(37, 10, &[Shown::Nothing, Shown::Rgb(RED)])
        .feature(38, 10, &[Shown::Nothing, Shown::Nothing])
        .feature(39, 10, &[Shown::Rgb(RED), Shown::Absent])
        .feature(40, 10, &[Shown::Absent, Shown::Absent])
        .bytes();
    let read = |key| {
        let read = components(&bytes, key).1.read;
        let row = |row: ColouredComponent| {
            let known = !matches!(row.stated, Stated::Unclear(_));
            known.then_some((row.stated, row.colour.map(|colour| colour.packed)))
        };
        read.into_iter().map(row).collect::<Vec<_>>()
    };
    let shown = |colour| Some((Stated::Shown, colour));
    let others = |colour| Some((Stated::Others, colour));
    let red = Some(0xff);
    let blue = Some(0xff_0000);
    assert_eq!(
        read(Some(3)),
        [
            shown(blue),
            shown(red),
            shown(red),
            shown(None),
            others(red),
            shown(None)
        ]
    );
    for key in [None, Some(4)] {
        let expected = [
            None,
            others(red),
            None,
            others(None),
            others(red),
            shown(None),
        ];
        assert_eq!(read(key), expected, "{key:?}");
    }
}

#[test]
fn a_reference_to_an_object_that_is_no_colour_attribute_costs_one_colour() {
    let mut bytes = VisualStates::new(&[(0, 2), (4, 3)], TWO)
        .part(&[Shown::Rgb(RED), Shown::Rgb(BLUE)])
        .feature(36, 10, &[Shown::Before(0), Shown::Before(1)])
        .feature(37, 10, &[Shown::Rgb(BLUE), Shown::Nothing])
        .bytes();
    let blue = Some(0xff_0000);
    assert_eq!(colours(&bytes, 2), [Some(0xff), Some(0xff), blue]);
    let colour_attribute = 8_u16.to_le_bytes();
    let entry = [
        2,
        0,
        0,
        0,
        2,
        0,
        0,
        0,
        colour_attribute[0],
        colour_attribute[1],
    ];
    let at = bytes
        .windows(entry.len())
        .rposition(|window| window == entry)
        .unwrap();
    for index in [6, 0x7f00_u16] {
        bytes[at + 8..at + 10].copy_from_slice(&index.to_le_bytes());
        assert_eq!(colours(&bytes, 2), [Some(0xff), None, blue], "{index}");
        let stated = read(&bytes, 2).1.unwrap()[1].stated;
        assert!(matches!(stated, Stated::Unclear(_)), "{index}: {stated:?}");
    }
}

#[test]
fn the_reading_stops_at_a_packed_colour_with_a_fourth_byte() {
    let mut bytes = VisualStates::single().part(&[Shown::Rgb(RED)]).bytes();
    let name = b"moVisualProperties_c";
    let at = bytes.windows(name.len()).position(|window| window == name);
    let high = at.unwrap() + name.len() + 3;
    assert_eq!(bytes[high - 3..=high], [255, 0, 0, 0]);
    bytes[high] = 1;
    assert_eq!(read(&bytes, 1).1, Err(first_of(&bytes, "moCompHolder_c")));
}

#[test]
fn the_reading_stops_where_a_zero_word_does_not_end_the_components() {
    let mut bytes = VisualStates::single().part(&[Shown::Rgb(RED)]).bytes();
    let end = bytes.len() - 8;
    assert!(read(&bytes, 1).1.is_ok());
    bytes[end] = 1;
    assert_eq!(read(&bytes, 1).1, Err(end));
    assert_eq!(read(&bytes[..end], 1).1, Err(end));
}

#[test]
fn a_stream_that_is_cut_off_gives_the_components_before_the_cut() {
    let bytes = VisualStates::new(&[(0, 2), (4, 3)], TWO)
        .part(&[Shown::Rgb(RED), Shown::Rgb(BLUE)])
        .feature(36, 10, &[Shown::Before(1), Shown::Nothing])
        .face([36, 10], [2, 0, 7], &[Shown::Rgb(BLUE), Shown::Rgb(RED)])
        .body(&[107], &[Shown::Before(0), Shown::Nothing])
        .bytes();
    let components = |bytes: &[u8]| {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
        let stream = open(&ctx, bytes).unwrap()?;
        Some(stream.components(Some(2)).unwrap())
    };
    // A count of strings follows the word that ends the components.
    let end = bytes.len() - 4;
    let whole = components(&bytes[..end]).unwrap();
    assert_eq!((whole.read.len(), whole.stopped_at), (4, None));
    let ends = whole.read.iter().skip(1).map(|component| component.at);
    let ends: Vec<_> = ends.chain([end - 4]).collect();
    let list_end = whole.read[0].at - 4;
    for cut in 0..end {
        let Some(part) = components(&bytes[..cut]) else {
            assert!(cut < list_end, "cut at {cut}");
            continue;
        };
        assert!(cut >= list_end, "cut at {cut}");
        assert!(part.stopped_at.is_some(), "cut at {cut}");
        let before = ends
            .iter()
            .filter(|component_end| **component_end <= cut)
            .count();
        assert_eq!(part.read, whole.read[..before], "cut at {cut}");
    }
    for at in 0..end {
        for change in [0x01, 0x80, 0xff] {
            let mut changed = bytes.clone();
            changed[at] ^= change;
            components(&changed);
        }
    }
}

#[test]
fn a_stream_without_the_list_of_display_states_does_not_open() {
    let arena = DecodeArena::new();
    for bytes in [&b""[..], &[0; 4], &[0; 64]] {
        let (ctx, _) =
            DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service()).unwrap();
        assert!(open(&ctx, bytes).unwrap().is_none());
    }
}

#[test]
fn a_colour_names_the_texture_image_above_it() {
    let wood = Shown::Image([255; 3], "C:\\wood\\teak.jpg");
    for version in [9000, 12_000, 14_000, 15_000, 19_000] {
        let stream = VisualStates::of_version(version, &[(0, 2)], TWO);
        let bytes = stream
            .part(&[wood, Shown::Rgb(RED)])
            .feature(36, 10, &[Shown::Before(0), Shown::Nothing])
            .bytes();
        let components = read(&bytes, 2).1.unwrap();
        for component in &components {
            let colour = component.colour.as_ref().unwrap();
            let image = colour.image.as_deref();
            let expected = (0xff_ffff, Some("C:\\wood\\teak.jpg"));
            assert_eq!((colour.packed, image), expected, "{version}");
        }
    }
}

#[test]
fn a_component_that_nests_too_deep_ends_the_reading() {
    let part = VisualStates::single().part(&[Shown::Rgb(RED)]);
    let start = part.clone().bytes().len() - 8;
    let mut bytes = part.face([36, 10], [2, 0, 7], &[Shown::Rgb(BLUE)]).bytes();
    bytes.truncate(start);
    for _ in 0..400 {
        crate::test_support::put_class_declaration(&mut bytes, 1, "moCompFace_c");
    }
    let components = components(&bytes, Some(1)).1;
    assert_eq!(components.stopped_at, Some(start));
    assert_eq!(components.read.len(), 1);
}

#[test]
fn a_wrong_number_of_components_ends_the_reading_after_those_that_are_there() {
    let stream =
        VisualStates::single()
            .part(&[Shown::Rgb(RED)])
            .feature(36, 10, &[Shown::Rgb(BLUE)]);
    for (excess, read) in [(-1, 1), (0, 2), (1, 2)] {
        let bytes = stream.clone().with_excess_count(excess).bytes();
        let components = components(&bytes, Some(1)).1;
        assert_eq!(components.read.len(), read, "{excess}");
        assert_eq!(components.stopped_at.is_some(), excess != 0, "{excess}");
    }
}
