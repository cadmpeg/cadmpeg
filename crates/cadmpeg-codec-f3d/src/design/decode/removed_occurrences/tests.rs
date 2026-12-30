// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::decode::components::{ComponentDefinition, StreamComponents};
use crate::design::decode::scope_tables::SCOPE_MEMBER_TYPE;
use crate::design::decode::scopes::position::OPERATION_BASE_TYPE_GUID;
use crate::metastream::MODERN_SERIALIZER_MAGIC;
use crate::test_support::cut_paste;
use crate::test_support::occurrence_tree::{
    carrier, guid, occurrence, parents, xref_reference, STREAM,
};
use crate::test_support::record_archive::with_secondary_records;
use crate::test_support::remove_instance::{
    item_tail, paired, relation_record, removal, tail_reference, typed_reference, BaseRows,
    RelationForm, State, Tail, APPLIED, COMPANION_TYPE_GUID, MARKED, NEW_COMPONENT_GROUP_TYPE_GUID,
    RELATION, RELATION_TAG, REMOVE, REMOVE_TAG, SLOTTED, UNSLOTTED,
};
use crate::test_support::streams_fixture::design_metastream_with_magic;
use crate::test_support::timeline_fixture::{append_timeline_of, TIMELINE_TYPE};
use crate::test_support::zip_fixture::{
    f3d_with_smbh_and_instance_properties_and_design_with_metastream, with_scan,
};
use crate::test_support::{local_reference, lp_utf16};
use cadmpeg_f3d_native::records::entity_header::DesignTimelineItemTail;
use cadmpeg_f3d_native::records::feature::occurrence_transfer::{
    DesignOccurrenceTransfer, DesignPasteOwner,
};
use cadmpeg_f3d_native::records::feature::scope::DesignScopeTailFlags;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const OWNER: u64 = 91;
const CARRIER: u32 = 10;
const KIND: &str = "RemoveInstance";
const MOVED_KEY: &str = "11111111-2222-3333-4444-555555555555";
const ENTRY: &str = "Design/BulkStream.dat";
const ARCHIVE_ENTRY: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";

fn plain_removal(state: State) -> Vec<u8> {
    removal(
        &[0; 22],
        &local_reference(u64::from(RELATION)),
        NULL_KEY,
        KIND,
        &item_tail(Tail::Plain78, state),
    )
}

/// The relation that an applied Remove of the form `form` names.
fn applied_relation(record: &[u8], form: ItemForm) -> Option<u64> {
    match read_removal(record, Some(form))? {
        Removal::Applied { relation, .. } => Some(relation),
        Removal::Moved | Removal::Inactive { .. } => None,
    }
}

/// A type-table row: type, base type, version, add-in and record.
type Row<'a> = (&'a str, &'a str, u32, &'a str, u32);

/// A Design stream with one Remove, one occurrence relation, two owner
/// collections and a timeline.
struct Design<'a> {
    remove: Vec<u8>,
    remove_owner: Vec<u8>,
    /// The record index of a copy of the Remove.
    second_remove: Option<u32>,
    relation: Vec<u8>,
    relation_owner: Vec<u8>,
    remove_row: Row<'a>,
    relation_row: Row<'a>,
    /// The type that registers [`OWNER`] and the record after it.
    owner_type: &'a str,
    /// Records of a further type-table row and its type, by default the one of
    /// the owner collection.
    also_registered: &'a [u64],
    also_registered_type: &'a str,
    /// The items of the timeline.
    items: &'a [u32],
    /// The rows of the two base types.
    base_rows: BaseRows,
}

impl Default for Design<'_> {
    fn default() -> Self {
        Self {
            remove: plain_removal(APPLIED),
            remove_owner: local_reference(OWNER),
            second_remove: None,
            relation: relation_record(RelationForm::Plain58, u64::from(CARRIER)),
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
            also_registered: &[],
            also_registered_type: OWNER_TYPE,
            items: &[REMOVE],
            base_rows: MARKED,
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
        let second = self.second_remove.map(|index| {
            let at = bytes.len();
            let mut copy = self.remove.clone();
            copy[7..11].copy_from_slice(&index.to_le_bytes());
            bytes.extend(copy);
            let end = bytes.len();
            bytes.extend(paired(REMOVE_TAG, index, &self.remove_owner));
            (u64::from(index), offset(at), offset(end))
        });
        let rows = [self.remove_row, self.relation_row];
        let mut entities = rows.map(|row| vec![u64::from(row.4)]);
        entities[0].extend(second.map(|(index, ..)| index));
        let mut types = rows
            .iter()
            .zip(&entities)
            .map(|(row, entities)| (row.0, row.1, row.2, row.3, entities.as_slice()))
            .collect::<Vec<_>>();
        types.push((self.owner_type, "", 0, "Fusion", &[OWNER, OWNER + 1]));
        types.push((
            self.also_registered_type,
            "",
            0,
            "Fusion",
            self.also_registered,
        ));
        let mut records = vec![
            (u64::from(RELATION), 0),
            (u64::from(REMOVE), offset(remove_at)),
        ];
        records.extend(second.map(|(index, at, _)| (index, at)));
        append_timeline_of(
            &mut bytes,
            &mut records,
            types.len(),
            &self
                .items
                .iter()
                .copied()
                .map(u64::from)
                .collect::<Vec<_>>(),
        );
        types.push(TIMELINE_TYPE);
        let no_entities: &[u64] = &[];
        types.extend(
            self.base_rows
                .iter()
                .map(|&(guid, version, add_in)| (guid, "", version, add_in, no_entities)),
        );
        let meta = design_metastream_with_magic(&types, &records, magic);
        let mut ends = vec![
            (u64::from(RELATION), offset(self.relation.len())),
            (u64::from(REMOVE), offset(remove_end)),
        ];
        ends.extend(second.map(|(index, _, end)| (index, end)));
        let meta = with_secondary_records(meta, &ends);
        (bytes, meta)
    }

    fn read(&self) -> Removals {
        self.read_beside(StreamScopes::default())
    }

    /// The Removes of the stream, whose scopes state `stated`.
    fn read_beside(&self, mut stated: StreamScopes) -> Removals {
        stated.list(self.items.iter().copied().map(u64::from));
        self.read_stated(stated)
    }

    /// The Removes of the stream, whose scopes and decoded timelines state
    /// `stated`.
    fn read_stated(&self, stated: StreamScopes) -> Removals {
        let (bytes, meta) = self.streams(MODERN_SERIALIZER_MAGIC);
        read_streams(&bytes, &meta, stated)
    }
}

fn read_streams(bytes: &[u8], meta: &[u8], stated: StreamScopes) -> Removals {
    let meta = crate::metastream::parse(meta, "Design1/MetaStream.dat").unwrap();
    read_parsed(bytes, &meta, stated)
}

fn read_parsed(bytes: &[u8], meta: &MetaStream, stated: StreamScopes) -> Removals {
    let mut out = Removals::default();
    let stream = StreamRemovals {
        bytes,
        meta,
        entry: ENTRY,
        scope: STREAM,
        stated,
        magic: MODERN_SERIALIZER_MAGIC,
    };
    stream.read(&remove_records(meta), &mut out).unwrap();
    out
}

/// An archive with `design` as its Design segment.
fn archive(design: &Design<'_>, magic: u32) -> Vec<u8> {
    let (bulk, meta) = design.streams(magic);
    f3d_with_smbh_and_instance_properties_and_design_with_metastream(&[], &[], &bulk, &meta)
}

fn removals(
    scan: &ContainerScan<'_>,
    scopes: &[DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
) -> Removals {
    decode_removals(scan, scopes, timelines).unwrap()
}

fn decoded(archive: &[u8], scopes: &[DesignParameterScope]) -> Removals {
    with_scan(archive, |scan| {
        let mut losses = Vec::new();
        let timelines =
            crate::design::decode::meta::decode_feature_timelines(scan, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses:#?}");
        removals(scan, scopes, &timelines)
    })
}

fn remove(target: u32) -> ResolvedRemove {
    ResolvedRemove {
        record: RemoveRecord {
            entry: ENTRY.to_owned(),
            entity: u64::from(target),
            offset: Some(0),
        },
        stream: STREAM.to_owned(),
        target,
        timeline_unread: false,
        form_assumed: false,
        prefix_assumed: false,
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
    for (form, items) in [
        (Tail::Plain78, ItemForm::Marked),
        (Tail::Plain77, ItemForm::Slotted),
        (Tail::Plain76, ItemForm::Unslotted),
        (Tail::Typed196, ItemForm::Unslotted),
    ] {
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
            applied_relation(&record, items),
            Some(u64::from(RELATION)),
            "{form:?}"
        );
    }
}

#[test]
fn a_localized_kind_and_a_custom_label_do_not_change_the_reading() {
    for (form, items) in [
        (Tail::Plain78, ItemForm::Marked),
        (Tail::Plain77, ItemForm::Slotted),
        (Tail::Plain76, ItemForm::Unslotted),
    ] {
        let mut tail = item_tail(form, APPLIED);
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
        assert_eq!(
            applied_relation(&record, items),
            Some(u64::from(RELATION)),
            "{form:?}"
        );
    }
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
                read_removal(&plain_removal(state), Some(ItemForm::Marked)),
                Some(Removal::Inactive { .. })
            ),
            "{state:?}"
        );
        let stated = StreamScopes {
            rolled_back: HashMap::from([(u64::from(REMOVE), state.2 == 1)]),
            ..StreamScopes::default()
        };
        let found = Design {
            remove: plain_removal(state),
            ..Design::default()
        }
        .read_beside(stated);
        assert_eq!(outcome(&found), applied(&[]), "{state:?}");
        assert_eq!(
            found
                .inactive
                .iter()
                .map(|item| item.target)
                .collect::<Vec<_>>(),
            [CARRIER]
        );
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
        let stated = StreamScopes {
            rolled_back: HashMap::from([(u64::from(REMOVE), state.2 == 1)]),
            ..StreamScopes::default()
        };
        let found = Design {
            remove: plain_removal(state),
            ..Design::default()
        }
        .read_beside(stated);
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
    let mut duration = plain();
    duration[38..46].copy_from_slice(&f64::NAN.to_le_bytes());
    let mut companion = plain();
    companion[50] = 0;
    // The mark of the 78-byte form without its null reference.
    let mut marked = item_tail(Tail::Plain78, APPLIED);
    assert_eq!(marked.remove(30), 0);
    for tail in [long, state, flag, duration, companion, marked] {
        let record = removal(
            &[0; 22],
            &local_reference(u64::from(RELATION)),
            NULL_KEY,
            KIND,
            &tail,
        );
        assert_eq!(read_removal(&record, Some(ItemForm::Unslotted)), None);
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
        assert_eq!(
            read_removal(&record, Some(ItemForm::Marked)).is_some(),
            read,
            "{units}"
        );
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
        assert_eq!(read_removal(&record, Some(ItemForm::Marked)), None);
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
    assert_eq!(
        applied_relation(&record, ItemForm::Slotted),
        Some(u64::from(RELATION))
    );
}

#[test]
fn other_bytes_before_the_relation_name_the_assumption() {
    let mut nonzero = [0; 22];
    nonzero[21] = 1;
    for (before, assumed) in [
        (&[0; 22][..], false),
        (&nonzero, true),
        (&[0; 23], true),
        (&[0; 21], true),
    ] {
        let removals = Design {
            remove: removal(
                before,
                &local_reference(u64::from(RELATION)),
                NULL_KEY,
                KIND,
                &item_tail(Tail::Plain78, APPLIED),
            ),
            ..Design::default()
        }
        .read();
        assert_eq!(removals.applied[0].prefix_assumed, assumed);
        let carriers = [carrier(CARRIER)];
        let mut occurrences = vec![occurrence("first", &carriers[0])];
        let losses = apply(&mut occurrences, &parents(&[]), &carriers, removals);
        assert_eq!(suppressed(&occurrences), [Some(true)]);
        let code = if assumed {
            F3dLossCode::RemovedOccurrenceAssumed
        } else {
            F3dLossCode::RemovedOccurrenceSuppressed
        };
        assert_eq!(codes(&losses), [code.kind()]);
        assert_eq!(losses[0].message.contains("DR-4344"), assumed);
    }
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
    let named = || StreamScopes {
        cut: BTreeSet::from([u64::from(REMOVE)]),
        ..StreamScopes::default()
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
        note.message.contains("no decoded CutPaste scope"),
        "{}",
        note.message
    );
    assert_ne!(*note, record(&moved()).unread());
    let partial = |count| StreamScopes {
        partial: (0..count).collect(),
        ..StreamScopes::default()
    };
    // A scope that is not read can be the one of the record.
    let paired = |found: &Removals, records: usize| {
        assert!(found.applied.is_empty() && found.native.named.is_empty());
        assert_eq!(found.assumed.named.len(), records);
        for note in &found.assumed.named {
            assert_eq!(note.code, F3dLossCode::RemovedOccurrenceAssumed.kind());
            assert!(note.message.contains("removal half"), "{note:?}");
            assert!(note.message.contains("DR-4344"), "{note:?}");
        }
    };
    paired(&moved().read_beside(partial(1)), 1);
    // A registered paste record that is no decoded scope can state the Remove.
    let undecoded = Design {
        also_registered_type: PASTE_TYPE,
        also_registered: &[77],
        ..moved()
    };
    paired(&undecoded.read(), 1);
    let decoded = StreamScopes {
        pasted: BTreeSet::from([77]),
        ..StreamScopes::default()
    };
    assert_eq!(undecoded.read_beside(decoded).native.named.len(), 1);
    let two = Design {
        second_remove: Some(REMOVE + 20),
        ..moved()
    };
    assert_eq!(two.read_beside(partial(1)).native.named.len(), 2);
    paired(&two.read_beside(partial(2)), 2);
}

#[test]
fn the_cut_paste_scopes_of_a_stream_name_their_removals() {
    let owner = || DesignPasteOwner {
        collection: 8,
        context: 6,
        component: 3,
    };
    let mut scope = cut_paste::scope_with_references(false, 0, false);
    let cuts = StreamScopes::by_stream(std::slice::from_ref(&scope), &[]);
    assert!(cuts[STREAM].cut.is_empty());
    assert_eq!(cuts[STREAM].partial.len(), 1);
    assert!(cuts[STREAM].pasted.is_empty());
    let record = u64::from(scope.record_index);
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
    let cuts = StreamScopes::by_stream(&scopes, &[]);
    assert_eq!(cuts.len(), 1);
    assert_eq!(cuts[STREAM].cut, BTreeSet::from([u64::from(REMOVE)]));
    assert!(cuts[STREAM].partial.is_empty());
    assert_eq!(cuts[STREAM].pasted, BTreeSet::from([record]));
    let [mut scope] = scopes;
    for (stream, stated) in [
        (cadmpeg_f3d_native::ids::native_scope(ARCHIVE_ENTRY), true),
        ("f3d:other".to_owned(), false),
    ] {
        scope.id = scope.id.replacen(STREAM, &stream, 1);
        let archive = archive(&moved(), MODERN_SERIALIZER_MAGIC);
        let found = decoded(&archive, std::slice::from_ref(&scope));
        assert_eq!(found.native.named.is_empty(), stated, "{stream}");
        scope.id = scope.id.replacen(&stream, STREAM, 1);
    }
}

#[test]
fn a_remove_that_no_timeline_lists_is_unread() {
    let design = Design {
        items: &[RELATION],
        ..Design::default()
    };
    for found in [
        design.read(),
        decoded(&archive(&design, MODERN_SERIALIZER_MAGIC), &[]),
    ] {
        assert!(found.applied.is_empty());
        let [note] = &found.native.named[..] else {
            panic!("one note")
        };
        assert_eq!(note.code, F3dLossCode::RemovedOccurrenceNative.kind());
    }
    let inactive = Design {
        remove: plain_removal(([0; 3], 0, 1)),
        ..design
    };
    assert_eq!(outcome(&inactive.read()), applied(&[]));
    let suppressed = Design {
        remove: plain_removal(([0, 1, 0], 1, 0)),
        ..inactive
    };
    assert_eq!(outcome(&suppressed.read()), applied(&[]));
}

#[test]
fn a_remove_beside_an_undecoded_timeline_is_applied_with_the_assumption() {
    for (items, assumed) in [(&[RELATION][..], true), (&[REMOVE], false)] {
        let archive = archive(
            &Design {
                items,
                ..Design::default()
            },
            MODERN_SERIALIZER_MAGIC,
        );
        let found = with_scan(&archive, |scan| removals(scan, &[], &[]));
        assert_eq!(found.applied.len(), 1);
        assert!(found.applied[0].timeline_unread);
        assert!(found.native.named.is_empty());
        assert_eq!(decoded(&archive, &[]).applied.len(), usize::from(!assumed));
    }
    let rolled_back = Design {
        remove: plain_removal(([0; 3], 0, 1)),
        ..Design::default()
    };
    let archive = archive(&rolled_back, MODERN_SERIALIZER_MAGIC);
    let found = with_scan(&archive, |scan| removals(scan, &[], &[]));
    let [note] = &found.native.named[..] else {
        panic!("one note")
    };
    assert!(note.message.contains("DR-523"), "{note:?}");
    // A decoded timeline lists the Remove, and another one is not decoded.
    let mut stated = StreamScopes::default();
    stated.list([u64::from(REMOVE)].into_iter());
    stated.timelines = 0;
    let found = Design::default().read_stated(stated);
    assert_eq!(found.applied.len(), 1);
    assert!(!found.applied[0].timeline_unread);
    let removals = Removals {
        applied: vec![ResolvedRemove {
            timeline_unread: true,
            ..remove(10)
        }],
        ..Removals::default()
    };
    let carriers = [carrier(10)];
    let mut occurrences = vec![occurrence("first", &carriers[0])];
    let losses = apply(&mut occurrences, &parents(&[]), &carriers, removals);
    assert_eq!(suppressed(&occurrences), [Some(true)]);
    let [loss] = &losses[..] else {
        panic!("one loss")
    };
    assert_eq!(loss.code, F3dLossCode::RemovedOccurrenceAssumed.kind());
    assert!(
        loss.message
            .contains("A timeline of the stream is not decoded"),
        "{loss:?}"
    );
}

#[test]
fn a_rolled_back_remove_before_a_built_item_is_unread() {
    let remove = u64::from(REMOVE);
    let (built, unread) = (
        Some(Reason::RolledBackBeforeBuilt),
        Some(Reason::RolledBackUnplaced),
    );
    for (state, run, expected) in [
        (0, [Some(false), None, Some(false)], None),
        (0, [Some(false), None, Some(true)], None),
        (0, [None, None, None], None),
        (0, [Some(true), None, None], None),
        (0, [Some(true), None, Some(true)], None),
        (0, [Some(true), None, Some(false)], None),
        (1, [Some(false), Some(true), Some(true)], None),
        (1, [None, Some(true), Some(true)], None),
        (1, [Some(false), None, Some(true)], None),
        (1, [Some(true), Some(true), None], unread),
        (1, [None, None, Some(false)], built),
        (1, [None, Some(true), Some(false)], built),
    ] {
        let mut stated = StreamScopes {
            rolled_back: [1, remove, 2]
                .into_iter()
                .zip(run)
                .filter_map(|(item, flag)| Some((item, flag?)))
                .collect(),
            ..StreamScopes::default()
        };
        stated.list([1, remove, 2].into_iter());
        let refused = stated.refuse(remove, state == 1, false);
        assert_eq!(
            refused.map(|(reason, _)| reason),
            expected,
            "{state} {run:?}"
        );
    }
}

#[test]
fn the_scope_after_a_rolled_back_remove_states_whether_it_is_built() {
    const ITEMS: &[u32] = &[REMOVE, RELATION];
    let mut scope = cut_paste::scope_with_references(false, 0, false);
    scope.id = scope.id.replacen(
        STREAM,
        &cadmpeg_f3d_native::ids::native_scope(ARCHIVE_ENTRY),
        1,
    );
    scope.record_index = RELATION;
    let design = |state| Design {
        remove: plain_removal(([0; 3], 0, state)),
        items: ITEMS,
        ..Design::default()
    };
    for (rolled_back, state, refused) in [
        (true, 0, None),
        (true, 1, None),
        (false, 1, Some("a built item follows it")),
    ] {
        scope.tail_flags = Some(DesignScopeTailFlags {
            suppression: [false; 2],
            unevaluated: false,
            wide_state: None,
            state_offset: 0,
            no_result: false,
            rolled_back,
            no_result_offset: 0,
            envelope_offset: None,
        });
        let archive = archive(&design(state), MODERN_SERIALIZER_MAGIC);
        let found = decoded(&archive, std::slice::from_ref(&scope));
        assert_eq!(found.applied.len(), usize::from(state == 0));
        let texts = found
            .native
            .named
            .iter()
            .map(|note| refused.is_some_and(|text| note.message.contains(text)));
        assert_eq!(
            texts.collect::<Vec<_>>(),
            vec![true; usize::from(refused.is_some())]
        );
    }
}

#[test]
fn the_item_tails_of_a_timeline_state_its_items_without_a_scope() {
    let flags = DesignScopeTailFlags {
        suppression: [false; 2],
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result: false,
        rolled_back: false,
        no_result_offset: 0,
        envelope_offset: None,
    };
    let read = |remove: State, item: u32| {
        let archive = archive(
            &Design {
                remove: plain_removal(remove),
                items: &[REMOVE, RELATION],
                ..Design::default()
            },
            MODERN_SERIALIZER_MAGIC,
        );
        with_scan(&archive, |scan| {
            let timelines =
                crate::design::decode::meta::decode_feature_timelines(scan, &mut Vec::new())
                    .unwrap()
                    .into_iter()
                    .map(|timeline| {
                        timeline
                            .with_item_tails(vec![DesignTimelineItemTail {
                                record_index: u64::from(item),
                                flags,
                                parameter_owner_record_indices: Vec::new(),
                                unlinked_derive: false,
                            }])
                            .unwrap()
                    })
                    .collect::<Vec<_>>();
            removals(scan, &[], &timelines)
        })
    };
    // The item after the rolled-back Remove is built.
    assert_eq!(read(([0; 3], 0, 1), RELATION).native.named.len(), 1);
    // The no-result flag has its note with and without a tail of the item.
    for item in [RELATION, REMOVE] {
        assert_eq!(read(([0; 3], 1, 0), item).assumed.named.len(), 1);
    }
}

#[test]
fn a_remove_that_two_timelines_list_agrees_with_both() {
    let remove = u64::from(REMOVE);
    for runs in [[&[remove, 1][..], &[remove]], [&[remove], &[remove, 1]]] {
        let mut stated = StreamScopes {
            rolled_back: HashMap::from([(1, false), (remove, true)]),
            ..StreamScopes::default()
        };
        for run in runs {
            stated.list(run.iter().copied());
        }
        assert!(stated.refuse(remove, true, false).is_some());
        assert!(stated.refuse(remove, false, false).is_none());
    }
}

#[test]
fn the_base_versions_select_the_item_tail_and_the_relation() {
    let tails = [Tail::Plain78, Tail::Plain77, Tail::Plain76, Tail::Typed196];
    let relations = [
        RelationForm::Plain58,
        RelationForm::Plain57,
        RelationForm::Typed177,
    ];
    for (base_rows, items, read_tails, read_relations) in [
        (MARKED, ItemForm::Marked, 0..1, 0..1),
        (SLOTTED, ItemForm::Slotted, 1..2, 1..2),
        (UNSLOTTED, ItemForm::Unslotted, 2..4, 1..3),
    ] {
        for (tail_at, tail) in tails.into_iter().enumerate() {
            let remove = removal(
                &[0; 22],
                &local_reference(u64::from(RELATION)),
                NULL_KEY,
                KIND,
                &item_tail(tail, APPLIED),
            );
            let tail_read = read_tails.contains(&tail_at);
            assert_eq!(
                applied_relation(&remove, items).is_some(),
                tail_read,
                "{items:?} {tail:?}"
            );
            for (relation_at, relation) in relations.into_iter().enumerate() {
                let design = Design {
                    remove: remove.clone(),
                    relation: relation_record(relation, u64::from(CARRIER)),
                    base_rows,
                    ..Design::default()
                };
                let expected = if tail_read && read_relations.contains(&relation_at) {
                    applied(&[CARRIER])
                } else {
                    unread(&design)
                };
                assert_eq!(
                    outcome(&design.read()),
                    expected,
                    "{items:?} {tail:?} {relation:?}"
                );
            }
        }
    }
}

#[test]
fn base_rows_without_a_specified_form_leave_a_remove_unread() {
    const SCOPE: (&str, u32, &str) = (OPERATION_BASE_TYPE_GUID, 4, "Fusion");
    const ITEM: (&str, u32, &str) = (SCOPE_MEMBER_TYPE, 2, "Fusion");
    let rows: [BaseRows; 9] = [
        &[],
        &[SCOPE],
        &[ITEM],
        &[SCOPE, SCOPE, ITEM],
        &[SCOPE, ITEM, ITEM],
        &[(OPERATION_BASE_TYPE_GUID, 4, "Body"), ITEM],
        &[SCOPE, (SCOPE_MEMBER_TYPE, 2, "Body")],
        &[(OPERATION_BASE_TYPE_GUID, 3, "Fusion"), ITEM],
        &[(OPERATION_BASE_TYPE_GUID, 5, "Fusion"), ITEM],
    ];
    for base_rows in rows {
        assert_unread(&Design {
            base_rows,
            ..Design::default()
        });
        assert_eq!(
            outcome(
                &Design {
                    base_rows,
                    ..moved()
                }
                .read()
            ),
            outcome(&moved().read()),
            "{base_rows:?}"
        );
    }
}

#[test]
fn a_typed_owner_reference_names_the_owner_collection() {
    let found = Design {
        remove_owner: typed_reference(OWNER, OWNER_TYPE),
        ..Design::default()
    }
    .read();
    assert_eq!(outcome(&found), applied(&[CARRIER]));
    for (remove_owner, relation_owner) in [
        (COMPANION_TYPE_GUID, OWNER_TYPE),
        (OWNER_TYPE, COMPANION_TYPE_GUID),
    ] {
        assert_unread(&Design {
            remove_owner: typed_reference(OWNER, remove_owner),
            relation_owner: typed_reference(OWNER, relation_owner),
            ..Design::default()
        });
    }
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
    let companion_type = |at: usize| {
        let mut relation = relation_record(RelationForm::Typed177, u64::from(CARRIER));
        assert_eq!(relation[at..at + 36], COMPANION_TYPE_GUID.as_bytes()[..]);
        relation[at] = b'z';
        relation
    };
    let mut typed_carrier = plain();
    typed_carrier.splice(
        21..32,
        typed_reference(u64::from(CARRIER), OCCURRENCE_PLACEMENT_TYPE_GUID),
    );
    let mut flagged = relation_record(RelationForm::Typed177, u64::from(CARRIER));
    flagged.insert(21 + 51, 1);
    let unslotted = removal(
        &[0; 22],
        &local_reference(u64::from(RELATION)),
        NULL_KEY,
        KIND,
        &item_tail(Tail::Plain76, APPLIED),
    );
    for relation in [
        zero_run,
        short,
        carrier_type,
        companion_type(21 + 51 + 2 + 9 + 4),
        typed_carrier,
        flagged,
    ] {
        assert_unread(&Design {
            relation,
            remove: unslotted.clone(),
            base_rows: UNSLOTTED,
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
fn a_record_that_two_rows_register_is_unread() {
    for record in [u64::from(REMOVE), u64::from(RELATION), OWNER] {
        assert_unread(&Design {
            also_registered: &[record],
            ..Design::default()
        });
    }
}

#[test]
fn a_record_that_its_row_lists_twice_is_one_record() {
    let design = Design::default();
    let (bytes, meta) = design.streams(MODERN_SERIALIZER_MAGIC);
    let mut meta = crate::metastream::parse(&meta, "Design1/MetaStream.dat").unwrap();
    for row in &mut meta.types {
        let entities = row.entities.values().chain(row.entities.values());
        row.entities = cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
            entities.copied().collect(),
        );
    }
    let mut stated = StreamScopes::default();
    stated.list(design.items.iter().copied().map(u64::from));
    let found = read_parsed(&bytes, &meta, stated);
    assert_eq!(outcome(&found), outcome(&design.read()));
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
fn only_the_unslotted_form_admits_an_inline_type_and_only_the_relation_type() {
    for (form, tail, guid, read) in [
        (
            ItemForm::Unslotted,
            Tail::Typed196,
            DERIVED_INSTANCE_RELATION_TYPE_GUID,
            true,
        ),
        (
            ItemForm::Unslotted,
            Tail::Typed196,
            NEW_COMPONENT_GROUP_TYPE_GUID,
            false,
        ),
        (
            ItemForm::Slotted,
            Tail::Plain77,
            DERIVED_INSTANCE_RELATION_TYPE_GUID,
            false,
        ),
        (
            ItemForm::Marked,
            Tail::Plain78,
            DERIVED_INSTANCE_RELATION_TYPE_GUID,
            false,
        ),
    ] {
        let record = removal(
            &[0; 22],
            &typed_reference(u64::from(RELATION), guid),
            NULL_KEY,
            KIND,
            &item_tail(tail, APPLIED),
        );
        assert_eq!(
            applied_relation(&record, form).is_some(),
            read,
            "{form:?} {guid}"
        );
    }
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
        assert_eq!(found.applied[0].form_assumed, version != 3, "{version}");
    }
}

#[test]
fn an_assumed_form_of_a_remove_names_the_assumption() {
    for (base_rows, tail, relation, assumed) in [
        (MARKED, Tail::Plain78, RelationForm::Plain58, false),
        (SLOTTED, Tail::Plain77, RelationForm::Plain57, true),
        (UNSLOTTED, Tail::Plain76, RelationForm::Plain57, true),
        (UNSLOTTED, Tail::Typed196, RelationForm::Typed177, true),
    ] {
        let removals = Design {
            remove: removal(
                &[0; 22],
                &local_reference(u64::from(RELATION)),
                NULL_KEY,
                KIND,
                &item_tail(tail, APPLIED),
            ),
            relation: relation_record(relation, u64::from(CARRIER)),
            base_rows,
            ..Design::default()
        }
        .read();
        let carriers = [carrier(CARRIER)];
        let mut occurrences = vec![occurrence("first", &carriers[0])];
        let losses = apply(&mut occurrences, &parents(&[]), &carriers, removals);
        assert_eq!(suppressed(&occurrences), [Some(true)]);
        let code = if assumed {
            F3dLossCode::RemovedOccurrenceAssumed
        } else {
            F3dLossCode::RemovedOccurrenceSuppressed
        };
        assert_eq!(codes(&losses), [code.kind()], "{tail:?}");

        // A Remove that is not applied has the same assumption.
        let inactive = Design {
            remove: removal(
                &[0; 22],
                &local_reference(u64::from(RELATION)),
                NULL_KEY,
                KIND,
                &item_tail(tail, ([0, 1, 0], 1, 0)),
            ),
            base_rows,
            ..Design::default()
        }
        .read();
        assert!(inactive.applied.is_empty() && inactive.native.named.is_empty());
        let notes = &inactive.assumed.named;
        assert_eq!(notes.len(), usize::from(assumed), "{tail:?}");
        for note in notes {
            assert_eq!(note.code, F3dLossCode::RemovedOccurrenceAssumed.kind());
        }
    }
}

#[test]
fn the_design_streams_of_an_archive_give_the_removes() {
    for magic in [MODERN_SERIALIZER_MAGIC, MODERN_SERIALIZER_MAGIC - 1] {
        let design = Design::default();
        let expected = ResolvedRemove {
            record: RemoveRecord {
                entry: ARCHIVE_ENTRY.to_owned(),
                ..record(&design)
            },
            stream: cadmpeg_f3d_native::ids::native_scope(ARCHIVE_ENTRY),
            target: CARRIER,
            timeline_unread: false,
            form_assumed: magic != MODERN_SERIALIZER_MAGIC,
            prefix_assumed: false,
        };
        assert_eq!(
            decoded(&archive(&design, magic), &[]),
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
        &mut RemovalTargets::default(),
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
            .contains(" 1 occurrence record(s) of it are stated"),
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
        [F3dLossCode::RemovedOccurrenceAssumed.kind()]
    );
    assert!(
        losses[0]
            .message
            .contains(" 2 occurrence record(s) of it are stated"),
        "{}",
        losses[0].message
    );
    assert!(losses[0].message.contains("DR-4344"));
    assert_eq!(
        suppressed(&occurrences),
        vec![None, Some(true), None, Some(true)]
    );
}

#[test]
fn a_remove_counts_only_the_occurrences_that_no_other_operation_suppresses() {
    let carriers = [carrier(10), carrier(20), carrier(21)];
    let mut occurrences = vec![
        occurrence("first", &carriers[1]),
        occurrence("inside_first", &carriers[0]),
        occurrence("second", &carriers[2]),
        occurrence("inside_second", &carriers[0]),
    ];
    let parents = parents(&[("inside_first", "first"), ("inside_second", "second")]);
    occurrences[1].suppressed = Some(true);
    occurrences[2].suppressed = Some(true);
    let losses = apply(
        &mut occurrences,
        &parents,
        &carriers,
        removes(&[10, 20, 21, 20]),
    );
    assert_eq!(
        codes(&losses),
        [
            F3dLossCode::RemovedOccurrenceAssumed.kind(),
            F3dLossCode::RemovedOccurrenceSuppressed.kind(),
            F3dLossCode::RemovedOccurrenceSuppressed.kind(),
            F3dLossCode::RemovedOccurrenceSuppressed.kind(),
        ]
    );
    for (loss, text) in losses.iter().zip([
        "; 1 of its 2 occurrence record(s) are stated as suppressed for this Remove, and the others are stated so for another operation,",
        "; 1 occurrence record(s) of it are stated as suppressed,",
        "; 0 of its 1 occurrence record(s) are stated as suppressed for this Remove,",
        "; 0 of its 1 occurrence record(s) are stated as suppressed for this Remove,",
    ]) {
        assert!(loss.message.contains(text), "{}", loss.message);
    }
    assert_eq!(
        suppressed(&occurrences),
        vec![Some(true), Some(true), Some(true), Some(true)]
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
            .contains(" 1 occurrence record(s) of it are stated"),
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
        losses[0]
            .message
            .contains("carrier 12 is bound to no neutral"),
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
    removals.native.push(unread.clone(), Reason::Unread);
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
fn a_further_note_keeps_the_text_of_its_reason() {
    let mut notes = CappedNotes::default();
    let note = |text: &str| {
        remove(10)
            .record
            .note(F3dLossCode::RemovedOccurrenceNative, text)
    };
    for _ in 0..=MAX_REMOVE_NOTES {
        notes.push(note("first."), Reason::Unread);
    }
    notes.push(note("second."), Reason::RootInstance);
    let further = notes.into_losses().skip(MAX_REMOVE_NOTES);
    let texts = further.map(|loss| (loss.count, loss.message.ends_with("second.")));
    assert_eq!(
        texts.collect::<Vec<_>>(),
        [(Some(1), false), (Some(1), true)]
    );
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
    removals.applied.push(remove(10));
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

/// The record extents of the `MetaStream` pass the end of a cut `BulkStream`.
#[test]
fn a_damaged_record_index_leaves_each_remove_unread() {
    const SECOND: u32 = REMOVE + 2;
    let design = Design {
        second_remove: Some(SECOND),
        ..Design::default()
    };
    let (bytes, meta) = design.streams(MODERN_SERIALIZER_MAGIC);
    let found = read_streams(&bytes[..bytes.len() / 2], &meta, StreamScopes::default());
    let unread = [REMOVE, SECOND].map(|entity| {
        RemoveRecord {
            entry: ENTRY.to_owned(),
            entity: u64::from(entity),
            offset: None,
        }
        .unread()
    });
    assert_eq!(outcome(&found), (Vec::new(), unread.to_vec(), 0));
}

#[test]
fn a_remove_of_an_inner_occurrence_names_the_placement_assumption() {
    let carriers = [carrier(10), carrier(20)];
    let mut occurrences = vec![
        occurrence("outer", &carriers[1]),
        occurrence("inside", &carriers[0]),
    ];
    let parents = parents(&[("inside", "outer")]);
    for (target, assumed) in [(10, true), (20, false)] {
        let losses = apply(&mut occurrences, &parents, &carriers, removes(&[target]));
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].message.contains("DR-4344"), assumed, "{target}");
        let code = if assumed {
            F3dLossCode::RemovedOccurrenceAssumed
        } else {
            F3dLossCode::RemovedOccurrenceSuppressed
        };
        assert_eq!(codes(&losses), [code.kind()], "{target}");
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
    let losses = apply_removals(
        &mut occurrences,
        &parents_of,
        &carriers,
        &[],
        removes(&[10]),
        &components,
        &mut RemovalTargets::default(),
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
        &mut RemovalTargets::default(),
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
        &mut RemovalTargets::default(),
    );
    assert_eq!(
        codes(&losses),
        [F3dLossCode::RemovedOccurrenceSuppressed.kind()]
    );
    assert_eq!(suppressed(&occurrences), vec![None, Some(true)]);
}

#[test]
fn one_remove_names_each_occurrence_of_its_carrier() {
    let carriers = [carrier(CARRIER)];
    let mut occurrences = vec![
        occurrence("first", &carriers[0]),
        occurrence("second", &carriers[0]),
    ];
    let expected = occurrences
        .iter()
        .map(|occurrence| occurrence.id.clone())
        .collect::<Vec<_>>();
    let mut targets = RemovalTargets::default();
    apply_removals(
        &mut occurrences,
        &parents(&[]),
        &carriers,
        &[],
        removes(&[CARRIER]),
        &BTreeMap::new(),
        &mut targets,
    );
    assert_eq!(
        targets.0.get(&(STREAM.to_owned(), u64::from(CARRIER))),
        Some(&expected)
    );
    assert_eq!(suppressed(&occurrences), [Some(true), Some(true)]);
}
