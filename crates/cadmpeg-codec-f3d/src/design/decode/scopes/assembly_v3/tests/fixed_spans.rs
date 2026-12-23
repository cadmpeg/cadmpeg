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
        self.decode_with(&super::super::separate_joint::JointClaims::new(), &[])
    }

    /// Decode with the joint records that scopes claim and the occurrences.
    pub(super) fn decode_with(
        &self,
        claims: &super::super::separate_joint::JointClaims,
        occurrences: &[crate::records::feature::assembly_features::DesignComponentOccurrence],
    ) -> (
        Option<DesignAssemblyAlignment>,
        Vec<cadmpeg_ir::report::loss::LossKind>,
    ) {
        let mut losses = Vec::new();
        let alignment = crate::test_support::with_decode_context(|ctx| {
            super::super::super::assembly_alignment::assembly_alignment(
                ctx,
                &super::super::separate_joint::Sources {
                    bytes: &self.bytes,
                    records: &IndexedRecordOffsets::build(&self.bytes),
                    types: &self.types,
                    owners: &self.owners,
                    occurrences,
                },
                &self.scope,
                || claims,
                &mut losses,
            )
        })
        .unwrap();
        (
            alignment,
            losses.into_iter().map(|loss| loss.code).collect(),
        )
    }

    pub(super) fn valid(&self, alignment: &DesignAssemblyAlignment) -> bool {
        valid_alignment(&self.scope, alignment, &self.types, &self.owners)
    }

    fn scope_with(&self, alignment: DesignAssemblyAlignment) -> DesignParameterScope {
        let mut scope = self.scope.clone();
        if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
            *slot = Some(alignment);
        }
        scope
    }

    fn project(
        &self,
        alignment: DesignAssemblyAlignment,
    ) -> crate::design::assembly::AssemblyJointProjection {
        let scope = self.scope_with(alignment);
        crate::design::assembly::project_assembly_joints(
            &[scope],
            &[],
            &crate::design::components::ComponentInserts::decide(&[], &[], &[]),
            &[],
        )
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
    fn set_flags(&mut self, flags: [u8; 2]) {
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

#[test]
fn a_version_three_scope_of_a_fixed_span_states_its_facing() {
    for (expanded, added_reference, span) in
        [(true, false, 627), (false, true, 633), (true, true, 637)]
    {
        for (byte, facing) in [
            (0, DesignJointFrameSense::Aligned),
            (1, DesignJointFrameSense::Opposed),
        ] {
            let mut fixture = fixed_span(expanded, added_reference, true);
            assert_eq!(fixture.scope.frame_length(), span);
            fixture.bytes[21 + 4 * usize::from(expanded)] = byte;
            let (decoded, losses) = fixture.decode();
            let decoded = decoded.unwrap();
            assert_eq!(decoded.frame_sense, Some(facing), "span {span}");
            assert!(is_qualified(&decoded));
            assert!(losses.is_empty());
            assert_eq!(decoded.offset(), [2.0, -3.0, 4.0]);
            assert!((decoded.angle() - std::f64::consts::FRAC_PI_2).abs() < EPS_ALIGNMENT);
            assert_eq!(decoded.additional_tail_reference.is_some(), added_reference);
            assert!(fixture.valid(&decoded));
            let mut moved = decoded.clone();
            moved.owners[0].offset += 1;
            assert!(!fixture.valid(&moved));

            // The fixed layout alone reads the same frames of a scope that has
            // no registered type, without a facing.
            fixture.types.remove(&30);
            let (fixed, losses) = fixture.decode();
            let fixed = fixed.unwrap();
            assert_eq!(fixed.frame_sense, None);
            assert_eq!(fixed.operand_frames(), decoded.operand_frames());
            assert!(losses.is_empty());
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
    let mut unqualified = decoded.clone();
    unqualified.form = Some(DesignAssemblyAlignmentForm::Frames {
        frames: decoded.operand_frames().unwrap(),
    });
    assert!(!fixture.valid(&unqualified));
    unqualified.paths_place_occurrences = false;
    assert!(fixture.valid(&unqualified));

    let wire = cadmpeg_core::serde_erase::json::to_value(&decoded).unwrap();
    let restored: DesignAssemblyAlignment =
        cadmpeg_core::serde_erase::json::from_value(wire).unwrap();
    assert_eq!(restored, decoded);

    // The fixed layout of this span takes four parameter owners.
    let mut fifth_owner = fixed_span(true, false, true);
    let (_, _, owners, _) = versioned_fixture(3, 4, false, true, false, 0);
    fifth_owner.owners.push(owners[4].clone());
    let decoded = fifth_owner.decode().0.unwrap();
    assert!(is_qualified(&decoded));
    assert!(relation_only(
        &fifth_owner.scope,
        &decoded,
        &fifth_owner.types
    ));

    let other_span = fixed_span(false, false, true);
    assert_eq!(other_span.scope.frame_length(), 623);
    let decoded = other_span.decode().0.unwrap();
    assert!(relation_only(
        &other_span.scope,
        &decoded,
        &other_span.types
    ));
}

#[test]
fn a_fixed_span_scope_takes_its_offsets_from_its_owner_references() {
    let mut fixture = fixed_span(true, false, true);
    // The owner references follow the second frame and four zero bytes in
    // angle, Z, X, Y order.
    let (x, y) = (312 + 22, 312 + 33);
    fixture.bytes[x + 1..x + 5].copy_from_slice(&106_u32.to_le_bytes());
    fixture.bytes[y + 1..y + 5].copy_from_slice(&103_u32.to_le_bytes());
    let (decoded, losses) = fixture.decode();
    let decoded = decoded.unwrap();
    assert_eq!(decoded.offset(), [-3.0, 2.0, 4.0]);
    assert!(is_qualified(&decoded));
    assert!(fixture.valid(&decoded));
    assert!(losses.is_empty());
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
fn a_fixed_span_scope_without_paths_states_its_joint_with_native_connectors() {
    let fixture = fixed_span(true, false, false);
    let (decoded, losses) = fixture.decode();
    let decoded = decoded.unwrap();
    assert!(!is_qualified(&decoded));
    assert!(losses.is_empty());
    let projection = fixture.project(decoded);
    assert_eq!(projection.joints.len(), 1);
    assert_eq!(
        projection.joints[0].sense,
        Some(DesignJointFrameSense::Opposed)
    );
    for code in [
        F3dLossCode::AssemblyConnectorOperandsAssumed,
        F3dLossCode::AssemblyMotionBindingAssumed,
    ] {
        assert!(projection
            .losses
            .iter()
            .any(|loss| loss.code == code.kind()));
    }
}

#[test]
fn a_fixed_span_scope_that_the_version_grammar_refuses_names_the_loss() {
    let frames = fixed_span(true, false, true)
        .decode()
        .0
        .unwrap()
        .operand_frames();
    let mut foreign_joint = fixed_span(true, false, true);
    foreign_joint.types.insert(29, (OTHER_GUID, 4));
    // A set state byte needs the no-result flag.
    let mut bad_state = fixed_span(true, false, true);
    bad_state.set_state([1, 0, 0]);
    for fixture in [foreign_joint, bad_state] {
        let (decoded, losses) = fixture.decode();
        let decoded = decoded.unwrap();
        assert_eq!(decoded.frame_sense, None);
        assert_eq!(decoded.operand_frames(), frames);
        assert!(is_qualified(&decoded));
        assert!(!decoded.paths_place_occurrences);
        assert_eq!(losses, [F3dLossCode::AssemblyScopeGrammarUnread.kind()]);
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

/// A scope of `references` table entries, of which the last ones name its
/// `owners` parameter owners in local order. The alignment owners start at
/// local ordinal `first_owner`, and `run` names the additional owners.
fn table_scope(
    expanded: bool,
    references: u32,
    owners: u32,
    first_owner: u32,
    run: Option<&[u32]>,
) -> Fixture {
    let (mut bytes, mut scope, mut all, mut types) =
        versioned_fixture(3, references, false, expanded, false, first_owner);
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

#[test]
fn the_longer_fixed_spans_state_their_facing() {
    /// The added tail reference without additional owners.
    const NO_RUN: Option<&[u32]> = Some(&[]);
    let plain = ("499", "498");
    let placement = ("430", "262");
    for (span, classes, build) in [
        (692, plain, (true, 9, 4, 0, NO_RUN)),
        (732, plain, (false, 13, 8, 4, NO_RUN)),
        (744, placement, (false, 15, 8, 4, None)),
        (748, placement, (true, 15, 8, 4, None)),
    ] {
        for (byte, facing) in [
            (0, DesignJointFrameSense::Aligned),
            (1, DesignJointFrameSense::Opposed),
        ] {
            let (expanded, references, owners, first_owner, run) = build;
            let mut fixture = table_scope(expanded, references, owners, first_owner, run);
            fixture.set_classes(classes.0, classes.1);
            fixture.bytes[21 + 4 * usize::from(expanded)] = byte;
            assert_eq!(fixture.scope.frame_length(), span);
            let (decoded, losses) = fixture.decode();
            let decoded = decoded.unwrap();
            assert_eq!(decoded.frame_sense, Some(facing), "span {span}");
            assert_eq!(decoded.offset(), [2.0, -3.0, 4.0]);
            assert!(is_qualified(&decoded));
            assert!(decoded.paths_place_occurrences, "span {span}");
            assert!(losses.is_empty());
            assert!(fixture.valid(&decoded));
        }
    }
}

/// The class pair selects the fixed layout of the 744-byte span.
#[test]
fn another_class_pair_of_the_744_byte_span_has_no_fixed_layout() {
    let fixture = table_scope(false, 15, 8, 4, None);
    let (decoded, losses) = fixture.decode();
    let mut decoded = decoded.unwrap();
    assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
    assert!(!decoded.paths_place_occurrences);
    assert!(losses.is_empty());
    assert!(fixture.valid(&decoded));
    decoded.paths_place_occurrences = true;
    assert!(!fixture.valid(&decoded));
}

#[test]
fn a_732_byte_scope_can_name_its_placement_owners_as_additional_owners() {
    for (first_owner, run) in [(4, [100, 103, 106, 109]), (0, [112, 115, 118, 121])] {
        let fixture = table_scope(false, 9, 8, first_owner, Some(&run));
        assert_eq!(fixture.scope.frame_length(), 732);
        let (decoded, losses) = fixture.decode();
        let decoded = decoded.unwrap();
        assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
        assert_eq!(decoded.offset(), [2.0, -3.0, 4.0]);
        assert!(decoded.paths_place_occurrences);
        assert!(losses.is_empty());
        let stored = &decoded.additional_owner_run.as_ref().unwrap().references;
        assert!(stored.iter().map(|owner| &owner.value).eq(&run));
        assert!(fixture.valid(&decoded));
        let mut fewer = fixture.owners.clone();
        fewer.pop();
        assert!(!valid_alignment(
            &fixture.scope,
            &decoded,
            &fixture.types,
            &fewer
        ));
        let projection = fixture.project(decoded);
        assert_eq!(projection.joints.len(), 1);
        for code in [
            F3dLossCode::AssemblyAdditionalOwnerMotionAssumed,
            F3dLossCode::AssemblyJointMotionUndecoded,
        ] {
            assert!(projection
                .losses
                .iter()
                .any(|loss| loss.code == code.kind()));
        }

        // The additional owners are in local order.
        let mut swapped = run;
        swapped.swap(0, 1);
        let (decoded, losses) = table_scope(false, 9, 8, first_owner, Some(&swapped)).decode();
        assert_eq!(decoded.unwrap().frame_sense, None);
        assert_eq!(losses, [F3dLossCode::AssemblyScopeGrammarUnread.kind()]);
    }
}

#[test]
fn a_path_that_skips_its_wrapper_index_keeps_the_version_grammar() {
    let with_gap = || {
        let mut fixture = fixed_span(true, false, false);
        super::skipped_wrapper_index::append_paths(&mut fixture.bytes, &mut fixture.types);
        fixture
    };
    let fixture = with_gap();
    let (decoded, losses) = fixture.decode();
    let decoded = decoded.unwrap();
    assert!(is_qualified(&decoded));
    assert!(losses.is_empty());
    assert!(relation_only(&fixture.scope, &decoded, &fixture.types));
    assert!(joint_binds_after_merge(
        &fixture.scope_with(decoded.clone()),
        &fixture.types
    ));
    assert!(fixture.valid(&decoded));
    let mut placing = decoded;
    placing.paths_place_occurrences = true;
    assert!(!fixture.valid(&placing));

    let mut earlier_joint = with_gap();
    earlier_joint.name_earlier_joint();
    let mut rolled_back = with_gap();
    rolled_back.set_flags([1, 1]);
    for fixture in [earlier_joint, rolled_back] {
        let (decoded, losses) = fixture.decode();
        let decoded = decoded.unwrap();
        assert!(!is_qualified(&decoded));
        assert!(!decoded.paths_place_occurrences);
        assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
        assert!(losses.is_empty());
    }
}

/// A 627-byte scope of a variable-reference class pair, whose owners have
/// class 289 and 103-byte frames.
pub(super) fn variable_reference_scope(class: &str, paired: &str, paths: bool) -> Fixture {
    let mut fixture = fixed_span(true, false, paths);
    fixture.set_classes(class, paired);
    fixture.owners = fixture
        .owners
        .iter()
        .map(|owner| short_owner("289", owner, owner.record_index(), owner.local_ordinal()))
        .collect();
    fixture
}

/// The parameter owner `record_index` with the value of `owner` in a 103-byte
/// frame of class `class`.
fn short_owner(
    class: &str,
    owner: &DesignParameterOwner,
    record_index: u32,
    local_ordinal: u32,
) -> DesignParameterOwner {
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{record_index}"),
        byte_offset: u64::from(record_index) * 200,
        frame_length: 103,
        class_tag: class.to_owned().try_into().unwrap(),
        record_index,
        scope_record_index: 30,
        local_ordinal,
        evaluated_value: owner.evaluated_value().get(),
        evaluated_value_offset: u64::from(record_index) * 200 + 40,
        parameter_record_index: record_index + 1,
        owned_ordinal: local_ordinal,
        variant: None,
        companion_record_index: record_index + 2,
    })
    .unwrap()
}

#[test]
fn a_variable_reference_scope_states_its_facing() {
    for (class, paired) in [("283", "264"), ("347", "260")] {
        let fixture = variable_reference_scope(class, paired, true);
        let (decoded, losses) = fixture.decode();
        let decoded = decoded.unwrap();
        assert!(is_qualified(&decoded));
        assert!(decoded.paths_place_occurrences);
        assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
        assert!(losses.is_empty());
        assert!(fixture.valid(&decoded));
    }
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

/// Append the class-363 carrier of a connector and the records it names.
fn append_carrier(fixture: &mut Fixture, carrier: u32, transform: [[f64; 4]; 4]) {
    use crate::layout::{
        assembly_class_363_264_frame_360_leading as leading,
        assembly_class_363_264_frame_363_carrier as frame,
        assembly_class_363_264_frame_386_terminal as terminal,
        assembly_class_363_264_frame_388_identity as identity,
    };
    let bytes = &mut fixture.bytes;
    let [first, last, first_identity, last_identity] =
        [carrier + 1, carrier + 2, carrier + 3, carrier + 4];
    append_record(
        bytes,
        *b"360",
        first,
        leading::LEN,
        &[
            (leading::IDENTITY_REFERENCE, first_identity),
            (leading::SCOPE_REFERENCE, 30),
        ],
        &[],
    );
    append_record(
        bytes,
        *b"386",
        last,
        terminal::LEN,
        &[
            (terminal::IDENTITY_REFERENCE, last_identity),
            (terminal::SCOPE_REFERENCE, 30),
        ],
        &[],
    );
    for index in [first_identity, last_identity] {
        append_record(
            bytes,
            *b"388",
            index,
            identity::LEN,
            &[(identity::SCOPE_REFERENCE, 30)],
            &[identity::OCCURRENCE_GUID, identity::COMPONENT_IDENTITY_GUID],
        );
    }
    let mut marks = vec![
        (frame::LEADING_REFERENCE, first),
        (frame::TERMINAL_REFERENCE, last),
        (frame::REPEATED_LEADING_REFERENCE, first),
        (frame::REPEATED_TERMINAL_REFERENCE, last),
        (frame::SCOPE_REFERENCE, 30),
    ];
    for (ordinal, owner) in [100, 103, 106, 109].into_iter().enumerate() {
        marks.push((frame::PLACEMENT_OWNER_REFERENCES + 11 * ordinal, owner));
    }
    let start = append_record(bytes, *b"363", carrier, frame::LEN, &marks, &[]);
    for (ordinal, value) in transform.into_iter().flatten().enumerate() {
        let at = start + frame::TRANSFORM + 8 * ordinal;
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
}

/// Append a class-307 `JointOrigin` scope.
pub(super) fn append_joint_origin(fixture: &mut Fixture, index: u32) {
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

#[test]
fn the_carriers_of_a_variable_reference_scope_keep_its_facing() {
    let base = variable_reference_scope("283", "264", false);
    let transforms = base
        .decode()
        .0
        .unwrap()
        .operand_frames()
        .unwrap()
        .map(|frame| frame.transform.rows());
    for carriers in [[true, true], [true, false], [false, false]] {
        for flags in [[0, 0], [0, 1]] {
            let mut fixture = variable_reference_scope("283", "264", false);
            fixture.set_flags(flags);
            for ((index, transform), carrier) in [10, 20].into_iter().zip(transforms).zip(carriers)
            {
                if carrier {
                    append_carrier(&mut fixture, index, transform);
                } else {
                    append_joint_origin(&mut fixture, index);
                }
            }
            indexed_header(&mut fixture.bytes, *b"494", 200);
            let (decoded, losses) = fixture.decode();
            let decoded = decoded.unwrap();
            let Some(DesignAssemblyAlignmentForm::Qualified(operands)) = &decoded.form else {
                panic!("qualified connectors: {losses:?}");
            };
            for (operand, carrier) in operands.iter().zip(carriers) {
                assert_eq!(operand.qualifier.occurrence_path().is_some(), carrier);
            }
            assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
            if flags == [0, 0] {
                assert!(losses.is_empty(), "{losses:?}");
            } else {
                assert_eq!(losses, [F3dLossCode::AssemblyNoResultPathsAssumed.kind()]);
            }
            assert!(fixture.valid(&decoded));

            let mut elsewhere = decoded.clone();
            elsewhere.paths_place_occurrences = false;
            assert!(!fixture.valid(&elsewhere));
            let mut other_carrier = decoded;
            if let Some(DesignAssemblyAlignmentForm::Qualified(operands)) = &mut other_carrier.form
            {
                let [first, second] = operands;
                std::mem::swap(&mut first.qualifier, &mut second.qualifier);
            }
            assert!(!fixture.valid(&other_carrier));
        }
    }
}

/// The connector references of a variable-reference scope give its operands
/// also when its locator references name occurrence paths.
#[test]
fn the_carriers_of_a_variable_reference_scope_come_before_its_locator_paths() {
    for (class, paired) in [("283", "264"), ("347", "260")] {
        let base = variable_reference_scope(class, paired, true);
        let typed = base.decode().0.unwrap();
        let transforms = typed
            .operand_frames()
            .unwrap()
            .map(|frame| frame.transform.rows());
        for carriers in [[true, true], [true, false], [false, false]] {
            for earlier_joint in [false, true] {
                let mut fixture = variable_reference_scope(class, paired, true);
                if earlier_joint {
                    fixture.name_earlier_joint();
                }
                for ((index, transform), carrier) in
                    [10, 20].into_iter().zip(transforms).zip(carriers)
                {
                    if carrier {
                        append_carrier(&mut fixture, index, transform);
                    } else {
                        append_joint_origin(&mut fixture, index);
                    }
                }
                indexed_header(&mut fixture.bytes, *b"494", 201);
                let (decoded, losses) = fixture.decode();
                let decoded = decoded.unwrap();
                assert_ne!(decoded.form, typed.form);
                let Some(DesignAssemblyAlignmentForm::Qualified(operands)) = &decoded.form else {
                    panic!("qualified connectors: {losses:?}");
                };
                for ((operand, carrier), index) in operands.iter().zip(carriers).zip([10, 20]) {
                    match &operand.qualifier {
                        DesignAssemblyOperandQualifier::OccurrencePath { path } => {
                            assert!(carrier);
                            assert_eq!(path.link().locator_record_index, index);
                        }
                        DesignAssemblyOperandQualifier::JointOrigin {
                            scope_record_index, ..
                        } => {
                            assert!(!carrier);
                            assert_eq!(*scope_record_index, index);
                        }
                        DesignAssemblyOperandQualifier::AxialTarget { .. } => {
                            panic!("no axial target")
                        }
                    }
                }
                assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
                if earlier_joint {
                    assert_eq!(losses, [F3dLossCode::AssemblyMotionBindingAssumed.kind()]);
                } else {
                    assert!(losses.is_empty(), "{losses:?}");
                }
                assert!(fixture.valid(&decoded));
            }
        }
    }
}

/// The additional owners of a variable-reference scope can be its eight
/// placement owners, and the owners after its alignment owners.
#[test]
fn a_variable_reference_scope_can_name_its_placement_owners_as_additional_owners() {
    let placement = [100, 103, 106, 109, 112, 115, 118, 121];
    let mut swapped = placement;
    swapped.swap(0, 7);
    let mut with_limits = placement.to_vec();
    with_limits.extend([136, 139]);
    for (run, reads) in [
        (placement.to_vec(), true),
        (with_limits, true),
        (swapped.to_vec(), false),
    ] {
        let count = u32::try_from(run.len()).unwrap() + 4;
        let (mut bytes, mut scope, owners, mut types) =
            versioned_fixture(3, count, false, true, false, 8);
        extended_tails::add_owner_run(&mut bytes, &mut scope, &types, &run, false);
        add_tail_reference(&mut bytes, &mut scope, &mut types, false);
        let owners = (0..count)
            .map(|ordinal| {
                let owner = owners.iter().find(|owner| owner.local_ordinal() == ordinal);
                short_owner(
                    "289",
                    owner.unwrap_or(&owners[0]),
                    100 + 3 * ordinal,
                    ordinal,
                )
            })
            .collect();
        let mut fixture = Fixture {
            bytes,
            scope,
            owners,
            types,
        };
        fixture.set_classes("283", "264");
        let grammar = parse(&fixture.bytes, &fixture.scope, &fixture.types).unwrap();
        for frame in &grammar.frames {
            append_carrier(
                &mut fixture,
                frame.reference_record_index,
                frame.transform.rows(),
            );
        }
        indexed_header(&mut fixture.bytes, *b"494", 200);
        let (decoded, losses) = fixture.decode();
        let decoded = decoded.unwrap();
        assert!(is_qualified(&decoded));
        assert_eq!(decoded.offset(), [2.0, -3.0, 4.0]);
        if reads {
            assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
            assert!(losses.is_empty(), "{losses:?}");
            assert!(fixture.valid(&decoded));
        } else {
            assert_eq!(decoded.frame_sense, None);
            assert_eq!(losses, [F3dLossCode::AssemblyScopeGrammarUnread.kind()]);
        }
    }
}

/// An axial layout has two alignment owners. It does not place the four
/// alignment owners of the version-3 grammar.
#[test]
fn an_axial_span_keeps_its_additional_owners_after_its_alignment_owners() {
    // The angle, Z, X and Y owner references.
    for (references, run, reads) in [
        ([100, 109, 103, 106], [112, 115], true),
        ([112, 109, 115, 106], [100, 103], false),
    ] {
        let (mut bytes, mut scope, mut owners, mut types) =
            named_fixture(3, 8, false, true, false, 0, "Assembler");
        owners.truncate(6);
        for (ordinal, owner) in references.into_iter().enumerate() {
            crate::test_support::write_marked_reference(&mut bytes, 312 + 11 * ordinal, owner);
        }
        extended_tails::add_owner_run(&mut bytes, &mut scope, &types, &run, false);
        add_tail_reference(&mut bytes, &mut scope, &mut types, false);
        assert_eq!(scope.frame_length(), 705);
        let fixture = Fixture {
            bytes,
            scope,
            owners,
            types,
        };
        let (decoded, losses) = fixture.decode();
        assert_eq!(decoded.is_some(), reads);
        assert!(losses.is_empty());
    }
}

#[test]
fn the_joint_origin_targets_of_an_axial_span_hold_in_each_version() {
    let four = versioned_fixture(4, 26, false, true, true, 0);
    let mut three = named_fixture(3, 10, false, true, false, 0, "Assembler");
    add_tail_reference(&mut three.0, &mut three.1, &mut three.3, false);
    for ((bytes, scope, owners, types), span) in [(four, 772), (three, 705)] {
        let fixture = Fixture {
            bytes,
            scope,
            owners,
            types,
        };
        assert_eq!(fixture.scope.frame_length(), span);
        let (decoded, losses) = fixture.decode();
        let decoded = decoded.unwrap();
        assert!(losses.is_empty());
        let frames = decoded.operand_frames().unwrap();
        let mut scopes = vec![fixture.scope_with(decoded)];
        for frame in frames {
            let index = frame.reference_record_index;
            let mut origin = DesignParameterScope::empty(
                &format!("f3d:Design/BulkStream.dat:joint-origin#{index}"),
                DesignFeatureKind::JointOrigin,
                index,
            );
            origin.with_joint_origin_transform(frame.transform);
            scopes.push(origin);
        }
        super::super::super::axial_assembly::bind_axial_assembly_operand_targets(
            &fixture.bytes,
            &IndexedRecordOffsets::build(&fixture.bytes),
            &mut scopes,
        )
        .unwrap();
        let bound = scopes[0].assembly_alignment().unwrap();
        let Some(DesignAssemblyAlignmentForm::Qualified(operands)) = &bound.form else {
            panic!("axial targets of the {span}-byte scope");
        };
        assert!(operands.iter().all(|operand| matches!(
            operand.qualifier,
            DesignAssemblyOperandQualifier::AxialTarget { .. }
        )));
        assert!(fixture.valid(bound), "span {span}");
        let mut placing = bound.clone();
        placing.paths_place_occurrences = true;
        assert!(!fixture.valid(&placing));
    }
}

/// Append the class-451 locator, the class-412 path and the class-369 wrapper
/// of a class-388/266 scope.
fn append_class_388_path(bytes: &mut Vec<u8>, locator: u32) {
    use crate::layout::{
        assembly_legacy_class_369_path_wrapper_one as wrapper,
        assembly_legacy_class_412_path_425 as path, assembly_operand_path_locator as envelope,
    };
    let mark = crate::test_support::write_marked_reference;
    let mut start = bytes.len();
    indexed_header(bytes, *b"451", locator);
    bytes.resize(start + envelope::LEN, 0);
    mark(bytes, start + envelope::NONZERO_RECORD_REFERENCE, 10);
    for diagonal in 0..4 {
        let at = start + envelope::TRANSFORM + 40 * diagonal;
        bytes[at..at + 8].copy_from_slice(&1_f64.to_le_bytes());
    }
    mark(bytes, start + envelope::SCOPE_BACKLINK, 30);
    mark(bytes, start + envelope::WRAPPER_REFERENCE, locator + 2);
    bytes[start + envelope::CONSTANT_TWO] = 2;

    start = bytes.len();
    indexed_header(bytes, *b"412", locator + 1);
    bytes.resize(start + path::LEN, 0);
    bytes[start + path::PATH_MARKER] = path::PATH_MARKER_VALUE;
    bytes[start + path::IDENTITY_SEPARATOR] = 2;
    bytes[start + path::PATH_TAIL_COUNT] = 2;
    let guid = crate::bytes::lp_utf16_bytes(OTHER_GUID).unwrap();
    for at in [
        path::OCCURRENCE_GUID,
        path::FIRST_IDENTITY_GUID,
        path::SECOND_IDENTITY_GUID,
        path::THIRD_IDENTITY_GUID,
        path::FOURTH_IDENTITY_GUID,
    ] {
        bytes[start + at..start + at + guid.len()].copy_from_slice(&guid);
    }

    start = bytes.len();
    indexed_header(bytes, *b"369", locator + 2);
    bytes.resize(start + wrapper::LEN, 0);
    bytes[start + wrapper::WRAPPER_MARKER] = 1;
    bytes[start + wrapper::PATH_COUNT] = 1;
    mark(bytes, start + wrapper::PATH_REFERENCE, locator + 1);
}

/// The class-388/266 envelopes give the operands, and the scope keeps the
/// values of its fixed layout.
#[test]
fn a_class_388_266_scope_keeps_its_fixed_layout_and_names_the_loss() {
    use super::super::super::legacy_operand_paths::CLASS_388_OWNER_REFERENCE_ORDINALS;
    let (bytes, scope, owners, types) = versioned_fixture(3, 35, false, true, false, 4);
    assert_eq!(scope.frame_length(), 968);
    let owners = (0_u32..)
        .zip(CLASS_388_OWNER_REFERENCE_ORDINALS)
        .map(|(ordinal, position)| {
            let owner = owners.iter().find(|owner| owner.local_ordinal() == ordinal);
            let record_index = 100 + 3 * u32::try_from(position).unwrap();
            short_owner("282", owner.unwrap_or(&owners[0]), record_index, ordinal)
        })
        .collect();
    let mut fixture = Fixture {
        bytes,
        scope,
        owners,
        types,
    };
    fixture.set_classes("388", "266");
    let trailer = crate::layout::assembly_class_388_266_scope_968::REFERENCE_TRAILER;
    fixture.bytes[trailer..trailer + 4].fill(0xff);
    for locator in [40, 50] {
        append_class_388_path(&mut fixture.bytes, locator);
    }
    indexed_header(&mut fixture.bytes, *b"494", 200);
    assert!(parse(&fixture.bytes, &fixture.scope, &fixture.types).is_some());
    let (decoded, losses) = fixture.decode();
    let decoded = decoded.unwrap();
    let paths = decoded.operand_path_refs().unwrap();
    assert_eq!(
        paths.map(|path| (path.link().locator_record_index, path.class_tag().as_str())),
        [(40, "412"), (50, "412")]
    );
    assert_eq!(decoded.offset(), [2.0, -3.0, 4.0]);
    assert_eq!(decoded.frame_sense, None);
    assert!(!decoded.paths_place_occurrences);
    assert_eq!(losses, [F3dLossCode::AssemblyScopeGrammarUnread.kind()]);
}
