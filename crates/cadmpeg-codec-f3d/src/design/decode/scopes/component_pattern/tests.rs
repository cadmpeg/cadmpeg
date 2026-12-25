// SPDX-License-Identifier: Apache-2.0

use super::run;
use crate::design::decode::meta::StreamTypes;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
    DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
};
use crate::records::feature::patterns::DesignComponentPatternRun;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::mesh::DesignOccurrenceKey;
use crate::test_support::{indexed_header, lp_utf16, optional_reference};
use cadmpeg_core::decode::u64_from_index;

const SCOPE: u32 = 60;
const PAYLOAD: u64 = 61;

/// The key text of the occurrence that the step `step` places.
fn occurrence(step: u32) -> String {
    format!("aaaaaaaa-bbbb-4ccc-8ddd-{step:012}")
}

/// One listed position: its key, and the steps of each copy and of its seed.
type Listed<'a> = (u64, &'a [[u32; 2]]);

struct Prologue<'a> {
    flagged: bool,
    typed: bool,
    steps: &'a [u32],
    entries: &'a [Listed<'a>],
}

/// A prologue without the flag and with untyped references.
fn plain<'a>(steps: &'a [u32], entries: &'a [Listed<'a>]) -> Prologue<'a> {
    Prologue {
        flagged: false,
        typed: false,
        steps,
        entries,
    }
}

impl Prologue<'_> {
    /// The stream with the scope record and one record for each step below
    /// 100, whose carrier is the step plus 100.
    fn bytes(&self) -> (Vec<u8>, DesignParameterScope) {
        let step_type = self.typed.then_some(DERIVED_INSTANCE_RELATION_TYPE_GUID);
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"301", SCOPE);
        bytes.extend_from_slice(&[0; 9]);
        if self.flagged {
            bytes.extend_from_slice(&[1, 0, 0, 0, 0, 0]);
        } else {
            bytes.extend_from_slice(&[0, 0]);
        }
        bytes.extend_from_slice(&u32::try_from(self.steps.len()).unwrap().to_le_bytes());
        for (ordinal, step) in self.steps.iter().enumerate() {
            optional_reference(&mut bytes, u64::from(*step), step_type);
            if ordinal == 0 {
                bytes.push(1);
            } else {
                bytes.push(0);
                for lane in 0..16 {
                    let value = if lane % 5 == 0 { 1.0_f64 } else { 0.0 };
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
            }
        }
        bytes.extend_from_slice(&u32::try_from(self.entries.len()).unwrap().to_le_bytes());
        for (key, pairs) in self.entries {
            bytes.extend_from_slice(&key.to_le_bytes());
            bytes.extend_from_slice(&u32::try_from(pairs.len()).unwrap().to_le_bytes());
            for step in pairs.iter().flatten() {
                lp_utf16(&mut bytes, &occurrence(*step));
            }
        }
        optional_reference(
            &mut bytes,
            PAYLOAD,
            self.typed.then_some("EA0E146E-0000-4000-8000-000000000000"),
        );
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#0",
            DesignFeatureKind::RPattern,
            SCOPE,
        );
        scope
            .try_edit(|draft| {
                draft.reference_count_offset = u64_from_index(bytes.len());
                draft.layout_fixture_frame();
            })
            .unwrap();
        bytes.resize(usize::try_from(scope.paired_byte_offset()).unwrap(), 0xff);
        for step in self.steps.iter().copied().filter(|step| *step < 100) {
            indexed_header(&mut bytes, *b"302", step);
            bytes.extend_from_slice(&[0; 10]);
            optional_reference(
                &mut bytes,
                u64::from(step) + 100,
                self.typed.then_some(OCCURRENCE_PLACEMENT_TYPE_GUID),
            );
            bytes.extend_from_slice(&[1, 0, 0]);
        }
        indexed_header(&mut bytes, *b"303", 999);
        (bytes, scope)
    }

    fn read(&self) -> Option<DesignComponentPatternRun> {
        self.read_with_step_type(DERIVED_INSTANCE_RELATION_TYPE_GUID)
    }

    fn read_with_step_type(&self, step_type: &str) -> Option<DesignComponentPatternRun> {
        let (bytes, scope) = self.bytes();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let types = self
            .steps
            .iter()
            .map(|step| (u64::from(*step), (step_type, 0)))
            .collect::<StreamTypes<'_>>();
        let carriers = self
            .steps
            .iter()
            .map(|step| {
                DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
                    id: format!("f3d:Design/BulkStream.dat:component-occurrence#{step}"),
                    class_tag: "304".to_owned().try_into().unwrap(),
                    record_index: step + 100,
                    byte_offset: 0,
                    component_record_index: 700,
                    component_guid: "11111111-2222-4333-8444-555555555555"
                        .to_owned()
                        .try_into()
                        .unwrap(),
                    occurrence_guid: occurrence(*step).to_uppercase().try_into().unwrap(),
                    placement: DesignComponentOccurrencePlacement::Base,
                    owner_entity: 0,
                })
                .unwrap()
            })
            .collect::<Vec<_>>();
        crate::test_support::with_decode_context(|ctx| {
            run(ctx, &bytes, &records, &scope, &types, &carriers).unwrap()
        })
    }
}

/// The key and the steps of the copies of an instance.
type KeyedSteps = (u32, Vec<u32>);

/// The seeds, the instances, and the unlisted steps.
fn facts(run: &DesignComponentPatternRun) -> (Vec<&str>, Vec<KeyedSteps>, &[u32]) {
    for copy in run.instances.iter().flat_map(|instance| &instance.copies) {
        assert_eq!(
            copy.occurrence_guid.as_str(),
            occurrence(copy.step_record_index)
        );
    }
    (
        run.seeds.iter().map(DesignOccurrenceKey::as_str).collect(),
        run.instances
            .iter()
            .map(|instance| {
                let steps = instance.copies.iter().map(|copy| copy.step_record_index);
                (instance.key, steps.collect())
            })
            .collect(),
        &run.unlisted_steps,
    )
}

#[test]
fn each_entry_gives_its_key_to_the_copy_that_it_names() {
    for (flagged, typed) in [(false, false), (true, false), (false, true), (true, true)] {
        // The steps are in the order of the grid, and the entries in key order.
        let run = Prologue {
            flagged,
            typed,
            steps: &[20, 31, 32, 33],
            entries: &[
                (1, &[[20, 20]]),
                (2, &[[32, 20]]),
                (3, &[[31, 20]]),
                (5, &[[33, 20]]),
            ],
        }
        .read()
        .unwrap();
        assert_eq!(
            facts(&run),
            (
                vec![occurrence(20).as_str()],
                vec![(2, vec![32]), (3, vec![31]), (5, vec![33])],
                &[][..]
            )
        );
    }
}

#[test]
fn an_entry_without_a_step_gives_no_instance() {
    let run = plain(
        &[20, 31],
        &[(1, &[[20, 20]]), (3, &[[31, 20]]), (6, &[[45, 20]])],
    )
    .read()
    .unwrap();
    assert_eq!(facts(&run).1, [(3, vec![31])]);
    assert!(run.unlisted_steps.is_empty());
}

#[test]
fn several_seeds_have_one_copy_each_at_a_key() {
    let run = plain(
        &[20, 21, 31, 32],
        &[(1, &[[20, 20], [21, 21]]), (3, &[[31, 20], [32, 21]])],
    )
    .read()
    .unwrap();
    assert_eq!(
        facts(&run),
        (
            vec![occurrence(20).as_str(), occurrence(21).as_str()],
            vec![(3, vec![31, 32])],
            &[][..]
        )
    );
}

#[test]
fn a_step_that_no_entry_names_is_kept_apart() {
    let run = plain(
        // The stream holds no record of the step 130.
        &[20, 31, 32, 130],
        &[(1, &[[20, 20]]), (3, &[[31, 20]]), (6, &[[130, 20]])],
    )
    .read()
    .unwrap();
    assert_eq!(facts(&run).1, [(3, vec![31])]);
    assert_eq!(run.unlisted_steps, [32, 130]);
}

#[test]
fn a_prologue_of_another_form_lists_no_occurrences() {
    let whole = plain(&[20, 31], &[(1, &[[20, 20]]), (3, &[[31, 20]])]);
    assert!(whole.read().is_some());
    assert!(whole
        .read_with_step_type("5F62F619-0000-4000-8000-000000000000")
        .is_none());
    // No seed position, a repeated key, key zero, and an entry of no pair.
    let refused: [&[Listed<'_>]; 4] = [
        &[(3, &[[31, 20]])],
        &[(1, &[[20, 20]]), (1, &[[31, 20]])],
        &[(1, &[[20, 20]]), (0, &[[31, 20]])],
        &[(1, &[[20, 20]]), (3, &[])],
    ];
    for entries in refused {
        assert!(plain(&[20, 31], entries).read().is_none());
    }
    assert!(plain(&[], &[(1, &[[20, 20]])]).read().is_none());
}
