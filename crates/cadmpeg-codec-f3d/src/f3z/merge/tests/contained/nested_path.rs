// SPDX-License-Identifier: Apache-2.0
//! Component paths that name an occurrence two or more placements inside an
//! external occurrence.

use std::collections::{BTreeMap, BTreeSet};

use super::super::super::{
    implied::ImpliedPlacement, place_contained_poses_in_members_cached, ContainedPass,
    InstanceScopes, MemberPoseIndex, PoseScope,
};
use super::{
    inline_local, nested_retained, occurrence, placed_reference_edit, reference, repeat_occurrence,
    Parents, NESTED_ROLE, PLACEMENT, ROLE, ROOT_COMPONENT,
};
use crate::loss::F3dLossCode;
use crate::test_support::path_carrier::{carrier_record_closed_by, element};
use crate::test_support::{inline_typed_cross_document_reference, local_reference, translation};
use crate::xref::operation_pose::{LastOperations, PoseEntry, PoseHistory};
use crate::xref::{nested_contained_component_path_pose, XrefTable};
use crate::xref_compose::superseded::{state_last_operations, TimelineSteps};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::xref::{
    XrefContainedPose, XrefCurrentPose, XrefNestedContainedPose, XrefReference,
};

const CHAIN_ROLE: &str = "eeeeffff-0000-1111-2222-333344445555";

/// The path elements: the local placement of the external occurrence, its
/// contained placement, the placement below that one, and the root component.
fn elements(path: [u64; 2]) -> [Vec<u8>; 4] {
    [
        inline_local(8506, PLACEMENT),
        inline_typed_cross_document_reference(path[0], PLACEMENT, ROLE),
        inline_typed_cross_document_reference(path[1], PLACEMENT, NESTED_ROLE),
        inline_typed_cross_document_reference(152, ROOT_COMPONENT, NESTED_ROLE),
    ]
}

/// A carrier that stores the `elements` in the given order and closes with the
/// chain of the three placements, outermost first. The chain names the inner
/// placement by a link name of its own.
fn carrier(entity_id: u64, path: [u64; 2], order: [usize; 4], transform: [[f64; 4]; 4]) -> Vec<u8> {
    let elements = elements(path);
    let mut chain = 3_u32.to_le_bytes().to_vec();
    chain.extend(elements[..2].concat());
    chain.extend(inline_typed_cross_document_reference(
        path[1], PLACEMENT, CHAIN_ROLE,
    ));
    carrier_record_closed_by(
        b"284",
        entity_id,
        &order.map(|index| element(elements[index].clone(), 0)),
        Some(transform),
        &chain,
        &[elements[3].clone(), local_reference(3)],
    )
}

fn retained_path(bytes: Vec<u8>) -> XrefNestedContainedPose {
    let pose = nested_contained_component_path_pose(&bytes, None).unwrap();
    XrefNestedContainedPose {
        carrier_record_index: pose.carrier_record_index,
        frame_bytes: bytes.into(),
        path_record_indices: pose.path_record_indices,
        owner_record_indices: pose.owner_record_indices,
        transform: pose.transform.map(|rows| rows.try_into().unwrap()),
        superseded: false,
    }
}

fn with_nested_path(path: [u64; 2], world: [[f64; 4]; 4]) -> XrefReference {
    let mut reference = reference(Vec::new());
    reference.nested_contained_poses = vec![retained_path(carrier(12, path, [0, 1, 2, 3], world))];
    reference
}

/// Puts occurrence 497 below occurrence 496.
fn nest_497_in_496(_: &mut cadmpeg_ir::CadIr, parents: &mut Parents) {
    parents[6].1 = Some(parents[5].0.clone());
}

fn x_of(ir: &cadmpeg_ir::CadIr, position: usize) -> f64 {
    ir.model.occurrences[position]
        .transform
        .unwrap_or_default()
        .rows()[0][3]
}

#[test]
fn a_path_of_several_placements_names_them_in_chain_order() {
    let world = translation(1.0, 2.0, 3.0);
    for order in [[0, 1, 2, 3], [0, 1, 3, 2], [3, 2, 1, 0], [2, 3, 0, 1]] {
        let bytes = carrier(12, [496, 497], order, world);
        let pose = nested_contained_component_path_pose(&bytes, None).unwrap();
        assert_eq!(pose.carrier_record_index, 12, "{order:?}");
        assert_eq!(pose.role, ROLE, "{order:?}");
        assert_eq!(pose.placement_record_index, 8506, "{order:?}");
        assert_eq!(pose.path_record_indices, [496, 497], "{order:?}");
        assert!(pose.owner_record_indices.is_empty(), "{order:?}");
        assert_eq!(pose.transform, Some(world), "{order:?}");
        assert!(crate::xref::contained_component_path_pose(&bytes, None).is_none());
    }
}

#[test]
fn a_path_of_several_placements_must_fill_its_record() {
    let mut bytes = carrier(12, [496, 497], [0, 1, 2, 3], translation(1.0, 2.0, 3.0));
    for end in 0..bytes.len() {
        assert!(
            nested_contained_component_path_pose(&bytes[..end], None).is_none(),
            "{end}"
        );
    }
    bytes.push(0);
    assert!(nested_contained_component_path_pose(&bytes, None).is_none());
}

#[test]
fn a_path_of_several_placements_requires_a_chain_of_its_own_elements() {
    let world = translation(1.0, 2.0, 3.0);
    let inner = inline_typed_cross_document_reference(497, PLACEMENT, CHAIN_ROLE);
    let outer = inline_typed_cross_document_reference(496, PLACEMENT, ROLE);
    let mut other_document = inner.clone();
    let document = inner
        .windows(4)
        .position(|window| window == *b"1\x001\0")
        .unwrap();
    other_document[document] = b'9';
    for (element, other) in [
        (
            &inner,
            inline_typed_cross_document_reference(498, PLACEMENT, CHAIN_ROLE),
        ),
        (&inner, other_document),
        (
            &outer,
            inline_typed_cross_document_reference(496, PLACEMENT, CHAIN_ROLE),
        ),
    ] {
        let mut bytes = carrier(12, [496, 497], [0, 1, 2, 3], world);
        let in_chain = bytes
            .windows(element.len())
            .rposition(|window| window == element.as_slice())
            .unwrap();
        bytes[in_chain..in_chain + element.len()].copy_from_slice(&other);
        assert!(nested_contained_component_path_pose(&bytes, None).is_none());
    }
}

#[test]
fn a_retained_nested_path_matches_only_its_own_record() {
    let reference = with_nested_path([496, 497], translation(1.0, 2.0, 3.0));
    assert!(crate::xref::contained_poses_match(&reference));

    let mut moved = reference.clone();
    moved.nested_contained_poses[0].transform =
        Some(translation(1.0, 2.0, 4.0).try_into().unwrap());
    assert!(!crate::xref::contained_poses_match(&moved));

    let mut renamed = reference;
    renamed.nested_contained_poses[0].path_record_indices = vec![496, 498];
    assert!(!crate::xref::contained_poses_match(&renamed));
}

/// The insertion stands at x = 15 mm and the contained occurrence 30 mm further.
/// The path puts the occurrence below it at x = 90 mm; the placements above it
/// stay. The occurrence belongs to the referenced design or to a design that
/// the referenced design inserts.
#[test]
fn a_path_of_several_placements_places_only_its_last_occurrence() {
    for scope in ["f3d:role/occurrence-0", "f3d:role/occurrence-0/xref/inner"] {
        let (ir, losses, _) = placed_reference_edit(
            with_nested_path([496, 497], translation(9.0, 0.0, 0.0)),
            10.0,
            |ir, parents| {
                let id = format!("{scope}@model:occurrence#part-497");
                ir.model.occurrences[6].id =
                    cadmpeg_ir::ids::OccurrenceId::mint(id.as_str()).unwrap();
                parents[6] = (id, Some(parents[5].0.clone()));
            },
        );
        assert!((x_of(&ir, 3) - 10.0).abs() < 1e-9, "{scope}");
        assert!((x_of(&ir, 5) - 30.0).abs() < 1e-9, "{scope}");
        assert!((x_of(&ir, 6) - 45.0).abs() < 1e-9, "{scope}");
        assert_eq!(losses, [F3dLossCode::XrefContainedPose.kind()], "{scope}");
    }
}

#[test]
fn a_path_of_several_placements_that_reaches_no_occurrence_stays_native() {
    // Occurrence 497 stands beside 496, not below it.
    let (ir, losses, _) = placed_reference_edit(
        with_nested_path([496, 497], translation(9.0, 0.0, 0.0)),
        10.0,
        |_, _| {},
    );
    assert!((x_of(&ir, 6) + 30.0).abs() < 1e-9);
    assert_eq!(losses, [F3dLossCode::XrefContainedPoseNative.kind()]);
}

/// The insertion is stored at x = 15 mm with the contained occurrence 30 mm
/// further, and a nested-design carrier puts that occurrence at x = 90 mm. An
/// own present pose keeps the insertion, so the occurrence moves inside it; an
/// outdated one leaves the insertion to the carrier.
#[test]
fn an_own_present_pose_keeps_the_insertion_of_a_nested_design_carrier() {
    for (superseded, insertion, part) in [(false, 10.0, 75.0), (true, 55.0, 30.0)] {
        let mut reference = reference(vec![nested_retained(12, 496, translation(9.0, 0.0, 0.0))]);
        reference.current_pose = Some(XrefCurrentPose {
            carrier_record_index: 11,
            frame_bytes: Vec::new().into(),
            transform: Some(translation(1.5, 0.0, 0.0).try_into().unwrap()),
            last_operation_record_index: None,
            superseded,
        });
        let (ir, losses, _) = placed_reference_edit(reference, 10.0, |_, _| {});
        assert!((x_of(&ir, 3) - insertion).abs() < 1e-9, "{superseded}");
        assert!((x_of(&ir, 5) - part).abs() < 1e-9, "{superseded}");
        assert_eq!(losses, [F3dLossCode::XrefContainedPose.kind()]);
    }
}

/// Applies the nested contained poses of `carrier` to the occurrences that
/// `prepare` adds to, with the poses that `stated` gives as already placed.
/// Returns the document and the index of the pass.
fn placed_with_stated(
    carrier: XrefReference,
    stated: Option<(usize, Option<usize>)>,
    prepare: impl FnOnce(&mut cadmpeg_ir::CadIr, &mut super::Parents),
) -> (cadmpeg_ir::CadIr, MemberPoseIndex) {
    placed_with_index(carrier, |index| index.stated.extend(stated), prepare)
}

/// As [`placed_with_stated`], with the result of the earlier passes that
/// `earlier` states.
fn placed_with_index(
    carrier: XrefReference,
    earlier: impl FnOnce(&mut MemberPoseIndex),
    prepare: impl FnOnce(&mut cadmpeg_ir::CadIr, &mut super::Parents),
) -> (cadmpeg_ir::CadIr, MemberPoseIndex) {
    let table = XrefTable {
        references: vec![carrier],
        ..Default::default()
    };
    let (mut ir, _, _) = placed_reference_edit(reference(Vec::new()), 10.0, prepare);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let scopes = InstanceScopes::new();
    let mut index =
        MemberPoseIndex::build(&ctx, &ir, ir.native.own(token).unwrap(), &scopes).unwrap();
    earlier(&mut index);
    let mut cached = Some(index);
    place_contained_poses_in_members_cached(
        &ctx,
        &mut ir,
        &table,
        &mut Vec::new(),
        &mut BTreeSet::new(),
        PoseScope {
            token,
            pass: ContainedPass::Nested,
            boundary: None,
            instance_scopes: &scopes,
        },
        &mut cached,
    )
    .unwrap();
    (ir, cached.unwrap())
}

/// The path moves occurrence 497 from x = 15 mm to 90 mm. Below it stand 498
/// at x = 22 mm and, below that, 499 at x = 23 mm. An occurrence that a design
/// outside 497 poses keeps its place. One that no design poses, or that 497's
/// own design poses, moves along.
#[test]
fn a_path_of_several_placements_keeps_the_occurrences_that_an_outer_design_poses() {
    const INSERTION: usize = 3;
    const MOVED: usize = 6;
    const CHILD: usize = 7;
    const GRANDCHILD: usize = 8;
    for (stated, child, grandchild) in [
        (None, 7.0, 1.0),
        (Some((CHILD, None)), -68.0, 1.0),
        (Some((CHILD, Some(INSERTION))), -68.0, 1.0),
        (Some((CHILD, Some(MOVED))), 7.0, 1.0),
        (Some((GRANDCHILD, None)), 7.0, -74.0),
        (Some((GRANDCHILD, Some(CHILD))), 7.0, 1.0),
    ] {
        let (ir, index) = placed_with_stated(
            with_nested_path([496, 497], translation(9.0, 0.0, 0.0)),
            stated,
            |ir, parents| {
                parents[MOVED].1 = Some(parents[5].0.clone());
                for (record, x) in [(498, 7.0), (499, 1.0)] {
                    let id = format!("f3d:role/occurrence-0@model:occurrence#part-{record}");
                    ir.model.occurrences.push(occurrence(&id, None, x));
                    let parent = parents[parents.len() - 1].0.clone();
                    parents.push((id, Some(parent)));
                }
            },
        );
        for (position, expected) in [(MOVED, 45.0), (CHILD, child), (GRANDCHILD, grandchild)] {
            let found = x_of(&ir, position);
            assert!(
                (found - expected).abs() < 1e-9,
                "{stated:?}, {position}: {found}, {expected}"
            );
        }
        assert_eq!(index.stated.get(&MOVED), Some(&None));
    }
}

/// A nested-design carrier moves occurrence 496 inside the insertion, from
/// x = 45 mm to 90 mm. Occurrence 498 stands 7 mm further, below 496. It keeps
/// its place when a design outside 496 poses it and moves along otherwise.
#[test]
fn a_nested_design_carrier_keeps_the_occurrences_that_an_outer_design_poses() {
    const INSERTION: usize = 3;
    const MOVED: usize = 5;
    const CHILD: usize = 7;
    let mut carrier = reference(vec![nested_retained(12, 496, translation(9.0, 0.0, 0.0))]);
    carrier.current_pose = Some(XrefCurrentPose {
        transform: Some(translation(1.5, 0.0, 0.0).try_into().unwrap()),
        ..current_pose(None)
    });
    for (frame, child) in [
        (None, 7.0),
        (Some(None), -38.0),
        (Some(Some(INSERTION)), -38.0),
        (Some(Some(MOVED)), 7.0),
    ] {
        let stated = frame.map(|frame| (CHILD, frame));
        let (ir, _) = placed_with_stated(carrier.clone(), stated, |ir, parents| {
            let id = "f3d:role/occurrence-0@model:occurrence#part-498".to_owned();
            ir.model.occurrences.push(occurrence(&id, None, 7.0));
            let parent = parents[MOVED].0.clone();
            parents.push((id, Some(parent)));
        });
        for (position, expected) in [(MOVED, 75.0), (CHILD, child)] {
            let found = x_of(&ir, position);
            assert!(
                (found - expected).abs() < 1e-9,
                "{frame:?}, {position}: {found}, {expected}"
            );
        }
    }
}

/// Occurrence 497 is an external occurrence that the path of the occurrence
/// below it moved in its own design, from x = 60 mm to 15 mm. The path of the
/// placing design puts 497 back at 60 mm. The occurrence below it, at
/// x = 22 mm, keeps its place.
#[test]
fn a_path_that_puts_an_insertion_back_keeps_the_occurrence_that_moved_it() {
    const MOVED: usize = 6;
    const CHILD: usize = 7;
    let at = |x: f64| {
        cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap()
    };
    let (ir, index) = placed_with_index(
        with_nested_path([496, 497], translation(6.0, 0.0, 0.0)),
        |index| {
            index.implied.insert(
                MOVED,
                ImpliedPlacement {
                    local: at(-30.0),
                    stored: at(15.0),
                    targets: BTreeSet::from([CHILD]),
                },
            );
        },
        |ir, parents| {
            parents[MOVED].1 = Some(parents[5].0.clone());
            let id = "f3d:role/occurrence-0@model:occurrence#part-498".to_owned();
            ir.model.occurrences.push(occurrence(&id, None, 7.0));
            let parent = parents[MOVED].0.clone();
            parents.push((id, Some(parent)));
        },
    );
    for (position, expected) in [(MOVED, 15.0), (CHILD, -38.0)] {
        let found = x_of(&ir, position);
        assert!(
            (found - expected).abs() < 1e-9,
            "{position}: {found}, {expected}"
        );
    }
    assert!(index.implied[&MOVED].targets.contains(&CHILD));
}

fn current_pose(last_operation_record_index: Option<u64>) -> XrefCurrentPose {
    XrefCurrentPose {
        carrier_record_index: 11,
        frame_bytes: Vec::new().into(),
        transform: None,
        last_operation_record_index,
        superseded: false,
    }
}

/// The insertion moved last in operation 20. The path (carrier 21) goes through
/// 496, which only carrier 22 states after that operation.
#[test]
fn a_path_written_with_the_last_move_yields_when_its_first_placement_has_no_carrier() {
    let base = || {
        let mut reference = with_nested_path([496, 497], translation(9.0, 0.0, 0.0));
        reference.nested_contained_poses[0].carrier_record_index = 21;
        reference.current_pose = Some(current_pose(Some(20)));
        reference
    };
    let first = |contained_record_index: u64, carrier_record_index: u64| XrefContainedPose {
        carrier_record_index,
        frame_bytes: Vec::new().into(),
        contained_record_index,
        owner_record_indices: Vec::new(),
        transform: None,
    };
    let superseding = |reference: &XrefReference| {
        reference.superseding_operation(&reference.nested_contained_poses[0])
    };
    assert_eq!(superseding(&base()), Some(20));
    for (contained, carrier, expected) in
        [(496, 22, None), (496, 19, Some(20)), (497, 22, Some(20))]
    {
        let mut reference = base();
        reference.contained_poses = vec![first(contained, carrier)];
        assert_eq!(superseding(&reference), expected, "{contained}, {carrier}");
    }
    let mut older = base();
    older.nested_contained_poses[0].carrier_record_index = 19;
    assert_eq!(superseding(&older), None);
    let mut unmoved = base();
    unmoved.current_pose = None;
    assert_eq!(superseding(&unmoved), None);
}

/// The last operation of an insertion marks the paths that it supersedes. A
/// timeline step of the same design between the operation and the carrier shows
/// that the occurrence at the end of the path moved later, on its own.
#[test]
fn a_stated_last_operation_marks_the_paths_it_supersedes() {
    const STREAM: &str = "Fusion[Active]/Design1/BulkStream.dat";
    const OTHER: &str = "Fusion[Active]/Design2/BulkStream.dat";
    for (item, step, expected) in [
        (20, None, true),
        (30, None, false),
        (20, Some((STREAM, 25)), false),
        (20, Some((STREAM, 20)), true),
        (20, Some((STREAM, 31)), true),
        (20, Some((OTHER, 25)), true),
    ] {
        let mut reference = with_nested_path([496, 497], translation(9.0, 0.0, 0.0));
        reference.nested_contained_poses[0].carrier_record_index = 30;
        reference.placement_source.as_mut().unwrap().stream =
            cadmpeg_f3d_native::ids::native_scope(STREAM);
        reference.current_pose = Some(current_pose(None));
        let scopes = step
            .map(|(stream, index)| {
                let scope = cadmpeg_f3d_native::ids::native_scope(stream);
                DesignParameterScope::try_empty(
                    &format!("{scope}:design-parameter-scope#{index}"),
                    DesignFeatureKind::Extrude,
                    index,
                )
                .unwrap()
            })
            .into_iter()
            .collect::<Vec<_>>();
        let mut operations = LastOperations::default();
        operations.add(
            cadmpeg_f3d_native::ids::native_scope(STREAM),
            &PoseHistory {
                path_record_indices: vec![8506],
                path_numbers: Vec::new(),
                cursor: Some(0),
                entries: vec![PoseEntry::of_operation(item, translation(0.0, 0.0, 0.0))],
            },
            &BTreeMap::new(),
        );
        let mut references = [reference];
        state_last_operations(
            &mut references,
            &operations,
            &TimelineSteps::new(&[], &scopes),
        );
        let [reference] = &references;
        let current = reference.current_pose.as_ref().unwrap();
        assert_eq!(current.last_operation_record_index, Some(item));
        assert_eq!(
            reference.nested_contained_poses[0].superseded, expected,
            "{item}, {step:?}"
        );
    }
}

/// A decode without the design history reads few scopes. The timeline of the
/// stream names the step.
#[test]
fn a_timeline_item_without_a_scope_is_a_step() {
    const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
    for (item, expected) in [(20, true), (25, false), (30, true)] {
        let mut reference = with_nested_path([496, 497], translation(9.0, 0.0, 0.0));
        reference.nested_contained_poses[0].carrier_record_index = 30;
        STREAM.clone_into(&mut reference.placement_source.as_mut().unwrap().stream);
        reference.current_pose = Some(current_pose(None));
        let mut operations = LastOperations::default();
        operations.add(
            STREAM.to_owned(),
            &PoseHistory {
                path_record_indices: vec![8506],
                path_numbers: Vec::new(),
                cursor: Some(0),
                entries: vec![PoseEntry::of_operation(20, translation(0.0, 0.0, 0.0))],
            },
            &BTreeMap::new(),
        );
        let timeline = crate::design::test_support::timeline_of(&[item]);
        let mut references = [reference];
        state_last_operations(
            &mut references,
            &operations,
            &TimelineSteps::new(&[timeline], &[]),
        );
        assert_eq!(
            references[0].nested_contained_poses[0].superseded, expected,
            "{item}"
        );
    }
}

#[test]
fn a_superseded_mark_needs_a_last_operation_that_allows_it() {
    for (operation, admitted) in [(None, false), (Some(11), true), (Some(12), false)] {
        let mut reference = with_nested_path([496, 497], translation(9.0, 0.0, 0.0));
        reference.current_pose = Some(current_pose(operation));
        assert!(crate::xref::contained_poses_match(&reference));
        reference.nested_contained_poses[0].superseded = true;
        assert_eq!(
            crate::xref::contained_poses_match(&reference),
            admitted,
            "{operation:?}"
        );
    }
}

/// The path states occurrence 497 at x = 90 mm; it stands at 15 mm.
#[test]
fn a_superseded_path_stays_native() {
    for (superseded, x) in [(false, 90.0), (true, 15.0)] {
        let mut reference = with_nested_path([496, 497], translation(9.0, 0.0, 0.0));
        reference.nested_contained_poses[0].superseded = superseded;
        let (ir, losses, _) = placed_reference_edit(reference, 10.0, |_, parents| {
            parents[6].1 = Some(parents[5].0.clone());
        });
        let world: f64 = [2, 3, 5, 6]
            .iter()
            .map(|&position| x_of(&ir, position))
            .sum();
        assert!((world - x).abs() < 1e-9, "{superseded}: {world}");
        let code = if superseded {
            F3dLossCode::XrefContainedPoseNative
        } else {
            F3dLossCode::XrefContainedPose
        };
        assert_eq!(losses, [code.kind()], "{superseded}");
    }
}

/// Two occurrences with record 497 stand below 496, or the path starts at an
/// insertion that the document instantiates twice.
#[test]
fn a_path_of_several_placements_that_reaches_two_occurrences_stays_native() {
    for (source, id) in [
        (6, "f3d:role/occurrence-0@model:occurrence#part-497-again"),
        (3, "f3d:model:occurrence#repeated-insertion"),
    ] {
        let (ir, losses, _) = placed_reference_edit(
            with_nested_path([496, 497], translation(9.0, 0.0, 0.0)),
            10.0,
            |ir, parents| {
                nest_497_in_496(ir, parents);
                repeat_occurrence(ir, parents, source, id);
            },
        );
        assert!((x_of(&ir, 6) + 30.0).abs() < 1e-9, "{id}");
        assert_eq!(
            losses,
            [F3dLossCode::XrefContainedPoseNative.kind()],
            "{id}"
        );
    }
}

#[test]
fn a_path_of_several_placements_with_a_local_owner_stays_native() {
    let elements = elements([496, 497]);
    let mut chain = 4_u32.to_le_bytes().to_vec();
    chain.extend(local_reference(9222));
    chain.extend(elements[..3].concat());
    let mut path = elements.map(|reference| element(reference, 0)).to_vec();
    path.push(element(local_reference(9222), 0));
    let pose = retained_path(carrier_record_closed_by(
        b"284",
        12,
        &path,
        Some(translation(9.0, 0.0, 0.0)),
        &chain,
        &[
            inline_typed_cross_document_reference(152, ROOT_COMPONENT, NESTED_ROLE),
            local_reference(3),
        ],
    ));
    assert_eq!(pose.owner_record_indices, [9222]);
    assert_eq!(pose.path_record_indices, [496, 497]);
    let mut reference = reference(Vec::new());
    reference.nested_contained_poses = vec![pose];
    assert!(crate::xref::contained_poses_match(&reference));
    let (ir, losses, _) = placed_reference_edit(reference, 10.0, nest_497_in_496);
    assert!((x_of(&ir, 6) + 30.0).abs() < 1e-9);
    assert_eq!(losses, [F3dLossCode::XrefContainedPoseNative.kind()]);
}

/// A nested-design carrier puts occurrence 496 at x = 90 mm and so moves the
/// insertion, which has no own pose. The path puts occurrence 497 below it at
/// x = 100 mm, whatever the insertion does.
#[test]
fn a_path_of_several_placements_states_the_world_pose_below_a_moved_insertion() {
    let mut reference = with_nested_path([496, 497], translation(10.0, 0.0, 0.0));
    reference.contained_poses = vec![nested_retained(13, 496, translation(9.0, 0.0, 0.0))];
    let (ir, losses, _) = placed_reference_edit(reference, 10.0, nest_497_in_496);
    assert!((x_of(&ir, 3) - 55.0).abs() < 1e-9);
    assert!((x_of(&ir, 5) - 30.0).abs() < 1e-9);
    assert!((x_of(&ir, 6) - 10.0).abs() < 1e-9);
    assert_eq!(losses, [F3dLossCode::XrefContainedPose.kind()]);
}

/// Carrier 12 applies. The record order alone does not show that its pose is
/// the present one when the last operation has a higher index, or when a
/// timeline step after the operation admits the pose.
#[test]
fn a_path_whose_record_order_leaves_its_age_open_is_reported() {
    for (operation, assumed) in [(None, false), (Some(11), true), (Some(20), true)] {
        let mut reference = with_nested_path([496, 497], translation(9.0, 0.0, 0.0));
        reference.current_pose = Some(current_pose(operation));
        let (ir, losses, _) = placed_reference_edit(reference, 10.0, |_, parents| {
            parents[6].1 = Some(parents[5].0.clone());
        });
        assert!((x_of(&ir, 6) - 45.0).abs() < 1e-9, "{operation:?}");
        let mut expected = vec![F3dLossCode::XrefContainedPose.kind()];
        if assumed {
            expected.push(F3dLossCode::XrefContainedPose.kind());
        }
        assert_eq!(losses, expected, "{operation:?}");
    }
}
