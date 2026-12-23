// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::decode::components::{ComponentDefinition, StreamComponents};
use crate::records::feature::occurrence_transfer::{DesignOccurrenceTransfer, DesignPasteOwner};
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::test_support::cut_paste;
use crate::test_support::occurrence_tree::{
    carrier, guid, occurrence, parents, xref_reference, STREAM,
};
use crate::test_support::record_archive::with_secondary_records;
use crate::test_support::remove_instance::{
    item_tail, paired, relation_record, removal, tail_reference, typed_reference, RelationForm,
    State, Tail, APPLIED, COMPANION_TYPE_GUID, NEW_COMPONENT_GROUP_TYPE_GUID, RELATION,
    RELATION_TAG, REMOVE, REMOVE_TAG,
};
use crate::test_support::streams_fixture::design_metastream_with_magic;
use crate::test_support::zip_fixture::{
    f3d_with_smbh_and_instance_properties_and_design_with_metastream, with_scan,
};
use crate::test_support::{local_reference, lp_utf16};

const OWNER: u64 = 91;
const CARRIER: u32 = 10;
const KIND: &str = "RemoveInstance";
const MOVED_KEY: &str = "11111111-2222-3333-4444-555555555555";
const ENTRY: &str = "Design/BulkStream.dat";

fn plain_removal(state: State) -> Vec<u8> {
    removal(
        &[0; 22],
        &local_reference(u64::from(RELATION)),
        NULL_KEY,
        KIND,
        &item_tail(Tail::Plain78, state),
    )
}

/// The relation that an applied Remove names.
fn applied_relation(record: &[u8]) -> Option<u64> {
    match read_removal(record)? {
        Removal::Applied { relation, .. } => Some(relation),
        Removal::Moved | Removal::Inactive(_) => None,
    }
}

/// A type-table row: type, base type, version, add-in and record.
type Row<'a> = (&'a str, &'a str, u32, &'a str, u32);

/// A Design stream with one Remove, one occurrence relation and two owner
/// collections.
struct Design<'a> {
    remove: Vec<u8>,
    remove_owner: Vec<u8>,
    relation: Vec<u8>,
    relation_owner: Vec<u8>,
    remove_row: Row<'a>,
    relation_row: Row<'a>,
    /// The type that registers [`OWNER`] and the record after it.
    owner_type: &'a str,
}

impl Default for Design<'_> {
    fn default() -> Self {
        Self {
            remove: plain_removal(APPLIED),
            remove_owner: local_reference(OWNER),
            relation: relation_record(RelationForm::Plain57, u64::from(CARRIER)),
            relation_owner: local_reference(OWNER),
            remove_row: (
                REMOVE_INSTANCE_TYPE_GUID,
                TIMELINE_ITEM_BASE,
                3,
                "Fusion",
                REMOVE,
            ),
            relation_row: (
                DERIVED_INSTANCE_RELATION_TYPE_GUID,
                RELATION_BASE,
                0,
                "Fusion",
                RELATION,
            ),
            owner_type: OWNER_TYPE,
        }
    }
}

impl Design<'_> {
    /// The `BulkStream` and the `MetaStream` with the serializer magic `magic`.
    fn streams(&self, magic: u32) -> (Vec<u8>, Vec<u8>) {
        let mut bytes = self.relation.clone();
        bytes.extend(paired(RELATION_TAG, RELATION, &self.relation_owner));
        let remove_at = bytes.len();
        bytes.extend(&self.remove);
        let remove_end = bytes.len();
        bytes.extend(paired(REMOVE_TAG, REMOVE, &self.remove_owner));
        let offset = |at: usize| u64::try_from(at).unwrap();
        let rows = [self.remove_row, self.relation_row];
        let entities = rows.map(|row| [u64::from(row.4)]);
        let mut types = rows
            .iter()
            .zip(&entities)
            .map(|(row, entities)| (row.0, row.1, row.2, row.3, entities.as_slice()))
            .collect::<Vec<_>>();
        types.push((self.owner_type, "", 0, "Fusion", &[OWNER, OWNER + 1]));
        let meta = design_metastream_with_magic(
            &types,
            &[
                (u64::from(RELATION), 0),
                (u64::from(REMOVE), offset(remove_at)),
            ],
            magic,
        );
        let meta = with_secondary_records(
            meta,
            &[
                (u64::from(RELATION), offset(self.relation.len())),
                (u64::from(REMOVE), offset(remove_end)),
            ],
        );
        (bytes, meta)
    }

    fn read(&self) -> Removals {
        self.read_beside(CutRemovals::default())
    }

    /// The Removes of the stream, whose `CutPaste` scopes state `cuts`.
    fn read_beside(&self, cuts: CutRemovals) -> Removals {
        let (bytes, meta) = self.streams(MODERN_SERIALIZER_MAGIC);
        let meta = crate::metastream::parse(&meta, "Design1/MetaStream.dat").unwrap();
        let mut out = Removals::default();
        StreamRemovals {
            bytes: &bytes,
            meta: &meta,
            entry: ENTRY,
            scope: STREAM,
            cuts,
            path_unread: false,
        }
        .read(&mut out)
        .unwrap();
        out
    }
}

/// An archive with `design` as its Design segment.
fn archive(design: &Design<'_>, magic: u32) -> Vec<u8> {
    let (bulk, meta) = design.streams(magic);
    f3d_with_smbh_and_instance_properties_and_design_with_metastream(&[], &[], &bulk, &meta)
}

fn decoded(archive: &[u8]) -> Removals {
    with_scan(archive, |scan| decode_removals(scan, &[]).unwrap())
}

fn remove(target: u32) -> AppliedRemove {
    AppliedRemove {
        record: RemoveRecord {
            entry: ENTRY.to_owned(),
            entity: u64::from(target),
            offset: Some(0),
        },
        stream: STREAM.to_owned(),
        target,
        path_unread: false,
    }
}

fn removes(targets: &[u32]) -> Removals {
    Removals {
        applied: targets.iter().copied().map(remove).collect(),
        ..Removals::default()
    }
}

/// The carriers of the applied Removes, the losses of the records that
/// suppress nothing, and the count of the assumption notes.
type Outcome = (Vec<u32>, Vec<LossNote>, usize);

fn outcome(found: &Removals) -> Outcome {
    assert!(found.native.further.is_empty() && found.assumed.further.is_empty());
    (
        found.applied.iter().map(|remove| remove.target).collect(),
        found.native.named.clone(),
        found.assumed.named.len(),
    )
}

fn applied(targets: &[u32]) -> Outcome {
    (targets.to_vec(), Vec::new(), 0)
}

/// The Remove record of `design`.
fn record(design: &Design<'_>) -> RemoveRecord {
    let paired = 11 + 8 + design.relation_owner.len();
    RemoveRecord {
        entry: ENTRY.to_owned(),
        entity: u64::from(REMOVE),
        offset: Some(design.relation.len() + paired),
    }
}

/// The outcome of `design` when its record or relation has another form.
fn unread(design: &Design<'_>) -> Outcome {
    (Vec::new(), vec![record(design).unread()], 0)
}

fn assert_unread(design: &Design<'_>) {
    assert_eq!(outcome(&design.read()), unread(design));
}

#[test]
fn an_applied_remove_reads_its_relation_in_each_tail_and_reference_form() {
    for form in [Tail::Plain78, Tail::Plain77, Tail::Plain76, Tail::Typed196] {
        let relation = tail_reference(
            form,
            u64::from(RELATION),
            DERIVED_INSTANCE_RELATION_TYPE_GUID,
        );
        let record = removal(
            &[0; 22],
            &relation,
            NULL_KEY,
            KIND,
            &item_tail(form, APPLIED),
        );
        assert_eq!(
            applied_relation(&record),
            Some(u64::from(RELATION)),
            "{form:?}"
        );
    }
}

#[test]
fn a_localized_kind_and_a_custom_label_do_not_change_the_reading() {
    let mut tail = item_tail(Tail::Plain77, APPLIED);
    tail.splice(8..12, {
        let mut label = Vec::new();
        lp_utf16(&mut label, "Lid");
        label
    });
    let record = removal(
        &[0; 22],
        &local_reference(u64::from(RELATION)),
        NULL_KEY,
        "Entfernen",
        &tail,
    );
    assert_eq!(applied_relation(&record), Some(u64::from(RELATION)));
}

#[test]
fn a_suppressed_or_rolled_back_remove_removes_nothing() {
    for state in [
        ([0, 1, 0], 1, 0),
        ([1, 0, 0], 1, 0),
        ([0; 3], 0, 1),
        ([0; 3], 1, 1),
        ([0, 1, 0], 1, 1),
    ] {
        assert!(
            matches!(
                read_removal(&plain_removal(state)),
                Some(Removal::Inactive(_))
            ),
            "{state:?}"
        );
        let found = Design {
            remove: plain_removal(state),
            ..Design::default()
        }
        .read();
        assert_eq!(found, Removals::default(), "{state:?}");
    }
}

#[test]
fn an_assumed_state_of_a_remove_that_is_not_applied_keeps_its_loss() {
    for (state, code) in [
        (
            ([0, 0, 1], 1, 1),
            F3dLossCode::FeatureUnevaluatedStateAssumed,
        ),
        (([0, 2, 0], 1, 0), F3dLossCode::FeatureStateByteAboveOne),
    ] {
        let found = Design {
            remove: plain_removal(state),
            ..Design::default()
        }
        .read();
        assert!(found.applied.is_empty(), "{state:?}");
        assert!(outcome(&found).1.is_empty(), "{state:?}");
        let codes = found.assumed.named.iter().map(|note| note.code.clone());
        assert_eq!(codes.collect::<Vec<_>>(), [code.kind()], "{state:?}");
    }
}

#[test]
fn an_item_tail_outside_the_specified_forms_is_unread() {
    let plain = || item_tail(Tail::Plain76, APPLIED);
    let mut long = plain();
    long.splice(30..30, [0, 0]);
    let mut state = plain();
    state[16] = 2;
    let mut flag = plain();
    let flags = flag.len() - 15;
    flag[flags] = 2;
    for tail in [long, state, flag] {
        let record = removal(
            &[0; 22],
            &local_reference(u64::from(RELATION)),
            NULL_KEY,
            KIND,
            &tail,
        );
        assert_eq!(read_removal(&record), None);
    }
}

#[test]
fn a_kind_has_1_through_64_code_units() {
    for (units, read) in [(0, false), (1, true), (64, true), (65, false)] {
        let record = removal(
            &[0; 22],
            &local_reference(u64::from(RELATION)),
            NULL_KEY,
            &"R".repeat(units),
            &item_tail(Tail::Plain78, APPLIED),
        );
        assert_eq!(read_removal(&record).is_some(), read, "{units}");
    }
}

#[test]
fn a_no_result_flag_without_a_suppression_state_is_read_as_applied_with_a_loss() {
    for (state, code) in [
        (([0; 3], 1, 0), F3dLossCode::FeatureNoResultActiveAssumed),
        (
            ([0, 0, 1], 1, 0),
            F3dLossCode::FeatureUnevaluatedStateAssumed,
        ),
    ] {
        let found = Design {
            remove: plain_removal(state),
            ..Design::default()
        }
        .read();
        assert_eq!(outcome(&found), (vec![CARRIER], Vec::new(), 1), "{state:?}");
        let codes = found.assumed.named.iter().map(|note| note.code.clone());
        assert_eq!(codes.collect::<Vec<_>>(), [code.kind()], "{state:?}");
    }
}

#[test]
fn a_remove_without_the_specified_form_is_unread() {
    let mut open_tail = plain_removal(APPLIED);
    open_tail.pop();
    let mut separator = plain_removal(APPLIED);
    separator[crate::layout::remove_instance_prefix::ZERO_RUN_7] = 1;
    let mut captured = vec![0; 22];
    lp_utf16(&mut captured, MOVED_KEY);
    captured.extend([0; 11]);
    lp_utf16(&mut captured, KIND);
    let two_keys = removal(
        &captured,
        &local_reference(u64::from(RELATION)),
        NULL_KEY,
        KIND,
        &item_tail(Tail::Plain78, APPLIED),
    );
    let no_relation = removal(
        &[0; 23],
        &[],
        NULL_KEY,
        KIND,
        &item_tail(Tail::Plain78, APPLIED),
    );
    for record in [open_tail, separator, two_keys, no_relation] {
        assert_eq!(read_removal(&record), None);
        assert_unread(&Design {
            remove: record,
            ..Design::default()
        });
    }
}

#[test]
fn the_state_before_the_relation_does_not_move_the_reading() {
    let mut captured = vec![0; 18];
    captured.extend(1_u32.to_le_bytes());
    captured.extend(typed_reference(7, OCCURRENCE_PLACEMENT_TYPE_GUID));
    let record = removal(
        &captured,
        &local_reference(u64::from(RELATION)),
        NULL_KEY,
        KIND,
        &item_tail(Tail::Plain77, APPLIED),
    );
    assert_eq!(applied_relation(&record), Some(u64::from(RELATION)));
}

/// A stream whose `RemoveInstance` record has a nonnull occurrence key.
fn moved() -> Design<'static> {
    Design {
        remove: removal(
            &[0; 22],
            &local_reference(u64::from(RELATION)),
            MOVED_KEY,
            KIND,
            &item_tail(Tail::Plain78, APPLIED),
        ),
        ..Design::default()
    }
}

#[test]
fn the_removal_half_of_a_cut_paste_removes_nothing() {
    let named = || CutRemovals {
        named: BTreeSet::from([u64::from(REMOVE)]),
        partial: false,
    };
    assert_eq!(moved().read_beside(named()), Removals::default());
    let other_version = Design {
        remove_row: (
            REMOVE_INSTANCE_TYPE_GUID,
            TIMELINE_ITEM_BASE,
            1,
            "Fusion",
            REMOVE,
        ),
        ..moved()
    };
    assert_eq!(other_version.read_beside(named()), Removals::default());
}

#[test]
fn a_nonnull_key_that_no_cut_paste_states_is_unread() {
    let [note] = &moved().read().native.named[..] else {
        panic!("one note")
    };
    assert_eq!(note.code, F3dLossCode::RemovedOccurrenceNative.kind());
    assert!(
        note.message.contains("removal half of a CutPaste"),
        "{}",
        note.message
    );
    assert_ne!(*note, record(&moved()).unread());
    let partial = CutRemovals {
        named: BTreeSet::new(),
        partial: true,
    };
    assert_eq!(moved().read_beside(partial), Removals::default());
}

#[test]
fn the_cut_paste_scopes_of_a_stream_name_their_removals() {
    let owner = || DesignPasteOwner {
        collection: 8,
        context: 6,
        component: 3,
    };
    let mut scope = cut_paste::scope(false, 0);
    let cuts = CutRemovals::by_stream(std::slice::from_ref(&scope));
    assert!(cuts[STREAM].named.is_empty());
    assert!(cuts[STREAM].partial);
    scope.occurrence_transfer = Some(DesignOccurrenceTransfer {
        relation_record_index: 14,
        occurrence_record_index: 10,
        component_record_index: 11,
        target_owner: owner(),
        target_transform: SketchPlacementMatrix::IDENTITY,
        target_transform_offset: None,
        source: DesignOccurrenceTransferSource::Cut {
            removal_record_index: REMOVE,
            source_relation_record_index: RELATION,
            source_owner: owner(),
            occurrence_key: guid(MOVED_KEY),
        },
    });
    let scopes = [scope];
    let cuts = CutRemovals::by_stream(&scopes);
    assert_eq!(cuts.len(), 1);
    assert_eq!(cuts[STREAM].named, BTreeSet::from([u64::from(REMOVE)]));
    assert!(!cuts[STREAM].partial);
}

#[test]
fn an_applied_remove_names_the_carrier_of_each_relation_form() {
    for form in [
        RelationForm::Plain57,
        RelationForm::Plain58,
        RelationForm::Typed177,
    ] {
        let found = Design {
            relation: relation_record(form, u64::from(CARRIER)),
            ..Design::default()
        }
        .read();
        assert_eq!(outcome(&found), applied(&[CARRIER]), "{form:?}");
    }
    let found = Design {
        remove_owner: typed_reference(OWNER, OWNER_TYPE),
        ..Design::default()
    }
    .read();
    assert_eq!(outcome(&found), applied(&[CARRIER]));
}

#[test]
fn a_relation_without_the_specified_form_is_unread() {
    let plain = || relation_record(RelationForm::Plain57, u64::from(CARRIER));
    let mut zero_run = plain();
    zero_run[11] = 1;
    let mut short = plain();
    short.pop();
    let mut carrier_type = relation_record(RelationForm::Typed177, u64::from(CARRIER));
    let at = 21 + 9 + 4;
    carrier_type[at..at + 36].copy_from_slice(NEW_COMPONENT_GROUP_TYPE_GUID.as_bytes());
    for relation in [zero_run, short, carrier_type] {
        assert_unread(&Design {
            relation,
            ..Design::default()
        });
    }
}

#[test]
fn a_record_of_the_remove_type_is_no_relation() {
    let design = Design {
        relation_row: (
            REMOVE_INSTANCE_TYPE_GUID,
            TIMELINE_ITEM_BASE,
            3,
            "Fusion",
            RELATION,
        ),
        ..Design::default()
    };
    let found = design.read();
    assert!(found.applied.is_empty());
    assert_eq!(found.native.named.len(), 2);
    assert_eq!(found.native.named[0], record(&design).unread());
}

#[test]
fn a_relation_of_another_owner_collection_is_unread() {
    assert_unread(&Design {
        relation_owner: local_reference(OWNER + 1),
        ..Design::default()
    });
}

#[test]
fn an_owner_that_is_no_registered_owner_collection_is_unread() {
    assert_unread(&Design {
        owner_type: COMPANION_TYPE_GUID,
        ..Design::default()
    });
    for owner in [0, OWNER + 2] {
        assert_unread(&Design {
            remove_owner: local_reference(owner),
            relation_owner: local_reference(owner),
            ..Design::default()
        });
    }
}

#[test]
fn an_inline_type_other_than_the_relation_type_is_unread() {
    let record = removal(
        &[0; 22],
        &typed_reference(u64::from(RELATION), NEW_COMPONENT_GROUP_TYPE_GUID),
        NULL_KEY,
        KIND,
        &item_tail(Tail::Plain78, APPLIED),
    );
    assert_eq!(read_removal(&record), None);
}

#[test]
fn both_record_versions_are_read() {
    for version in [2, 3] {
        let found = Design {
            remove_row: (
                REMOVE_INSTANCE_TYPE_GUID,
                TIMELINE_ITEM_BASE,
                version,
                "Fusion",
                REMOVE,
            ),
            ..Design::default()
        }
        .read();
        assert_eq!(outcome(&found), applied(&[CARRIER]), "{version}");
    }
}

#[test]
fn the_design_streams_of_an_archive_give_the_removes() {
    let entry = "FusionAssetName[Active]/Design1/BulkStream.dat";
    for (magic, path_unread) in [
        (MODERN_SERIALIZER_MAGIC, false),
        (MODERN_SERIALIZER_MAGIC - 1, true),
    ] {
        let design = Design::default();
        let expected = AppliedRemove {
            record: RemoveRecord {
                entry: entry.to_owned(),
                ..record(&design)
            },
            stream: crate::ids::native_scope(entry),
            target: CARRIER,
            path_unread,
        };
        assert_eq!(
            decoded(&archive(&design, magic)),
            Removals {
                applied: vec![expected],
                ..Removals::default()
            }
        );
    }
}

#[test]
fn a_record_that_its_type_row_does_not_register_is_unread() {
    let design = Design::default;
    let (kind, base, version, add_in, record) = design().remove_row;
    for remove_row in [
        (kind, RELATION_BASE, version, add_in, record),
        (kind, base, 1, add_in, record),
        (kind, base, version, "Body", record),
    ] {
        assert_unread(&Design {
            remove_row,
            ..design()
        });
    }
    let (kind, base, version, add_in, record) = design().relation_row;
    for relation_row in [
        (
            OCCURRENCE_PLACEMENT_TYPE_GUID,
            base,
            version,
            add_in,
            record,
        ),
        (kind, TIMELINE_ITEM_BASE, version, add_in, record),
        (kind, base, 1, add_in, record),
        (kind, base, version, "Body", record),
        (kind, base, version, add_in, REMOVE),
    ] {
        assert_unread(&Design {
            relation_row,
            ..design()
        });
    }
    let mut other_tag = design().remove;
    other_tag[4..7].copy_from_slice(&RELATION_TAG);
    assert_unread(&Design {
        remove: other_tag,
        ..design()
    });
}

fn suppressed(occurrences: &[Occurrence]) -> Vec<Option<bool>> {
    occurrences
        .iter()
        .map(|occurrence| occurrence.suppressed)
        .collect()
}

fn apply(
    occurrences: &mut [Occurrence],
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    carriers: &[DesignComponentOccurrence],
    removals: Removals,
) -> Vec<LossNote> {
    apply_removals(
        occurrences,
        parents,
        carriers,
        &[],
        removals,
        &BTreeMap::<String, StreamComponents>::new(),
    )
}

fn codes(losses: &[LossNote]) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    losses.iter().map(|loss| loss.code.clone()).collect()
}

#[test]
fn a_removed_carrier_leaves_the_other_placements_of_its_component() {
    let carriers = [carrier(10), carrier(11)];
    let mut occurrences = vec![
        occurrence("first", &carriers[0]),
        occurrence("second", &carriers[1]),
    ];
    assert_eq!(occurrences[0].prototype, occurrences[1].prototype);
    let losses = apply(&mut occurrences, &parents(&[]), &carriers, removes(&[10]));
    assert_eq!(
        codes(&losses),
        [F3dLossCode::RemovedOccurrenceSuppressed.kind()]
    );
    assert!(
        losses[0]
            .message
            .contains(" 1 placement(s) of it are stated"),
        "{}",
        losses[0].message
    );
    assert!(!losses[0].message.contains("DR-4344"));
    assert_eq!(suppressed(&occurrences), vec![Some(true), None]);
    assert_eq!(occurrences[0].visible, None);
}

#[test]
fn a_removed_carrier_leaves_every_placement_of_its_containing_component() {
    let carriers = [carrier(10), carrier(20), carrier(21)];
    let mut occurrences = vec![
        occurrence("first", &carriers[1]),
        occurrence("inside_first", &carriers[0]),
        occurrence("second", &carriers[2]),
        occurrence("inside_second", &carriers[0]),
    ];
    let parents = parents(&[("inside_first", "first"), ("inside_second", "second")]);
    let losses = apply(&mut occurrences, &parents, &carriers, removes(&[10]));
    assert_eq!(
        codes(&losses),
        [F3dLossCode::RemovedOccurrenceSuppressed.kind()]
    );
    assert!(
        losses[0]
            .message
            .contains(" 2 placement(s) of it are stated"),
        "{}",
        losses[0].message
    );
    assert!(!losses[0].message.contains("DR-4344"));
    assert_eq!(
        suppressed(&occurrences),
        vec![None, Some(true), None, Some(true)]
    );
}

#[test]
fn an_occurrence_inside_a_removed_one_keeps_its_own_state() {
    let carriers = [carrier(10), carrier(20)];
    let mut occurrences = vec![
        occurrence("outer", &carriers[1]),
        occurrence("inside", &carriers[0]),
    ];
    let parents = parents(&[("inside", "outer")]);
    let losses = apply(&mut occurrences, &parents, &carriers, removes(&[20]));
    assert_eq!(
        codes(&losses),
        [F3dLossCode::RemovedOccurrenceSuppressed.kind()]
    );
    assert!(
        losses[0]
            .message
            .contains(" 1 placement(s) of it are stated"),
        "{}",
        losses[0].message
    );
    assert!(!losses[0].message.contains("DR-4344"));
    assert_eq!(suppressed(&occurrences), vec![Some(true), None]);
}

#[test]
fn a_removed_carrier_without_an_occurrence_is_reported() {
    let carriers = [carrier(10)];
    let mut occurrences = vec![occurrence("first", &carriers[0])];
    let losses = apply(&mut occurrences, &parents(&[]), &carriers, removes(&[12]));
    assert_eq!(
        codes(&losses),
        [F3dLossCode::RemovedOccurrenceNative.kind()]
    );
    assert!(
        losses[0].message.contains("carrier 12 has no neutral"),
        "{}",
        losses[0].message
    );
    assert_eq!(suppressed(&occurrences), vec![None]);
}

#[test]
fn an_unread_remove_is_reported_at_its_record_and_removes_nothing() {
    let carriers = [carrier(10)];
    let mut occurrences = vec![occurrence("first", &carriers[0])];
    let mut removals = Removals::default();
    let unread = remove(10).record.unread();
    removals.native.push(unread.clone(), false);
    let losses = apply(&mut occurrences, &parents(&[]), &carriers, removals);
    assert_eq!(losses, [unread]);
    assert_eq!(
        losses[0].provenance,
        Some(SourceProvenance::in_stream(
            "f3d",
            StreamName::try_from(ENTRY.to_owned()).unwrap(),
            0
        ))
    );
    assert_eq!(suppressed(&occurrences), vec![None]);
    let losses = apply(
        &mut occurrences,
        &parents(&[]),
        &carriers,
        Removals::default(),
    );
    assert!(losses.is_empty());
}

#[test]
fn the_notes_that_name_a_record_are_capped() {
    let carriers = [carrier(10)];
    for (target, code) in [
        (10, F3dLossCode::RemovedOccurrenceSuppressed),
        (12, F3dLossCode::RemovedOccurrenceNative),
    ] {
        for (removes, notes, further) in [
            (MAX_REMOVE_NOTES, MAX_REMOVE_NOTES, None),
            (MAX_REMOVE_NOTES + 3, MAX_REMOVE_NOTES + 1, Some(3)),
        ] {
            let mut occurrences = vec![occurrence("first", &carriers[0])];
            let removals = Removals {
                applied: vec![remove(target); removes],
                ..Removals::default()
            };
            let losses = apply(&mut occurrences, &parents(&[]), &carriers, removals);
            assert_eq!(codes(&losses), vec![code.kind(); notes]);
            assert_eq!(losses.last().unwrap().count, further);
        }
    }
}

#[test]
fn a_further_remove_that_assumes_its_path_keeps_its_text() {
    let carriers = [carrier(10), carrier(20)];
    let mut occurrences = vec![
        occurrence("outer", &carriers[1]),
        occurrence("inside", &carriers[0]),
    ];
    let mut removals = Removals {
        applied: vec![remove(20); MAX_REMOVE_NOTES + 1],
        ..Removals::default()
    };
    removals.applied.push(AppliedRemove {
        path_unread: true,
        ..remove(10)
    });
    let parents = parents(&[("inside", "outer")]);
    let losses = apply(&mut occurrences, &parents, &carriers, removals);
    let further = losses[MAX_REMOVE_NOTES..]
        .iter()
        .map(|loss| (loss.count, loss.message.contains("DR-4344")))
        .collect::<Vec<_>>();
    assert_eq!(further, [(Some(1), false), (Some(1), true)]);
}

#[test]
fn an_assumed_state_is_reported_at_its_record() {
    let design = Design {
        remove: plain_removal(([0; 3], 1, 0)),
        ..Design::default()
    };
    let offset = record(&design).offset.unwrap();
    let found = design.read();
    let position = found.assumed.named[0].provenance.as_ref().unwrap();
    assert_eq!(position.offset, u64_from_index(offset));
}

#[test]
fn a_registered_record_that_the_index_does_not_have_is_unread_without_a_position() {
    let missing = REMOVE + 100;
    let (kind, base, version, add_in, _) = Design::default().remove_row;
    let found = Design {
        remove_row: (kind, base, version, add_in, missing),
        ..Design::default()
    }
    .read();
    assert!(found.applied.is_empty());
    let [note] = &found.native.named[..] else {
        panic!("one note")
    };
    assert_eq!(note.provenance, None);
    assert!(
        note.message
            .starts_with(&format!("RemoveInstance record {missing} of")),
        "{}",
        note.message
    );
}

#[test]
fn a_stream_with_occurrence_paths_names_the_assumption_for_an_inner_occurrence() {
    let carriers = [carrier(10), carrier(20)];
    let mut occurrences = vec![
        occurrence("outer", &carriers[1]),
        occurrence("inside", &carriers[0]),
    ];
    let parents = parents(&[("inside", "outer")]);
    for (target, assumed) in [(10, true), (20, false)] {
        let removals = Removals {
            applied: vec![AppliedRemove {
                path_unread: true,
                ..remove(target)
            }],
            ..Removals::default()
        };
        let losses = apply(&mut occurrences, &parents, &carriers, removals);
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].message.contains("DR-4344"), assumed, "{target}");
    }
}

/// The components of a stream whose root occurrence instantiates the root
/// instance `instance`, and the identity of that occurrence.
fn rooted(instance: u64) -> (BTreeMap<String, StreamComponents>, OccurrenceId) {
    let context = guid("2ad641b3-9ea3-4e5f-a4da-926c3faeccae");
    let id = crate::record_ids::neutral_root_occurrence_id(&context);
    let components = BTreeMap::from([(
        STREAM.to_owned(),
        StreamComponents {
            root_component: Some(20),
            root_instances: BTreeSet::from([instance]),
            roots: BTreeMap::from([(
                20,
                ComponentDefinition {
                    root_entity: 6,
                    context_uuid: context,
                    name: None,
                },
            )]),
            ..StreamComponents::default()
        },
    )]);
    (components, id)
}

#[test]
fn a_child_of_the_stream_root_stands_in_no_component_that_repeats() {
    let (components, root) = rooted(60);
    let carriers = [carrier(10)];
    let mut top = occurrence("root", &carriers[0]);
    top.id = root.clone();
    top.native_ref = None;
    let child = occurrence("child", &carriers[0]);
    let parents_of = BTreeMap::from([(child.id.clone(), root)]);
    let mut occurrences = vec![top, child];
    let removals = Removals {
        applied: vec![AppliedRemove {
            path_unread: true,
            ..remove(10)
        }],
        ..Removals::default()
    };
    let losses = apply_removals(
        &mut occurrences,
        &parents_of,
        &carriers,
        &[],
        removals,
        &components,
    );
    assert_eq!(losses.len(), 1);
    assert!(!losses[0].message.contains("DR-4344"));
    assert_eq!(suppressed(&occurrences), vec![None, Some(true)]);
}

#[test]
fn a_root_instance_is_no_removed_occurrence() {
    let (components, root) = rooted(60);
    let carriers = [carrier(10)];
    let mut top = occurrence("root", &carriers[0]);
    top.id = root;
    top.native_ref = None;
    let mut occurrences = vec![top];
    let losses = apply_removals(
        &mut occurrences,
        &parents(&[]),
        &carriers,
        &[],
        removes(&[60]),
        &components,
    );
    assert_eq!(
        codes(&losses),
        [F3dLossCode::RemovedOccurrenceNative.kind()]
    );
    assert!(
        losses[0].message.contains("carrier 60 is a root instance"),
        "{}",
        losses[0].message
    );
    assert_eq!(suppressed(&occurrences), vec![None]);
}

#[test]
fn an_external_occurrence_is_removed_by_its_placement_carrier() {
    let carriers = [carrier(10)];
    let references = [xref_reference(50)];
    let mut external = occurrence("external", &carriers[0]);
    external.native_ref = cadmpeg_ir::native::native_record_id(references[0].id.clone());
    let mut occurrences = vec![occurrence("local", &carriers[0]), external];
    let losses = apply_removals(
        &mut occurrences,
        &parents(&[]),
        &carriers,
        &references,
        removes(&[50]),
        &BTreeMap::new(),
    );
    assert_eq!(
        codes(&losses),
        [F3dLossCode::RemovedOccurrenceSuppressed.kind()]
    );
    assert_eq!(suppressed(&occurrences), vec![None, Some(true)]);
}
