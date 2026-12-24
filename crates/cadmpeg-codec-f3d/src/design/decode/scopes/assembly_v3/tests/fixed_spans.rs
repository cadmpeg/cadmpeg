// SPDX-License-Identifier: Apache-2.0
//! Version-3 scopes whose span also selects a fixed scope layout.

use super::extended_tails::add_tail_reference;
use super::*;
use crate::loss::F3dLossCode;

pub(super) struct Fixture {
    pub(super) bytes: Vec<u8>,
    pub(super) scope: DesignParameterScope,
    pub(super) owners: Vec<DesignParameterOwner>,
    pub(super) types: StreamTypes<'static>,
}

/// A scope with four reference-table entries, its four alignment owners at
/// local ordinals 0 through 3, and both operand paths when `paths` is set. The
/// expanded prologue spans 627 bytes; the tail with an added reference adds
/// ten bytes, and the compact prologue takes four away.
pub(super) fn fixed_span(expanded: bool, added_reference: bool, paths: bool) -> Fixture {
    let (mut bytes, mut scope, mut owners, mut types) =
        versioned_fixture(3, 4, false, expanded, false, 0);
    owners.truncate(4);
    if added_reference {
        add_tail_reference(&mut bytes, &mut scope, &mut types, false);
    }
    if paths {
        append_paths(&mut bytes, &mut types);
    }
    Fixture {
        bytes,
        scope,
        owners,
        types,
    }
}

impl Fixture {
    fn decode(
        &self,
    ) -> (
        Option<DesignAssemblyAlignment>,
        Vec<cadmpeg_ir::report::loss::LossKind>,
    ) {
        let claims = super::super::separate_joint::JointClaims::new();
        crate::test_support::with_decode_context(|ctx| {
            let records = IndexedRecordOffsets::build(&self.bytes);
            let sources = super::super::separate_joint::Sources {
                bytes: &self.bytes,
                records: &records,
                types: &self.types,
                owners: &self.owners,
                occurrences: &[],
            };
            let mut decoded =
                super::super::super::assembly_alignment::exact_assembly_alignment_with_types(
                    ctx,
                    &self.bytes,
                    &records,
                    &self.scope,
                    &self.owners,
                    &self.types,
                )?;
            let mut losses = Vec::new();
            if let Some(alignment) = &mut decoded {
                super::super::separate_joint::bind(&sources, &self.scope, alignment, || &claims)?;
                losses = fixed_layout_losses(&self.bytes, &self.scope, alignment, &self.types);
            }
            Ok::<_, CodecError>((decoded, losses.into_iter().map(|loss| loss.code).collect()))
        })
        .unwrap()
    }

    fn valid(&self, alignment: &DesignAssemblyAlignment) -> bool {
        valid_alignment(&self.scope, alignment, &self.types, &self.owners)
    }

    fn scope_with(&self, alignment: DesignAssemblyAlignment) -> DesignParameterScope {
        let mut scope = self.scope.clone();
        if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
            *slot = Some(alignment);
        }
        scope
    }

    /// Name joint record 28 in place of the record before the scope.
    fn name_earlier_joint(&mut self) {
        let grammar = parse(&self.bytes, &self.scope, &self.types).unwrap();
        let at = grammar.locator_offsets[1] + grammar.stride;
        self.bytes[at + 1..at + 9].copy_from_slice(&28_u64.to_le_bytes());
        self.types.insert(28, (JOINT_TYPE_GUID, 4));
    }

    fn set_classes(&mut self, class: &str, paired: &str) {
        let end = usize::try_from(self.scope.paired_byte_offset()).unwrap();
        self.bytes[4..7].copy_from_slice(class.as_bytes());
        self.bytes[end + 4..end + 7].copy_from_slice(paired.as_bytes());
        self.scope.class_tag = class.to_owned().try_into().unwrap();
        self.scope.paired_class_tag = paired.to_owned().try_into().unwrap();
    }

    /// Store the state bytes of the feature.
    fn set_state(&mut self, state: [u8; 3]) {
        let at = usize::try_from(self.scope.feature_ordinal_offset()).unwrap() + 16;
        self.bytes[at..at + 3].copy_from_slice(&state);
    }

    /// Store the no-result and rolled-back flags.
    pub(super) fn set_flags(&mut self, flags: [u8; 2]) {
        let end = usize::try_from(self.scope.paired_byte_offset()).unwrap();
        self.bytes[end - 15..end - 13].copy_from_slice(&flags);
    }
}

fn is_qualified(alignment: &DesignAssemblyAlignment) -> bool {
    matches!(
        alignment.form,
        Some(DesignAssemblyAlignmentForm::Qualified(_))
    )
}

/// A scope of `references` table entries, of which the last ones name its
/// `owners` parameter owners in local order. The alignment owners start at
/// local ordinal `first_owner`, and `run` names the additional owners of a tail
/// with an added reference. `identity` leaves out the first matrix.
fn table_scope(
    name: &str,
    [expanded, identity]: [bool; 2],
    references: u32,
    owners: u32,
    first_owner: u32,
    run: Option<&[u32]>,
) -> Fixture {
    let (mut bytes, mut scope, mut all, mut types) =
        named_fixture(3, references, false, expanded, identity, first_owner, name);
    all.truncate(usize::try_from(owners).unwrap());
    let fillers = references - owners;
    let members = (0..references)
        .zip(scope.reference_members().offsets())
        .map(|(entry, offset)| Located {
            value: match entry.checked_sub(fillers) {
                None => 70 + entry,
                Some(ordinal) => 100 + 3 * ordinal,
            },
            offset: *offset,
        })
        .collect::<Vec<_>>();
    for member in &members {
        let at = usize::try_from(member.offset).unwrap();
        bytes[at..at + 4].copy_from_slice(&member.value.to_le_bytes());
    }
    scope
        .try_edit(|draft| draft.reference_members = ReferenceRun::located(members))
        .unwrap();
    if let Some(run) = run {
        if !run.is_empty() {
            extended_tails::add_owner_run(&mut bytes, &mut scope, &types, run, false);
        }
        add_tail_reference(&mut bytes, &mut scope, &mut types, false);
    }
    append_paths(&mut bytes, &mut types);
    Fixture {
        bytes,
        scope,
        owners: all,
        types,
    }
}

/// The tail with an added reference and no additional owners.
const NO_RUN: Option<&[u32]> = Some(&[]);

#[test]
fn a_version_three_scope_of_a_fixed_span_states_its_facing() {
    let cases: [(_, fn() -> Fixture); 5] = [
        (627, || fixed_span(true, false, true)),
        (633, || fixed_span(false, true, true)),
        (637, || fixed_span(true, true, true)),
        (692, || {
            table_scope("Assemble", [true, false], 9, 4, 0, NO_RUN)
        }),
        (732, || {
            table_scope("Assemble", [false, false], 13, 8, 4, NO_RUN)
        }),
    ];
    for (span, fixture) in cases {
        let mut fixture = fixture();
        assert_eq!(fixture.scope.frame_length(), span);
        let facing_at = if matches!(span, 633 | 732) { 21 } else { 25 };
        for (byte, facing) in [
            (0, DesignJointFrameSense::Aligned),
            (1, DesignJointFrameSense::Opposed),
        ] {
            fixture.bytes[facing_at] = byte;
            let (decoded, losses) = fixture.decode();
            let decoded = decoded.unwrap();
            assert_eq!(decoded.frame_sense, Some(facing), "span {span}");
            assert!(is_qualified(&decoded));
            assert!(decoded.paths_place_occurrences);
            assert!(losses.is_empty());
            assert_eq!(decoded.offset(), [2.0, -3.0, 4.0]);
            assert!((decoded.angle() - std::f64::consts::FRAC_PI_2).abs() < EPS_ALIGNMENT);
            assert_eq!(decoded.additional_tail_reference.is_some(), span != 627);
            assert!(fixture.valid(&decoded));
            let mut moved = decoded.clone();
            moved.owners[0].offset += 1;
            assert!(!fixture.valid(&moved));
            let mut unplaced = decoded;
            unplaced.paths_place_occurrences = false;
            assert!(!fixture.valid(&unplaced));
        }
    }
}

#[test]
fn the_paths_of_a_fixed_span_scope_place_their_occurrences() {
    let fixture = fixed_span(true, false, true);
    let decoded = fixture.decode().0.unwrap();
    assert!(!relation_only(&fixture.scope, &decoded, &fixture.types));
    assert!(!joint_binds_after_merge(
        &fixture.scope_with(decoded.clone()),
        &fixture.types
    ));
    let wire = cadmpeg_core::serde_erase::json::to_value(&decoded).unwrap();
    let restored: DesignAssemblyAlignment =
        cadmpeg_core::serde_erase::json::from_value(wire).unwrap();
    assert_eq!(restored, decoded);

    // The fixed layout takes four owners at the local ordinals 0 through 3,
    // which are the last table entries.
    let mut fifth_owner = fixed_span(true, false, true);
    let (_, _, owners, _) = versioned_fixture(3, 4, false, true, false, 0);
    fifth_owner.owners.push(owners[4].clone());
    let mut ordinal_gap = fixed_span(true, false, true);
    ordinal_gap.owners[3] = short_owner(&ordinal_gap.owners[3], 4);
    let mut owners_first = table_scope("Assemble", [true, false], 9, 4, 0, NO_RUN);
    let members = owners_first.scope.reference_members();
    let values = members.values().copied().collect::<Vec<_>>();
    let rotated = values[5..]
        .iter()
        .chain(&values[..5])
        .zip(members.offsets())
        .map(|(value, offset)| Located {
            value: *value,
            offset: *offset,
        })
        .collect::<Vec<_>>();
    for member in &rotated {
        let at = usize::try_from(member.offset).unwrap();
        owners_first.bytes[at..at + 4].copy_from_slice(&member.value.to_le_bytes());
    }
    owners_first
        .scope
        .try_edit(|draft| draft.reference_members = ReferenceRun::located(rotated))
        .unwrap();
    let other_span = fixed_span(false, false, true);
    assert_eq!(other_span.scope.frame_length(), 623);
    for fixture in [fifth_owner, ordinal_gap, owners_first, other_span] {
        let (decoded, losses) = fixture.decode();
        let mut decoded = decoded.unwrap();
        assert!(is_qualified(&decoded));
        assert!(losses.is_empty());
        assert!(relation_only(&fixture.scope, &decoded, &fixture.types));
        assert!(fixture.valid(&decoded));
        decoded.paths_place_occurrences = true;
        assert!(!fixture.valid(&decoded));
    }
}

#[test]
fn a_fixed_span_scope_keeps_its_paths_and_charges_an_unconfirmed_binding() {
    let binding = F3dLossCode::AssemblyMotionBindingAssumed.kind();
    let paths = F3dLossCode::AssemblyNoResultPathsAssumed.kind();
    let cases = [
        (true, [0, 0], vec![binding.clone()]),
        (false, [0, 1], vec![paths.clone()]),
        (false, [1, 0], vec![paths.clone()]),
        (false, [1, 1], vec![paths.clone()]),
        (true, [1, 1], vec![binding, paths]),
    ];
    for (earlier_joint, flags, expected) in cases {
        let mut fixture = fixed_span(false, true, true);
        fixture.set_flags(flags);
        if earlier_joint {
            fixture.name_earlier_joint();
        }
        let (decoded, losses) = fixture.decode();
        let decoded = decoded.unwrap();
        assert!(is_qualified(&decoded), "flags {flags:?}");
        assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
        assert_eq!(losses, expected, "flags {flags:?}");
        assert!(fixture.valid(&decoded));
    }
}

#[test]
fn a_suppressed_fixed_span_scope_states_its_paths_without_a_loss() {
    let mut fixture = fixed_span(false, true, true);
    fixture.set_state([1, 1, 0]);
    fixture.set_flags([1, 0]);
    let (decoded, losses) = fixture.decode();
    let decoded = decoded.unwrap();
    assert!(is_qualified(&decoded));
    assert!(decoded.paths_place_occurrences);
    assert!(losses.is_empty());
    assert!(fixture.valid(&decoded));
}

/// Scope versions 2 and 4 keep the reading of the fixed layout.
#[test]
fn another_scope_version_keeps_the_fixed_layout() {
    for version in [2, 4] {
        let mut fixture = fixed_span(true, false, true);
        fixture.types.insert(30, (TYPE_GUID, version));
        let (decoded, losses) = fixture.decode();
        let decoded = decoded.unwrap();
        assert_eq!(decoded.frame_sense, None, "version {version}");
        assert!(!decoded.paths_place_occurrences);
        assert!(losses.is_empty());
    }
}

/// A 627-byte scope of a variable-reference class pair, whose owners have
/// class 289 and 103-byte frames.
fn variable_reference_scope(class: &str, paired: &str) -> Fixture {
    let mut fixture = fixed_span(true, false, true);
    fixture.set_classes(class, paired);
    fixture.owners = fixture
        .owners
        .iter()
        .map(|owner| short_owner(owner, owner.local_ordinal()))
        .collect();
    fixture
}

/// `owner` at `local_ordinal`, with class 289 and a 103-byte frame.
fn short_owner(owner: &DesignParameterOwner, local_ordinal: u32) -> DesignParameterOwner {
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: owner.id().to_owned(),
        byte_offset: u64::from(owner.record_index()) * 200,
        frame_length: 103,
        class_tag: "289".to_owned().try_into().unwrap(),
        record_index: owner.record_index(),
        scope_record_index: 30,
        local_ordinal,
        evaluated_value: owner.evaluated_value().get(),
        evaluated_value_offset: owner.evaluated_value_offset(),
        parameter_record_index: owner.record_index() + 1,
        owned_ordinal: local_ordinal,
        variant: None,
        companion_record_index: owner.record_index() + 2,
    })
    .unwrap()
}

/// Append a record of `len` bytes with paired class `264`, the marked
/// references `marks` and the GUIDs at `guids`.
fn append_record(
    bytes: &mut Vec<u8>,
    class: [u8; 3],
    index: u32,
    len: usize,
    marks: &[(usize, u32)],
    guids: &[usize],
) -> usize {
    let start = bytes.len();
    indexed_header(bytes, class, index);
    bytes.resize(start + len, 0);
    for (at, target) in marks {
        crate::test_support::write_marked_reference(bytes, start + at, *target);
    }
    for at in guids {
        let guid = crate::bytes::lp_utf16_bytes(OTHER_GUID).unwrap();
        bytes[start + at..start + at + guid.len()].copy_from_slice(&guid);
    }
    indexed_header(bytes, *b"264", index);
    start
}

/// Append a class-307 `JointOrigin` scope.
fn append_joint_origin(fixture: &mut Fixture, index: u32) {
    use crate::layout::assembly_class_307_264_joint_origin_scope as origin;
    let mut marks = vec![
        (origin::FIRST_REFERENCE, 31),
        (origin::SECOND_REFERENCE, 32),
    ];
    for ordinal in 0..12 {
        marks.push((origin::REFERENCE_ENTRIES + 11 * ordinal, 70));
    }
    let bytes = &mut fixture.bytes;
    let start = append_record(
        bytes,
        *b"307",
        index,
        origin::LEN,
        &marks,
        &[origin::IDENTITY_GUID],
    );
    let mut write = |at: usize, value: &[u8]| {
        bytes[start + at..start + at + value.len()].copy_from_slice(value);
    };
    write(
        origin::REFERENCE_COUNT,
        &origin::REFERENCE_COUNT_VALUE.to_le_bytes(),
    );
    write(origin::REFERENCE_TRAILER, &origin::REFERENCE_TRAILER_VALUE);
    write(
        origin::KIND_CODE_UNIT_COUNT,
        &crate::bytes::lp_utf16_bytes("JointOrigin").unwrap(),
    );
}

/// The scope keeps the values of its fixed layout, and the loss names it.
fn keeps_the_fixed_layout(fixture: &Fixture, qualified: bool, case: &str) {
    let (decoded, losses) = fixture.decode();
    let decoded = decoded.unwrap();
    assert_eq!(decoded.frame_sense, None, "{case}");
    assert_eq!(is_qualified(&decoded), qualified, "{case}");
    assert!(!decoded.paths_place_occurrences, "{case}");
    assert!(decoded.additional_owner_run.is_none(), "{case}");
    assert!(decoded.additional_tail_reference.is_none(), "{case}");
    assert_eq!(
        losses,
        [F3dLossCode::AssemblyScopeGrammarUnread.kind()],
        "{case}"
    );
    let (fixed, losses) = Fixture {
        bytes: fixture.bytes.clone(),
        scope: fixture.scope.clone(),
        owners: fixture.owners.clone(),
        types: fixture
            .types
            .iter()
            .map(|(index, row)| (*index, if *index == 30 { (TYPE_GUID, 2) } else { *row }))
            .collect(),
    }
    .decode();
    let fixed = fixed.unwrap();
    assert!(losses.is_empty(), "{case}");
    assert_eq!(fixed.owners, decoded.owners, "{case}");
    assert_eq!(fixed.offset(), decoded.offset(), "{case}");
    assert_eq!(fixed.operand_frames(), decoded.operand_frames(), "{case}");
}

#[test]
fn a_fixed_span_scope_in_another_form_keeps_its_fixed_layout() {
    let mut foreign_joint = fixed_span(true, false, true);
    foreign_joint.types.insert(29, (OTHER_GUID, 4));
    keeps_the_fixed_layout(&foreign_joint, true, "foreign joint record");
    // A set state byte needs the no-result flag.
    let mut bad_state = fixed_span(true, false, true);
    bad_state.set_state([1, 0, 0]);
    keeps_the_fixed_layout(&bad_state, true, "state bytes");
    keeps_the_fixed_layout(&fixed_span(true, false, false), false, "no operand paths");
    let identity = table_scope("Assemble", [false, true], 16, 4, 0, NO_RUN);
    assert_eq!(identity.scope.frame_length(), 637);
    keeps_the_fixed_layout(&identity, false, "connector without a matrix");
    // The owner references follow the second frame and four zero bytes in
    // angle, Z, X, Y order.
    let mut other_order = fixed_span(true, false, true);
    crate::test_support::write_marked_reference(&mut other_order.bytes, 312 + 22, 106);
    crate::test_support::write_marked_reference(&mut other_order.bytes, 312 + 33, 103);
    keeps_the_fixed_layout(&other_order, true, "owner references in another order");
}

#[test]
fn a_732_byte_scope_with_additional_owners_keeps_its_fixed_layout() {
    let run = [100, 103, 106, 109];
    let fixture = table_scope("Assemble", [false, false], 9, 8, 4, Some(&run));
    assert_eq!(fixture.scope.frame_length(), 732);
    keeps_the_fixed_layout(&fixture, true, "additional owners");
}

#[test]
fn a_class_430_262_scope_keeps_its_fixed_layout() {
    for (span, expanded) in [(744, false), (748, true)] {
        let mut fixture = table_scope("Assemble", [expanded, false], 15, 8, 4, None);
        fixture.set_classes("430", "262");
        assert_eq!(fixture.scope.frame_length(), span);
        keeps_the_fixed_layout(&fixture, true, "class pair 430/262");
    }
}

#[test]
fn a_604_byte_scope_keeps_its_fixed_layout() {
    let fixture = table_scope("Assemble", [false, true], 13, 8, 4, NO_RUN);
    assert_eq!(fixture.scope.frame_length(), 604);
    keeps_the_fixed_layout(&fixture, false, "datum envelope");
}

#[test]
fn an_axial_scope_keeps_its_fixed_layout() {
    let fixture = table_scope("Assembler", [true, false], 10, 6, 0, NO_RUN);
    assert_eq!(fixture.scope.frame_length(), 705);
    keeps_the_fixed_layout(&fixture, false, "axial span");
}

#[test]
fn a_variable_reference_scope_keeps_its_fixed_layout() {
    for (class, paired) in [("283", "264"), ("347", "260")] {
        let fixture = variable_reference_scope(class, paired);
        keeps_the_fixed_layout(&fixture, true, class);

        let mut origins = variable_reference_scope(class, paired);
        append_joint_origin(&mut origins, 10);
        append_joint_origin(&mut origins, 20);
        indexed_header(&mut origins.bytes, *b"494", 201);
        keeps_the_fixed_layout(&origins, true, "JointOrigin operands");
        let decoded = origins.decode().0.unwrap();
        assert!(decoded.operand_path_refs().is_none());
    }
}

#[test]
fn a_path_that_skips_its_wrapper_index_keeps_the_version_grammar() {
    let mut fixture = fixed_span(true, false, false);
    super::skipped_wrapper_index::append_paths(&mut fixture.bytes, &mut fixture.types);
    let (decoded, losses) = fixture.decode();
    let mut decoded = decoded.unwrap();
    assert!(is_qualified(&decoded));
    assert!(losses.is_empty());
    assert!(relation_only(&fixture.scope, &decoded, &fixture.types));
    assert!(fixture.valid(&decoded));
    decoded.paths_place_occurrences = true;
    assert!(!fixture.valid(&decoded));

    fixture.types.insert(29, (OTHER_GUID, 4));
    let (decoded, losses) = fixture.decode();
    assert_eq!(decoded.unwrap().frame_sense, None);
    assert_eq!(losses, [F3dLossCode::AssemblyScopeGrammarUnread.kind()]);
}
