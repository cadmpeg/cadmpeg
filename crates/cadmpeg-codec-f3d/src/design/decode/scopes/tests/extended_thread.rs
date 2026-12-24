// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::thread::{
    exact_thread_construction, thread_full_length_loss, thread_modeled_entries_loss,
    thread_modeled_flag_loss,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::thread::{
    DesignThreadConstruction, DesignThreadEnd, DesignThreadExtended, DesignThreadForm,
};
use crate::test_support::lp_utf16;
use cadmpeg_core::decode::u64_from_index;

const SCOPE: u32 = 100;
const OFFSET_OWNER: u32 = 120;
const LENGTH_OWNER: u32 = 123;

#[derive(Clone)]
struct Fixture {
    owner_marked: bool,
    compact_owned: Option<u8>,
    external: u8,
    entries: u32,
    class: &'static str,
    copy: &'static str,
    full_length: u8,
    modeled_flag: u8,
    length: f64,
    faces: u32,
    swapped_owners: bool,
}

impl Fixture {
    fn cosmetic() -> Self {
        Self {
            owner_marked: false,
            compact_owned: None,
            external: 1,
            entries: 0,
            class: "6g",
            copy: "M10x1.5",
            full_length: 1,
            modeled_flag: 0,
            length: 2.0,
            faces: 1,
            swapped_owners: false,
        }
    }

    fn modeled() -> Self {
        Self {
            entries: 1,
            modeled_flag: 1,
            ..Self::cosmetic()
        }
    }

    fn references(&self) -> Vec<u32> {
        let mut references = (0..self.faces)
            .flat_map(|face| [101 + 4 * face, 102 + 4 * face])
            .collect::<Vec<_>>();
        if self.compact_owned == Some(1) {
            references.splice(..0, [OFFSET_OWNER, LENGTH_OWNER]);
        } else {
            references.extend([OFFSET_OWNER, LENGTH_OWNER]);
        }
        references
    }

    fn bytes(&self) -> Vec<u8> {
        fn marked(bytes: &mut Vec<u8>, record: u32) {
            bytes.push(1);
            bytes.extend_from_slice(&record.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
        }
        let mut bytes = if self.owner_marked || self.compact_owned.is_some() {
            let mut bytes = vec![0; 25];
            bytes[20] = 1;
            bytes.extend_from_slice(&60.0f64.to_le_bytes());
            bytes
        } else {
            let mut bytes = vec![0; 21];
            bytes.extend_from_slice(&60.0f64.to_le_bytes());
            bytes
        };
        if self.compact_owned.is_some() {
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(&[0, 2, 0, 0, 0, 0x36, 0, 0x48, 0]);
        } else {
            bytes.push(self.external);
            bytes.extend_from_slice(&self.entries.to_le_bytes());
            for _ in 0..self.entries {
                bytes.extend_from_slice(&1u64.to_le_bytes());
                bytes.extend_from_slice(&0x130u64.to_le_bytes());
            }
            lp_utf16(&mut bytes, self.class);
            lp_utf16(&mut bytes, self.copy);
        }
        lp_utf16(&mut bytes, "M10x1.5");
        lp_utf16(&mut bytes, "10.0");
        lp_utf16(&mut bytes, "ISO Metric profile");
        bytes.extend_from_slice(
            &self
                .compact_owned
                .map_or([self.full_length, 1, 0, 0, 0], |control| {
                    [0, control, 0, 0, 0]
                }),
        );
        bytes.extend_from_slice(&0.985f64.to_le_bytes());
        bytes.extend_from_slice(&0.814f64.to_le_bytes());
        bytes.push(self.modeled_flag);
        bytes.extend_from_slice(&0.15f64.to_le_bytes());
        bytes.extend_from_slice(&0.893f64.to_le_bytes());
        bytes.push(0);
        let (first, second) = if self.swapped_owners {
            (OFFSET_OWNER, LENGTH_OWNER)
        } else {
            (LENGTH_OWNER, OFFSET_OWNER)
        };
        marked(&mut bytes, first);
        marked(&mut bytes, second);
        bytes.push(1);
        bytes
    }

    fn decode(&self) -> Option<DesignThreadConstruction> {
        self.decode_bytes(&self.bytes())
    }

    fn decode_bytes(&self, bytes: &[u8]) -> Option<DesignThreadConstruction> {
        self.decode_bytes_with_references(bytes, self.references(), 0.0)
    }

    fn decode_bytes_with_references(
        &self,
        bytes: &[u8],
        references: Vec<u32>,
        offset: f64,
    ) -> Option<DesignThreadConstruction> {
        let mut scope = DesignParameterScope::empty(
            "f3d:test:extended-thread#100",
            crate::records::feature::scope::DesignFeatureKind::Thread,
            SCOPE,
        );
        scope
            .try_edit(|draft| {
                if self.compact_owned.is_some() {
                    draft.class_tag = "326".to_owned().try_into().unwrap();
                    draft.paired_class_tag = "263".to_owned().try_into().unwrap();
                }
                draft.frame_length = 600;
                draft.paired_byte_offset = 600;
                draft.reference_members =
                    crate::records::identity::ReferenceRun::unlocated(references);
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        let owners = [(OFFSET_OWNER, 0u32, offset), (LENGTH_OWNER, 1, self.length)]
            .into_iter()
            .map(|(index, ordinal, value)| {
                let owner = crate::design::decode::parameters::parse_parameter_owner(
                    &crate::design::test_support::parameter_owner_frame(),
                )
                .unwrap()
                .into_record("test", 1000 + u64::from(ordinal) * 200)
                .unwrap();
                let mut wire = crate::records::parameters::DesignParameterOwnerWire::from(owner);
                wire.record_index = index;
                wire.scope_record_index = SCOPE;
                wire.local_ordinal = ordinal;
                wire.evaluated_value = value;
                wire.parameter_record_index = index + 1;
                wire.companion_record_index = index + 2;
                crate::records::parameters::DesignParameterOwner::try_from(wire).unwrap()
            })
            .collect::<Vec<_>>();
        exact_thread_construction(bytes, &scope, &owners).ok()
    }
}

#[test]
fn owned_hole_thread_reads_its_hole_length_and_offset_references() {
    use crate::layout::thread_extended_standard_trailer as standard_trailer;
    use crate::layout::thread_standard_construction_tail as scalar;

    let direct = Fixture {
        compact_owned: Some(1),
        ..Fixture::cosmetic()
    };
    let references = direct.references();
    let extended = Fixture {
        external: 0,
        class: "6H",
        full_length: 0,
        ..Fixture::modeled()
    };
    for (fixture, omit_prefix_word) in [(&direct, false), (&direct, true), (&extended, false)] {
        let mut bytes = fixture.bytes();
        let trailer_at = bytes.len() - (standard_trailer::RIGHT_HANDED + 1);
        let marker_at = trailer_at - scalar::STANDARD_TRAILER;
        bytes[marker_at + 1] = 2;
        bytes[trailer_at] = 1;
        let hole_reference = trailer_at + 1;
        bytes.splice(
            hole_reference..hole_reference,
            94u32.to_le_bytes().into_iter().chain([0; 6]),
        );
        if fixture.compact_owned.is_some() {
            bytes.drain(20..24);
            if omit_prefix_word {
                bytes.drain(29..33);
            }
        }
        let construction = fixture
            .decode_bytes_with_references(&bytes, references.clone(), 0.25)
            .expect("owned Hole thread");
        assert_eq!(construction.form.hole_reference().unwrap().value.get(), 94);
        assert_eq!(construction.face_group_record_indices, [101]);
        assert_eq!(construction.modeled, fixture.entries != 0);
        let length_marker = bytes.len() - 23;
        bytes[length_marker] = 0;
        assert!(fixture
            .decode_bytes_with_references(&bytes, references.clone(), 0.25)
            .is_none());
    }
}

fn extended(construction: &DesignThreadConstruction) -> &DesignThreadExtended {
    construction.extended.as_ref().expect("extended fields")
}

#[test]
fn the_extended_standard_trailer_reads_both_hands_and_rejects_other_flags() {
    for owner_marked in [false, true] {
        for (flag, expected) in [(0, Some(false)), (1, Some(true)), (2, None)] {
            let mut fixture = Fixture::modeled();
            fixture.owner_marked = owner_marked;
            let mut bytes = fixture.bytes();
            *bytes.last_mut().unwrap() = flag;
            let decoded = fixture.decode_bytes(&bytes);
            assert_eq!(decoded.is_some(), flag < 2);
            assert_eq!(
                decoded
                    .as_ref()
                    .and_then(|value| extended(value).right_handed),
                expected,
            );
            if let Some(decoded) = decoded {
                assert!(decoded.modeled);
                assert_eq!(decoded.profile.as_str(), "ISO Metric profile");
                assert_eq!(decoded.class.as_str(), "6g");
                assert!(extended(&decoded).external);
            }
        }
    }
}

#[test]
fn the_second_marker_byte_of_an_extended_thread_states_its_end() {
    use crate::layout::thread_extended_standard_trailer as standard_trailer;
    use crate::layout::thread_standard_construction_tail as scalar;

    let mut fixture = Fixture::cosmetic();
    fixture.full_length = 0;
    let mut bytes = fixture.bytes();
    let marker = bytes.len() - (standard_trailer::RIGHT_HANDED + 1) - scalar::STANDARD_TRAILER;
    for (byte, expected) in [(1, DesignThreadEnd::High), (2, DesignThreadEnd::Low)] {
        bytes[marker + 1] = byte;
        let decoded = fixture.decode_bytes(&bytes).expect("extended thread");
        assert_eq!(decoded.full_length, Some(false));
        assert_eq!(decoded.end(), Some(expected));
    }
    bytes[marker + 1] = 3;
    assert!(fixture.decode_bytes(&bytes).is_none());
}

#[test]
fn the_extended_prefix_reads_its_class_designation_copy_and_sense() {
    let construction = Fixture::cosmetic().decode().expect("cosmetic thread");
    assert_eq!(construction.form, DesignThreadForm::StandardExtended);
    assert_eq!(construction.designation.as_str(), "M10x1.5");
    assert_eq!(
        construction.designation_offset,
        u64_from_index(34 + (4 + 4) + (4 + 14))
    );
    assert_eq!(construction.face_group_record_indices, [101]);
    assert!(!construction.modeled);
    assert_eq!(construction.class.as_str(), "6g");
    assert_eq!(
        extended(&construction),
        &DesignThreadExtended {
            external: true,
            right_handed: Some(true),
            end: Some(DesignThreadEnd::High),
        }
    );
    assert_eq!(construction.full_length, Some(true));

    let mut class = Fixture::cosmetic();
    class.class = "4g6g";
    let construction = class.decode().expect("four-unit class");
    assert_eq!(construction.class.as_str(), "4g6g");
    assert_eq!(
        construction.designation_offset,
        u64_from_index(34 + (4 + 8) + (4 + 14))
    );

    let mut empty_copy = Fixture::cosmetic();
    empty_copy.copy = "";
    assert_eq!(
        empty_copy.decode().map(|c| c.designation_offset),
        Some(u64_from_index(34 + (4 + 4) + 4))
    );
    let mut other_copy = Fixture::cosmetic();
    other_copy.copy = "M10x1.25";
    assert!(other_copy.decode().is_none());

    let mut internal = Fixture::cosmetic();
    internal.external = 0;
    internal.class = "6H";
    assert!(!extended(&internal.decode().expect("internal thread")).external);
    let mut invalid = Fixture::cosmetic();
    invalid.external = 2;
    assert!(invalid.decode().is_none());
    let mut no_class = Fixture::cosmetic();
    no_class.class = "";
    assert!(no_class.decode().is_none());
}

#[test]
fn the_entry_count_and_the_tail_flag_state_a_modeled_thread() {
    let construction = Fixture::modeled().decode().expect("modeled thread");
    assert!(construction.modeled);
    assert_eq!(
        construction.designation_offset,
        u64_from_index(34 + 16 + (4 + 4) + (4 + 14))
    );
    // A modeled thread whose scope has no result stores result flag 0.
    let mut unflagged = Fixture::modeled();
    unflagged.modeled_flag = 0;
    let unflagged = unflagged.decode().expect("modeled thread without a result");
    assert!(unflagged.modeled);
    let scope = DesignParameterScope::empty(
        "f3d:test:extended-thread#100",
        crate::records::feature::scope::DesignFeatureKind::Thread,
        SCOPE,
    );
    assert!(thread_modeled_flag_loss(&scope, &unflagged).is_none());
    let cosmetic = Fixture::cosmetic().decode().expect("cosmetic thread");
    assert!(!cosmetic.modeled);
    assert!(thread_modeled_flag_loss(&scope, &cosmetic).is_none());
    let mut flagged = Fixture::cosmetic();
    flagged.modeled_flag = 1;
    let flagged_construction = flagged.decode().expect("flag without entry");
    assert!(flagged_construction.modeled);
    assert_eq!(
        flagged_construction.form,
        DesignThreadForm::StandardExtended
    );
    let mut framed_scope = scope.clone();
    framed_scope
        .try_edit(|draft| {
            draft.frame_length = 600;
            draft.paired_byte_offset = 600;
            draft.layout_fixture_tail();
        })
        .unwrap();
    assert_eq!(
        thread_modeled_entries_loss(&flagged.bytes(), &framed_scope, &flagged_construction)
            .expect("entries-absent loss")
            .code,
        crate::loss::F3dLossCode::ThreadModeledEntriesAbsent.kind()
    );
    assert!(
        thread_modeled_entries_loss(&Fixture::modeled().bytes(), &framed_scope, &construction)
            .is_none()
    );
    let mut cases = Vec::new();
    let mut two = Fixture::modeled();
    two.entries = 2;
    cases.push(("two entries", two));
    let mut invalid = Fixture::modeled();
    invalid.modeled_flag = 2;
    cases.push(("flag 2", invalid));
    for (name, fixture) in cases {
        assert!(fixture.decode().is_none(), "{name}");
    }
}

#[test]
fn the_first_marker_byte_is_the_full_length_flag() {
    let mut blind = Fixture::cosmetic();
    blind.full_length = 0;
    assert_eq!(
        blind.decode().expect("thread of a set length").full_length,
        Some(false)
    );
    let mut invalid = Fixture::cosmetic();
    invalid.full_length = 2;
    assert!(invalid.decode().is_none());
}

/// The bytes of `fixture` with the compact construction marker and the extended
/// compact trailer, which names Hole 94.
fn hole_owned(fixture: &Fixture) -> Vec<u8> {
    use crate::layout::thread_extended_standard_trailer as standard_trailer;
    use crate::layout::thread_standard_construction_tail as scalar;

    let mut bytes = fixture.bytes();
    let trailer_at = bytes.len() - (standard_trailer::RIGHT_HANDED + 1);
    let marker_at = trailer_at - scalar::STANDARD_TRAILER;
    bytes[marker_at..marker_at + 2].copy_from_slice(&[fixture.full_length, 2]);
    bytes[trailer_at] = 1;
    let hole_reference = trailer_at + 1;
    bytes.splice(
        hole_reference..hole_reference,
        94u32.to_le_bytes().into_iter().chain([0; 6]),
    );
    bytes
}

const HOLE_OWNED_REFERENCES: [u32; 4] = [OFFSET_OWNER, LENGTH_OWNER, 101, 102];

#[test]
fn a_hole_owned_extended_thread_reads_the_full_length_flag_and_a_zero_length() {
    for modeled in [false, true] {
        for (full_length, length, expected) in [
            (1, 0.0, Some(Some(true))),
            (1, 0.2, Some(Some(true))),
            (0, 0.4, Some(Some(false))),
            (0, 0.0, None),
            (2, 0.4, None),
        ] {
            let fixture = Fixture {
                external: 0,
                class: "6H",
                full_length,
                length,
                ..if modeled {
                    Fixture::modeled()
                } else {
                    Fixture::cosmetic()
                }
            };
            let construction = fixture.decode_bytes_with_references(
                &hole_owned(&fixture),
                HOLE_OWNED_REFERENCES.to_vec(),
                0.0,
            );
            let case = (modeled, full_length, length);
            assert_eq!(
                construction.as_ref().map(|thread| thread.full_length),
                expected,
                "{case:?}"
            );
            let Some(construction) = construction else {
                continue;
            };
            assert_eq!(construction.modeled, modeled, "{case:?}");
            assert_eq!(construction.face_group_record_indices, [101], "{case:?}");
            assert!(!extended(&construction).external, "{case:?}");
            assert!(
                thread_full_length_loss(&hole_owned_scope(), &construction).is_none(),
                "{case:?}"
            );
        }
    }
}

#[test]
fn a_word_prefixed_thread_reads_the_full_length_flag_as_an_assumption() {
    for (full_length, length, expected) in [
        (1, 0.0, Some((Some(true), true))),
        (1, 0.2, Some((Some(true), true))),
        (0, 0.4, Some((Some(false), false))),
        (0, 0.0, None),
    ] {
        let fixture = Fixture {
            compact_owned: Some(1),
            full_length,
            length,
            ..Fixture::cosmetic()
        };
        let mut bytes = hole_owned(&fixture);
        // The word-prefixed form has no owner marker before its angle.
        bytes.drain(20..24);
        let read = fixture
            .decode_bytes_with_references(&bytes, HOLE_OWNED_REFERENCES.to_vec(), 0.0)
            .map(|construction| {
                assert!(construction.extended.is_none());
                let loss = thread_full_length_loss(&hole_owned_scope(), &construction);
                (
                    construction.full_length,
                    loss.is_some_and(|loss| {
                        loss.code == crate::loss::F3dLossCode::ThreadFullLengthAssumed.kind()
                    }),
                )
            });
        assert_eq!(read, expected, "flag {full_length}, length {length}");
    }
}

#[test]
fn an_external_extended_compact_thread_reads_the_full_length_flag_as_an_assumption() {
    for (full_length, length, expected) in [(1, 0.0, true), (1, 0.2, true), (0, 0.4, false)] {
        let fixture = Fixture {
            full_length,
            length,
            ..Fixture::cosmetic()
        };
        let construction = fixture.decode_bytes_with_references(
            &hole_owned(&fixture),
            HOLE_OWNED_REFERENCES.to_vec(),
            0.0,
        );
        assert_eq!(construction.is_some(), expected, "flag {full_length}");
        let Some(construction) = construction else {
            continue;
        };
        assert!(extended(&construction).external);
        assert_eq!(construction.full_length, Some(true));
        assert_eq!(
            thread_full_length_loss(&hole_owned_scope(), &construction).map(|loss| loss.code),
            Some(crate::loss::F3dLossCode::ThreadFullLengthAssumed.kind()),
            "length {length}"
        );
    }
}

fn hole_owned_scope() -> DesignParameterScope {
    DesignParameterScope::empty(
        "f3d:test:extended-thread#100",
        crate::records::feature::scope::DesignFeatureKind::Thread,
        SCOPE,
    )
}

#[test]
fn the_owners_follow_every_face_selection_pair() {
    let mut three = Fixture::cosmetic();
    three.faces = 3;
    let construction = three.decode().expect("three-face thread");
    assert_eq!(construction.face_group_record_indices, [101, 105, 109]);
    let mut swapped = Fixture::cosmetic();
    swapped.swapped_owners = true;
    assert!(swapped.decode().is_none());
    let mut swapped_three = three.clone();
    swapped_three.swapped_owners = true;
    assert!(swapped_three.decode().is_none());
}

#[test]
fn owner_marked_extended_thread_retains_sense_modeled_state_and_face_pairs() {
    for (modeled, copy, copy_bytes) in [
        (false, "", 0),
        (false, "M10x1.5", 14),
        (true, "", 0),
        (true, "M10x1.5", 14),
    ] {
        let fixture = Fixture {
            owner_marked: true,
            external: 0,
            class: "6H",
            copy,
            faces: 2,
            entries: if modeled { 2 } else { 0 },
            ..if modeled {
                Fixture::modeled()
            } else {
                Fixture::cosmetic()
            }
        };
        let construction = fixture.decode().expect("owner-marked extended Thread");
        assert_eq!(construction.form, DesignThreadForm::StandardExtended);
        assert_eq!(
            construction.designation_offset,
            38 + u64::from(modeled) * 2 * 16 + 8 + 4 + copy_bytes
        );
        assert_eq!(construction.face_group_record_indices, [101, 105]);
        assert_eq!(construction.modeled, modeled);
        assert_eq!(construction.class.as_str(), "6H");
        assert_eq!(
            extended(&construction),
            &DesignThreadExtended {
                external: false,
                right_handed: Some(true),
                end: Some(DesignThreadEnd::High),
            }
        );
        assert_eq!(construction.full_length, Some(true));
    }
}

#[test]
fn compact_owned_thread_binds_both_owner_orders() {
    for (control, form) in [
        (1, DesignThreadForm::CompactOwnersLeading),
        (2, DesignThreadForm::CompactOwnersTrailing),
    ] {
        let fixture = Fixture {
            compact_owned: Some(control),
            faces: 2,
            ..Fixture::cosmetic()
        };
        let construction = fixture.decode().expect("compact owned Thread");
        assert_eq!(construction.form, form);
        assert_eq!(construction.designation_offset, 46);
        assert_eq!(construction.face_group_record_indices, [101, 105]);
        assert_eq!(construction.diameters.major(), 0.985);
        assert_eq!(construction.diameters.minor(), 0.814);
        assert_eq!(construction.pitch.get(), 0.15);
        assert!(construction.extended.is_none());
        let swapped = Fixture {
            swapped_owners: true,
            ..fixture
        };
        assert!(swapped.decode().is_none());
    }
    let invalid = Fixture {
        compact_owned: Some(3),
        ..Fixture::cosmetic()
    };
    assert!(invalid.decode().is_none());
}

#[test]
fn compact_owned_thread_validates_prefix_scalar_marker_and_trailer() {
    for control in [1, 2] {
        let fixture = Fixture {
            compact_owned: Some(control),
            ..Fixture::cosmetic()
        };
        let bytes = fixture.bytes();
        // Offset 43 is the high byte of the first class unit, so the class
        // is no longer ASCII.
        for offset in [20, 24, 33, 37, 38, 43, bytes.len() - 1] {
            let mut damaged = bytes.clone();
            damaged[offset] ^= 1;
            assert!(fixture.decode_bytes(&damaged).is_none(), "offset {offset}");
        }
        let modeled_flag_at = bytes.len() - 41;
        for (flag, modeled) in [(0, Some(false)), (1, Some(true)), (2, None)] {
            let mut flagged = bytes.clone();
            flagged[modeled_flag_at] = flag;
            assert_eq!(
                fixture
                    .decode_bytes(&flagged)
                    .map(|construction| construction.modeled),
                modeled,
                "modeled flag {flag}"
            );
        }
        assert!(fixture.decode_bytes(&bytes[..bytes.len() - 1]).is_none());
    }
}
