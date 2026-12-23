// SPDX-License-Identifier: Apache-2.0
//! Version-3 scopes whose span also selects a fixed scope layout.

use super::extended_tails::add_tail_reference;
use super::*;
use crate::loss::F3dLossCode;

struct Fixture {
    bytes: Vec<u8>,
    scope: DesignParameterScope,
    owners: Vec<DesignParameterOwner>,
    types: StreamTypes<'static>,
}

/// A scope with four reference-table entries, its four alignment owners at
/// local ordinals 0 through 3, and both operand paths when `paths` is set. The
/// expanded prologue spans 627 bytes; the tail with an added reference adds
/// ten bytes, and the compact prologue takes four away.
fn fixed_span(expanded: bool, added_reference: bool, paths: bool) -> Fixture {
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
        let mut losses = Vec::new();
        let alignment = crate::test_support::with_decode_context(|ctx| {
            super::super::super::assembly_alignment::assembly_alignment(
                ctx,
                &self.bytes,
                &IndexedRecordOffsets::build(&self.bytes),
                &self.scope,
                &self.owners,
                &self.types,
                &mut losses,
            )
        })
        .unwrap();
        (
            alignment,
            losses.into_iter().map(|loss| loss.code).collect(),
        )
    }

    fn valid(&self, alignment: &DesignAssemblyAlignment) -> bool {
        valid_alignment(&self.scope, alignment, &self.types, &self.owners)
    }

    fn project(
        &self,
        alignment: DesignAssemblyAlignment,
    ) -> crate::design::assembly::AssemblyJointProjection {
        let mut scope = self.scope.clone();
        if let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() {
            *slot = Some(alignment);
        }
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
    let mut fixture = fixed_span(true, false, true);
    let frames = fixture.decode().0.unwrap().operand_frames();
    fixture.types.insert(29, (OTHER_GUID, 4));
    let (decoded, losses) = fixture.decode();
    let decoded = decoded.unwrap();
    assert_eq!(decoded.frame_sense, None);
    assert_eq!(decoded.operand_frames(), frames);
    assert_eq!(losses, [F3dLossCode::AssemblyScopeGrammarUnread.kind()]);
}
