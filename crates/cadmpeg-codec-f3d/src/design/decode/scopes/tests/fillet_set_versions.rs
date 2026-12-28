// SPDX-License-Identifier: Apache-2.0
//! Constant fillet sets of each type version, in scopes of version 2.

use super::super::fillet_set::{fillet_set_list, FilletSetNotes};
use crate::design::decode::meta::StreamTypes;
use crate::design::test_support::{indexed_record_offsets_for_test, parameter_owner_wire};
use crate::test_support::indexed_header;
use cadmpeg_f3d_native::records::feature::fillet_set::{
    DesignFilletSetLaw, DesignFilletSetList, DesignFilletSetListForm,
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
const SET_TYPE: &str = "4A557CE2-375C-4F69-AA76-2403109F1491";
const GROUP_TYPE: &str = "00000000-0000-0000-0000-00000000000a";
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
    assumed: bool,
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
        assumed: true,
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
        assumed: true,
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
        assumed: true,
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
        assumed: true,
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
        assumed: false,
    },
];

fn reference(record: u32) -> Vec<u8> {
    let mut out = vec![1];
    out.extend(record.to_le_bytes());
    out.extend([0; 6]);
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
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"336", SCOPE);
    bytes.extend([0; 10]);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(SETS.into_iter().flat_map(reference));
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(flag_run);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(GROUPS.into_iter().flat_map(reference));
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
                unit: unit.map(|unit: &str| RecordedValue {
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
    let version = version.into();
    let (mut bytes, scope) = scope(flag_run);
    bytes.extend(sets.concat());
    indexed_header(&mut bytes, *b"257", 500);
    let types = std::iter::once((u64::from(SCOPE), (SCOPE_TYPE, 2)))
        .chain(
            version
                .into_iter()
                .flat_map(|version| SETS.map(|set| (u64::from(set), (SET_TYPE, version)))),
        )
        .collect::<StreamTypes<'_>>();
    let records = indexed_record_offsets_for_test(&bytes);
    let (parameters, owners) = parameters();
    fillet_set_list(&bytes, &records, &scope, &parameters, &owners, &types)
}

const RUN: [u8; 11] = [1, 1, 0, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a];

#[test]
fn the_type_version_of_a_set_selects_its_layout() {
    for version in &VERSIONS {
        let number = version.number;
        let (list, notes) = read(number, &RUN, &[version.set(0, 0), version.set(1, 1)])
            .unwrap_or_else(|| panic!("version {number}"));
        assert_eq!(notes.earlier_form_assumed, version.assumed, "{number}");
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
    }
}

#[test]
fn a_set_is_not_read_in_the_layout_of_another_version() {
    for stored in &VERSIONS {
        for read_as in &VERSIONS {
            let sets = [stored.set(0, 0), stored.set(1, 0)];
            assert_eq!(
                read(read_as.number, &RUN, &sets).is_some(),
                stored.number == read_as.number,
                "stored {}, read as {}",
                stored.number,
                read_as.number
            );
        }
    }
}

#[test]
fn a_reference_with_an_inline_type_moves_the_fields_after_it() {
    for version in &VERSIONS {
        let sets = [0, 1].map(|place| {
            let mut frame = version.set(place, 0);
            let mut typed = vec![1];
            typed.extend(u64::from(GROUPS[place]).to_le_bytes());
            typed.extend(36_u32.to_le_bytes());
            typed.extend(GROUP_TYPE.bytes());
            typed.extend([0; 2]);
            frame.splice(version.group..version.group + 11, typed);
            frame
        });
        let (list, _) =
            read(version.number, &RUN, &sets).unwrap_or_else(|| panic!("{}", version.number));
        for (place, set) in list.sets.iter().enumerate() {
            assert_eq!(set.group_record_index, GROUPS[place]);
            assert_eq!(
                set.frame_length,
                u64::try_from(version.length + 40).unwrap()
            );
            assert!(set.frame_length_matches_law());
        }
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
        assert_eq!(notes.earlier_form_assumed, corner == 0);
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
fn the_current_forms_are_read_under_an_earlier_version() {
    let current_run = [1, 0, 1, 0, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a];
    for version in [3, 4, 6, 7, 9, 10] {
        let (list, notes) = read(version, &current_run, &[current_set(0), current_set(1)])
            .unwrap_or_else(|| panic!("version {version}"));
        assert_eq!(list.form, DesignFilletSetListForm::Current);
        assert!(!notes.earlier_form_assumed && !notes.run_flag_clear);
        for set in &list.sets {
            assert_eq!(set.curvature_continuity, Some(false));
            assert_eq!(set.tangent_chain, Some(true));
        }
    }
}
