// SPDX-License-Identifier: Apache-2.0
//! Constant fillet sets of each type version.

use super::super::fillet_set::{fillet_scope_prefix, fillet_set_list, FilletSetNotes};
use crate::design::decode::meta::StreamTypes;
use crate::design::test_support::{indexed_record_offsets_for_test, parameter_owner_wire};
use crate::test_support::indexed_header;
use cadmpeg_f3d_native::records::feature::fillet_set::{
    DesignFilletSet, DesignFilletSetLaw, DesignFilletSetList, DesignFilletSetListForm,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::{RecordedValue, ReferenceRun};
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterDraft, DesignParameterOwner, DesignParameterOwnerWire,
    DesignParameterSource,
};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: u32 = 90;
const SCOPE_TYPE: &str = "A07D5F17-68CB-464D-9935-BF68E98A865F";
const SET_TYPE: &str = "4A557CE2-375C-4F69-AA76-2403109F1493";
const OTHER_TYPE: &str = "00000000-0000-0000-0000-00000000000a";
const SETS: [u32; 2] = [200, 201];
const GROUPS: [u32; 2] = [300, 310];
const RADII: [u32; 2] = [400, 410];
const WEIGHTS: [u32; 2] = [420, 430];
const UNSET: [u8; 4] = [0x5a; 4];

/// One set version: the offsets of its fields after untyped references.
struct Version {
    number: u32,
    flag: usize,
    group: usize,
    radius: usize,
    unset: &'static [usize],
    ordinal: usize,
    weight: Option<usize>,
    length: usize,
}

const VERSIONS: [Version; 5] = [
    Version {
        number: 3,
        flag: 23,
        group: 25,
        radius: 53,
        unset: &[],
        ordinal: 64,
        weight: None,
        length: 68,
    },
    Version {
        number: 4,
        flag: 23,
        group: 26,
        radius: 57,
        unset: &[68, 76],
        ordinal: 72,
        weight: None,
        length: 80,
    },
    Version {
        number: 6,
        flag: 23,
        group: 26,
        radius: 57,
        unset: &[68, 87],
        ordinal: 72,
        weight: Some(76),
        length: 91,
    },
    Version {
        number: 7,
        flag: 23,
        group: 26,
        radius: 58,
        unset: &[69, 88],
        ordinal: 73,
        weight: Some(77),
        length: 92,
    },
    Version {
        number: 9,
        flag: 24,
        group: 27,
        radius: 59,
        unset: &[70, 89],
        ordinal: 74,
        weight: Some(78),
        length: 93,
    },
];

fn reference(record: u32) -> Vec<u8> {
    let mut out = vec![1];
    out.extend(record.to_le_bytes());
    out.extend([0; 6]);
    out
}

fn typed_reference(record: u32, guid: &str) -> Vec<u8> {
    let mut out = vec![1];
    out.extend(u64::from(record).to_le_bytes());
    out.extend(36_u32.to_le_bytes());
    out.extend(guid.bytes());
    out.extend([0; 2]);
    out
}

fn put(frame: &mut [u8], at: usize, bytes: &[u8]) {
    frame[at..at + bytes.len()].copy_from_slice(bytes);
}

impl Version {
    /// Set `place`. The list order of the sets is the reverse of their ordinals.
    fn set(&self, place: usize, flag: u8) -> Vec<u8> {
        let mut frame = Vec::new();
        indexed_header(&mut frame, *b"350", SETS[place]);
        frame.resize(self.length, 0);
        frame[22] = 1;
        frame[self.flag] = flag;
        put(&mut frame, self.group, &reference(GROUPS[place]));
        put(&mut frame, self.radius, &reference(RADII[place]));
        let ordinal = u32::try_from(1 - place).unwrap();
        put(&mut frame, self.ordinal, &ordinal.to_le_bytes());
        for at in self.unset {
            put(&mut frame, *at, &UNSET);
        }
        if let Some(at) = self.weight {
            put(&mut frame, at, &reference(WEIGHTS[place]));
        }
        frame
    }
}

fn scope(flag_run: &[u8]) -> (Vec<u8>, DesignParameterScope) {
    scope_of(&SETS.map(reference), &GROUPS.map(reference), 0, flag_run)
}

fn scope_of(
    sets: &[Vec<u8>],
    groups: &[Vec<u8>],
    compatibility: u32,
    flag_run: &[u8],
) -> (Vec<u8>, DesignParameterScope) {
    let count = |list: &[Vec<u8>]| u32::try_from(list.len()).unwrap().to_le_bytes();
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"336", SCOPE);
    bytes.extend([0; 10]);
    bytes.extend(count(sets));
    bytes.extend(sets.concat());
    bytes.extend(compatibility.to_le_bytes());
    bytes.extend(flag_run);
    bytes.extend(count(groups));
    bytes.extend(groups.concat());
    bytes.extend(36_u32.to_le_bytes());
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Fillet,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(GROUPS.to_vec());
            draft.paired_byte_offset = 400;
            draft.layout_fixture_frame();
        })
        .unwrap();
    let length = usize::try_from(scope.frame_length()).unwrap();
    assert!(length >= bytes.len());
    bytes.resize(length, 0);
    indexed_header(&mut bytes, *b"257", SCOPE);
    (bytes, scope)
}

fn parameters() -> (Vec<DesignParameter>, Vec<DesignParameterOwner>) {
    let kinds = RADII
        .map(|record| (record, "Radius", Some("mm")))
        .into_iter()
        .chain(WEIGHTS.map(|record| (record, "TangencyWeight", None)));
    parameters_of(kinds)
}

fn parameters_of(
    kinds: impl IntoIterator<Item = (u32, &'static str, Option<&'static str>)>,
) -> (Vec<DesignParameter>, Vec<DesignParameterOwner>) {
    (0..)
        .zip(kinds)
        .map(|(local_ordinal, (record, kind, unit))| {
            let stated = DesignParameter::try_from(DesignParameterDraft {
                id: format!("{STREAM}:parameter#{record}"),
                byte_offset: 0,
                class_tag: "293".to_owned().try_into().unwrap(),
                record_index: record + 1,
                source_ordinal: local_ordinal,
                source: DesignParameterSource::new(kind.into(), Some(record), None).unwrap(),
                expression: "1".into(),
                expression_offset: 40,
                source_kind_offset: 60,
                unit: unit.map(|unit| RecordedValue {
                    value: unit.into(),
                    offset: 70,
                }),
                name: format!("d{local_ordinal}"),
                name_offset: 80,
                evaluated_value: 1.0,
                evaluated_value_offset: 90,
            })
            .unwrap();
            let owner = DesignParameterOwner::try_from(DesignParameterOwnerWire {
                local_ordinal,
                ..parameter_owner_wire(STREAM, SCOPE, record)
            })
            .unwrap();
            (stated, owner)
        })
        .unzip()
}

fn read(
    version: impl Into<Option<u32>>,
    flag_run: &[u8],
    sets: &[Vec<u8>; 2],
) -> Option<(DesignFilletSetList, FilletSetNotes)> {
    read_in(2, version.into(), flag_run, sets)
}

fn read_in(
    scope_version: u32,
    version: Option<u32>,
    flag_run: &[u8],
    sets: &[Vec<u8>; 2],
) -> Option<(DesignFilletSetList, FilletSetNotes)> {
    read_scope(scope(flag_run), scope_version, version, sets, parameters())
}

fn read_scope(
    scope: (Vec<u8>, DesignParameterScope),
    scope_version: u32,
    version: Option<u32>,
    sets: &[Vec<u8>],
    parameters: (Vec<DesignParameter>, Vec<DesignParameterOwner>),
) -> Option<(DesignFilletSetList, FilletSetNotes)> {
    let types = std::iter::once((u64::from(SCOPE), (SCOPE_TYPE, scope_version)))
        .chain(
            version
                .into_iter()
                .flat_map(|version| SETS.map(|set| (u64::from(set), (SET_TYPE, version)))),
        )
        .collect::<StreamTypes<'_>>();
    read_typed(scope, &types, sets, parameters)
}

fn read_typed(
    (mut bytes, scope): (Vec<u8>, DesignParameterScope),
    types: &StreamTypes<'_>,
    sets: &[Vec<u8>],
    (parameters, owners): (Vec<DesignParameter>, Vec<DesignParameterOwner>),
) -> Option<(DesignFilletSetList, FilletSetNotes)> {
    bytes.extend(sets.concat());
    indexed_header(&mut bytes, *b"257", 500);
    let records = indexed_record_offsets_for_test(&bytes);
    fillet_set_list(&bytes, &records, &scope, &parameters, &owners, types)
}

const RUN: [u8; 11] = [1, 1, 0, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a];
const CURRENT_RUN: [u8; 12] = [1, 0, 1, 0, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a];

#[test]
fn the_type_version_of_a_set_selects_its_layout() {
    for version in &VERSIONS {
        let number = version.number;
        let (list, notes) = read(number, &RUN, &[version.set(0, 0), version.set(1, 1)])
            .unwrap_or_else(|| panic!("version {number}"));
        assert!(notes.earlier_form_assumed, "{number}");
        assert_eq!(list.form, DesignFilletSetListForm::Compact);
        assert!(list.rolling_ball_corner);
        for (place, set) in list.sets.iter().enumerate() {
            assert_eq!(set.group_record_index, GROUPS[place], "{number}");
            assert_eq!(
                set.law,
                DesignFilletSetLaw::Constant {
                    radius_owner_record_index: RADII[place]
                },
                "{number}"
            );
            assert_eq!(
                set.tangency_weight_owner_record_index,
                version.weight.map(|_| WEIGHTS[place]),
                "{number}"
            );
            assert_eq!(set.tangent_chain, Some(place == 1), "{number}");
            assert_eq!(set.curvature_continuity, None, "{number}");
            assert_eq!(set.frame_length, u64::try_from(version.length).unwrap());
            assert!(set.frame_length_matches_law() && set.options_match_law());
        }
        let stated = if version.weight.is_some() { 2 } else { 0 };
        assert_eq!(list.treating_sets().len(), stated, "{number}");
    }
}

#[test]
fn a_set_without_a_flag_an_ordinal_and_unset_bytes_has_the_short_form() {
    let version = &VERSIONS[1];
    let short = [0, 1].map(|place| {
        let mut frame = version.set(place, 0);
        frame[68..80].fill(0);
        indexed_header(&mut frame, *b"259", GROUPS[place]);
        frame
    });
    let is_short = |run: &[u8], sets: &[Vec<u8>; 2]| {
        let (list, notes) = read(version.number, run, sets).expect("a list of two sets");
        assert!(notes.earlier_form_assumed);
        let short = list.sets.iter().map(DesignFilletSet::is_short_constant);
        (short.collect::<Vec<_>>(), list.projects_short_sets(GROUPS))
    };
    assert_eq!(is_short(&RUN, &short), (vec![true, true], true));
    assert_eq!(is_short(&CURRENT_RUN, &short), (vec![false, false], false));
    for at in [23, 68, 76] {
        let mut sets = short.clone();
        sets[0][at] = 1;
        assert_eq!(is_short(&RUN, &sets), (vec![false, false], false), "{at}");
    }
    let mut unnamed = short.clone();
    unnamed[0].truncate(version.length);
    let mut typed = short.clone();
    typed[0].splice(
        version.group..version.group + 11,
        typed_reference(GROUPS[0], OTHER_TYPE),
    );
    for sets in [unnamed, typed] {
        assert_eq!(is_short(&RUN, &sets), (vec![false, false], false));
    }
    for (at, value) in [(0, 0), (1, 0)] {
        let mut run = RUN;
        run[at] = value;
        assert_eq!(is_short(&run, &short), (vec![false, false], false), "{at}");
    }
    let typed_list = GROUPS.map(|group| typed_reference(group, OTHER_TYPE));
    let (list, _) = read_scope(
        scope_of(&SETS.map(reference), &typed_list, 0, &RUN),
        2,
        Some(version.number),
        &short,
        parameters(),
    )
    .expect("a list of two sets");
    assert!(!list.sets.iter().any(DesignFilletSet::is_short_constant));

    let beside = |stored: &Version, ordinal: u32| {
        let mut frame = stored.set(0, 0);
        put(&mut frame, stored.ordinal, &ordinal.to_le_bytes());
        [frame, short[1].clone()]
    };
    let (version_6, version_9) = (&VERSIONS[2], &VERSIONS[4]);
    for (sets, is_kept) in [
        (beside(version_9, 0), true),
        ([current_set(0), short[1].clone()], true),
        (beside(version_9, 1), false),
        (beside(version_6, 0), false),
    ] {
        assert_eq!(is_short(&RUN, &sets), (vec![false, is_kept], false));
    }
}

#[test]
fn a_set_in_the_layout_of_another_version_is_read_and_charged() {
    for stored in &VERSIONS {
        for number in VERSIONS.iter().map(|version| version.number).chain([10]) {
            let sets = [stored.set(0, 0), stored.set(1, 0)];
            let (list, notes) = read(number, &RUN, &sets)
                .unwrap_or_else(|| panic!("stored {}, registered {number}", stored.number));
            assert!(notes.earlier_form_assumed);
            for (place, set) in list.sets.iter().enumerate() {
                assert_eq!(set.group_record_index, GROUPS[place]);
                assert_eq!(set.frame_length, u64::try_from(stored.length).unwrap());
            }
        }
    }
}

#[test]
fn a_reference_with_an_inline_type_moves_the_fields_after_it() {
    for version in &VERSIONS {
        let weight = version.weight.map(|at| (at, WEIGHTS));
        for (at, records) in [(version.group, GROUPS), (version.radius, RADII)]
            .into_iter()
            .chain(weight)
        {
            let sets = [0, 1].map(|place| {
                let mut frame = version.set(place, 0);
                frame.splice(at..at + 11, typed_reference(records[place], OTHER_TYPE));
                frame
            });
            let (list, notes) = read(version.number, &RUN, &sets)
                .unwrap_or_else(|| panic!("version {}, offset {at}", version.number));
            assert!(notes.earlier_form_assumed);
            for (place, set) in list.sets.iter().enumerate() {
                assert_eq!(set.group_record_index, GROUPS[place]);
                assert_eq!(
                    set.law,
                    DesignFilletSetLaw::Constant {
                        radius_owner_record_index: RADII[place]
                    }
                );
                assert_eq!(
                    set.frame_length,
                    u64::try_from(version.length + 40).unwrap()
                );
                assert!(set.frame_length_matches_law());
            }
        }
    }
}

#[test]
fn an_inline_type_in_a_list_of_the_scope_is_charged() {
    let plain = (SETS.map(reference), GROUPS.map(reference));
    let typed = (
        SETS.map(|set| typed_reference(set, SET_TYPE)),
        GROUPS.map(|group| typed_reference(group, OTHER_TYPE)),
    );
    for (sets, groups, assumed) in [
        (&plain.0, &plain.1, false),
        (&typed.0, &plain.1, true),
        (&plain.0, &typed.1, true),
    ] {
        let (list, notes) = read_scope(
            scope_of(sets, groups, 0, &CURRENT_RUN),
            3,
            Some(10),
            &[current_set(0), current_set(1)],
            parameters(),
        )
        .expect("a list of two sets");
        assert_eq!(notes.earlier_form_assumed, assumed);
        for (place, set) in list.sets.iter().enumerate() {
            assert_eq!(set.record_index, SETS[place]);
            assert_eq!(set.group_record_index, GROUPS[place]);
        }
    }
}

#[test]
fn the_asymmetric_form_without_a_weight_is_charged_for_each_version() {
    let mut frame = Vec::new();
    indexed_header(&mut frame, *b"350", SETS[0]);
    frame.resize(97, 0);
    frame[21] = 1;
    put(&mut frame, 27, &1_u32.to_le_bytes());
    put(&mut frame, 31, &reference(RADII[0]));
    put(&mut frame, 42, &reference(RADII[1]));
    put(&mut frame, 72, &reference(GROUPS[0]));
    put(&mut frame, 84, &2_u32.to_le_bytes());
    put(&mut frame, 93, &3_u32.to_le_bytes());
    for version in [None, Some(7), Some(9), Some(10)] {
        let (list, notes) = read_scope(
            scope_of(
                &[reference(SETS[0])],
                &[reference(GROUPS[0])],
                1,
                &CURRENT_RUN,
            ),
            3,
            version,
            std::slice::from_ref(&frame),
            parameters_of([
                (RADII[0], "EdgeOffset1", Some("mm")),
                (RADII[1], "EdgeOffset2", Some("mm")),
            ]),
        )
        .unwrap_or_else(|| panic!("version {version:?}"));
        assert!(notes.earlier_form_assumed, "version {version:?}");
        assert_eq!(
            list.sets[0].law,
            DesignFilletSetLaw::Asymmetric {
                offset_one_owner_record_index: RADII[0],
                offset_two_owner_record_index: RADII[1],
                reversed: false,
            }
        );
    }
}

#[test]
fn both_bytes_of_a_compact_flag_run_are_read_and_reported() {
    let version = &VERSIONS[4];
    for (corner, flag) in [(0, 1), (1, 0), (0, 0), (1, 1)] {
        let mut run = RUN;
        run[0] = corner;
        run[1] = flag;
        let (list, notes) =
            read(9, &run, &[version.set(0, 0), version.set(1, 0)]).expect("a list of two sets");
        assert_eq!(list.form, DesignFilletSetListForm::Compact);
        assert_eq!(list.rolling_ball_corner, corner == 1);
        assert!(notes.earlier_form_assumed);
        assert_eq!(notes.run_flag_clear, flag == 0);
        assert!(!notes.padding_assumed);
    }
    let mut run = RUN;
    run[0] = 2;
    assert!(read(9, &run, &[version.set(0, 0), version.set(1, 0)]).is_none());
}

#[test]
fn a_set_without_a_known_version_takes_the_one_layout_that_fits() {
    for stored in &VERSIONS {
        for version in [None, Some(5), Some(8)] {
            let sets = [stored.set(0, 0), stored.set(1, 0)];
            let (list, notes) = read(version, &RUN, &sets)
                .unwrap_or_else(|| panic!("stored {}, version {version:?}", stored.number));
            assert!(notes.earlier_form_assumed);
            for (place, set) in list.sets.iter().enumerate() {
                assert_eq!(set.group_record_index, GROUPS[place]);
                assert_eq!(set.frame_length, u64::try_from(stored.length).unwrap());
            }
        }
    }
}

#[test]
fn a_prefix_without_a_set_gives_no_list() {
    let (mut bytes, scope) = scope(&RUN);
    let prefix = [
        &[0; 10][..],
        &0_u32.to_le_bytes(),
        &0_u32.to_le_bytes(),
        &RUN,
        &0_u32.to_le_bytes(),
        &36_u32.to_le_bytes(),
    ]
    .concat();
    put(&mut bytes, 11, &prefix);
    let records = indexed_record_offsets_for_test(&bytes);
    let types = std::iter::once((u64::from(SCOPE), (SCOPE_TYPE, 2))).collect::<StreamTypes<'_>>();
    let prefix = fillet_scope_prefix(&bytes, &scope, &types).expect("a prefix of no sets");
    assert!(prefix.set_references.is_empty());
    assert!(fillet_set_list(&bytes, &records, &scope, &[], &[], &types).is_none());
}

#[test]
fn a_set_without_a_weight_and_an_order_takes_its_place_beside_another_set() {
    let (compact, short) = (&VERSIONS[4], &VERSIONS[1]);
    let zeroed = |version: &Version, place: usize| {
        let mut frame = version.set(place, 0);
        put(&mut frame, version.ordinal, &[0; 4]);
        frame
    };
    for first in [zeroed(compact, 0), current_set(0)] {
        let (list, notes) = read(None, &RUN, &[first, zeroed(short, 1)]).expect("a mixed list");
        assert!(notes.earlier_form_assumed);
        for (place, set) in list.sets.iter().enumerate() {
            assert_eq!(set.group_record_index, GROUPS[place]);
        }
    }
    let both_first = [zeroed(short, 0), zeroed(compact, 1)];
    assert!(read(None, &RUN, &both_first).is_none());
}

#[test]
fn unweighted_sets_that_store_only_zero_ordinals_keep_the_list_order() {
    for version in &VERSIONS {
        let sets = [0, 1].map(|place| {
            let mut frame = version.set(place, 0);
            put(&mut frame, version.ordinal, &[0; 4]);
            frame
        });
        let list = read(version.number, &RUN, &sets);
        assert_eq!(
            list.is_some(),
            version.weight.is_none(),
            "{}",
            version.number
        );
        if let Some((list, notes)) = list {
            assert!(notes.earlier_form_assumed);
            assert_eq!(
                list.sets
                    .iter()
                    .map(|set| set.group_record_index)
                    .collect::<Vec<_>>(),
                GROUPS
            );
        }
    }
}

/// A constant set in the current form.
fn current_set(place: usize) -> Vec<u8> {
    let mut frame = Vec::new();
    indexed_header(&mut frame, *b"350", SETS[place]);
    frame.extend([0; 10]);
    frame.extend([0, 0, 1, 0, 0, 1, 0, 0]);
    frame.extend(reference(GROUPS[place]));
    frame.extend([0; 3 + 5 * 4]);
    frame.extend(reference(RADII[place]));
    frame.extend(UNSET);
    frame.extend(u32::try_from(place).unwrap().to_le_bytes());
    frame.extend(reference(WEIGHTS[place]));
    frame.extend(UNSET);
    assert_eq!(frame.len(), 97);
    frame
}

#[test]
fn only_the_current_run_and_the_current_form_of_version_10_are_read_without_a_charge() {
    let runs = [
        (&CURRENT_RUN[..], DesignFilletSetListForm::Current),
        (&RUN[..], DesignFilletSetListForm::Compact),
    ];
    for (run, form) in runs {
        for scope_version in [1, 2, 3, 4] {
            for version in [None, Some(10)]
                .into_iter()
                .chain([3, 4, 5, 6, 7, 8, 9].map(Some))
            {
                let sets = [current_set(0), current_set(1)];
                let (list, notes) = read_in(scope_version, version, run, &sets)
                    .unwrap_or_else(|| panic!("scope {scope_version}, set {version:?}"));
                assert_eq!(list.form, form);
                let settled = form == DesignFilletSetListForm::Current
                    && scope_version == 3
                    && matches!(version, None | Some(10));
                assert_eq!(
                    notes.earlier_form_assumed, !settled,
                    "{form:?}, scope {scope_version}, set {version:?}"
                );
                assert!(!notes.run_flag_clear);
                for set in &list.sets {
                    assert_eq!(set.curvature_continuity, Some(false));
                    assert_eq!(set.tangent_chain, Some(true));
                }
            }
        }
    }
}

#[test]
fn a_scope_or_a_set_of_another_registered_type_is_charged() {
    for (scope_type, set_type, assumed) in [
        (SCOPE_TYPE, SET_TYPE, false),
        (OTHER_TYPE, SET_TYPE, true),
        (SCOPE_TYPE, OTHER_TYPE, true),
    ] {
        let types = std::iter::once((u64::from(SCOPE), (scope_type, 3)))
            .chain(SETS.map(|set| (u64::from(set), (set_type, 10))))
            .collect::<StreamTypes<'_>>();
        let sets = [current_set(0), current_set(1)];
        let (list, notes) = read_typed(scope(&CURRENT_RUN), &types, &sets, parameters())
            .expect("a list of two sets");
        assert_eq!(notes.earlier_form_assumed, assumed);
        assert_eq!(list.sets.len(), 2);
    }
}
