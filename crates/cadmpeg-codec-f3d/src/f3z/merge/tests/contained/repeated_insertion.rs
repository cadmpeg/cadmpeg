// SPDX-License-Identifier: Apache-2.0
//! An external occurrence that a contained path moves in its own design and
//! that a path of the placing design names itself.

use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;

use super::super::super::{
    place_contained_poses_in_members_cached, place_member_boundary_poses_cached, ContainedPass,
    InstanceScopes, PoseScope,
};
use super::{
    inline_local, local_carrier, occurrence, reference, retained, translation, PLACEMENT, ROLE,
    ROOT_COMPONENT,
};
use crate::loss::F3dLossCode;
use crate::test_support::path_carrier::element;
use crate::test_support::{local_reference, lp_utf16};
use crate::xref::XrefTable;
use cadmpeg_f3d_native::records::xref::{XrefContainedPose, XrefCurrentPose};

const NESTED_ROLE: &str = "ccccdddd-eeee-ffff-0000-111122223333";
const INSERTION: &str = "f3d:holder-0@xref:reference#0-occurrence-0";
const BODY: &str = "f3d:holder-0@Design/BulkStream.dat:design-component-occurrence#1918";
const PART: &str = "f3d:holder-0/xref/part@Design/BulkStream.dat:design-component-occurrence#496";

/// An inline-typed cross-document element, as the nested generation stores it.
fn inline_cross_document(target: u64, type_guid: &str, link_name: &str) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&target.to_le_bytes());
    cadmpeg_test_support::bytes::push_lp(&mut bytes, type_guid);
    bytes.push(1);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    lp_utf16(&mut bytes, "11111111-2222-3333-4444-555555555555");
    bytes.push(0);
    lp_utf16(&mut bytes, link_name);
    bytes.push(0);
    bytes
}

/// A nested-design component-path carrier: the root component of the design
/// that the referenced design places, this document's placement 8506 and that
/// nested occurrence's placement `contained` in the referenced design.
fn nested_carrier(entity_id: u64, contained: u64, transform: [[f64; 4]; 4]) -> Vec<u8> {
    let root = || inline_cross_document(152, ROOT_COMPONENT, NESTED_ROLE);
    let nested = || inline_cross_document(contained, PLACEMENT, ROLE);
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(b"284");
    bytes.extend_from_slice(&entity_id.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend(element(root(), 48));
    bytes.extend(element(inline_local(8506, PLACEMENT), 0));
    bytes.extend(element(nested(), 2));
    bytes.extend_from_slice(&[0, 0]);
    for value in transform.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend(inline_local(8506, PLACEMENT));
    bytes.extend(nested());
    bytes.extend(root());
    bytes.extend(local_reference(3));
    bytes
}

fn nested_retained(entity_id: u64, contained: u64, world: [[f64; 4]; 4]) -> XrefContainedPose {
    let bytes = nested_carrier(entity_id, contained, world);
    let pose = crate::xref::contained_component_path_pose(&bytes, None).unwrap();
    XrefContainedPose {
        carrier_record_index: pose.carrier_record_index,
        frame_bytes: bytes.into(),
        contained_record_index: pose.contained_record_index,
        owner_record_indices: pose.owner_record_indices,
        transform: pose.transform.map(|rows| rows.try_into().unwrap()),
    }
}

/// `pose` with this design's placement written with its type.
fn with_inline_placement(mut pose: XrefContainedPose) -> XrefContainedPose {
    let mut bytes = pose.frame_bytes.to_vec();
    let mut at = 24;
    for _ in 0..2 {
        cadmpeg_f3d_native::bytes::take_reference(&bytes, &mut at).unwrap();
        at += 4;
    }
    bytes.splice(at..at + 11, inline_local(8506, PLACEMENT));
    pose.frame_bytes = bytes.into();
    pose
}

/// A quarter turn about z, then a move in centimetres.
fn turned(x: f64, y: f64, z: f64) -> [[f64; 4]; 4] {
    [
        [0.0, -1.0, 0.0, x],
        [1.0, 0.0, 0.0, y],
        [0.0, 0.0, 1.0, z],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn millimetres(rows: [[f64; 4]; 4]) -> Transform {
    Transform::affine([0, 1, 2].map(|row| {
        let [a, b, c, d] = rows[row];
        [a, b, c, d * 10.0]
    }))
    .unwrap()
}

fn assert_same(left: Transform, right: Transform) {
    for (left, right) in left
        .rows()
        .iter()
        .flatten()
        .zip(right.rows().iter().flatten())
    {
        assert!((left - right).abs() < 1e-9, "{left} is not {right}");
    }
}

/// A holder design placed at x = 0 and x = 100 mm. It stores its insertion of
/// a nested design at `turned(1, 0, 0)`, and its component path puts the
/// nested part, which its own design stores at x = 7 mm, at `turned(3, 4, 5)`.
/// The placing design's paths put the holder's body at the holder's placement
/// and the insertion at `insertion` in the holder's frame. Returns for each
/// holder the local placements of the insertion and the part, and the losses.
fn placed(
    insertion: [[f64; 4]; 4],
) -> (Vec<[Transform; 2]>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    placed_below(insertion, None)
}

/// As [`placed`]. With `moved`, each holder's own current pose is that many
/// centimetres along y from its source placement, which the paths of the
/// placing design still state.
fn placed_below(
    insertion: [[f64; 4]; 4],
    moved: Option<f64>,
) -> (Vec<[Transform; 2]>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let (holders, losses) = placed_by(insertion, moved, true);
    let inside = holders
        .into_iter()
        .map(|[_, insertion, part]| [insertion, part])
        .collect();
    (inside, losses)
}

/// As [`placed_below`], with the local placement of each holder in front.
/// Without `body_path`, the path of the insertion is the only path of the
/// placing design.
fn placed_by(
    insertion: [[f64; 4]; 4],
    moved: Option<f64>,
    body_path: bool,
) -> (Vec<[Transform; 3]>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let definition = |id: &str| {
        ProductDefinition::new(ProductDefinitionId::mint(id).unwrap(), Storage::Embedded)
    };
    let mut root = definition("f3d:model:component#root");
    let mut holder = definition("f3d:holder-0@model:component#root");
    let body = definition("f3d:holder-0@model:component#body");
    let mut nested = definition("f3d:holder-0/xref/part@model:component#root");
    let part = definition("f3d:holder-0/xref/part@model:component#leaf");
    let mut inner = reference(vec![retained(4237, 496, &[], turned(3.0, 4.0, 5.0))]);
    inner.id = INSERTION.to_owned();
    inner.transform = Some(turned(1.0, 0.0, 0.0).try_into().unwrap());
    inner
        .placement_source
        .as_mut()
        .unwrap()
        .carrier_record_index = 4224;

    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut scopes = InstanceScopes::new();
    let mut members = Vec::new();
    let mut outer = Vec::new();
    for (instance, x) in [0.0, 100.0].into_iter().enumerate() {
        let scope = format!("f3d:holder-{instance}");
        let native = format!("f3d:xref:reference#0-occurrence-{instance}");
        let mut add = |id: String, native: &str, transform, prototype: &ProductDefinition| {
            let mut placed = occurrence(&id, Some(native), 0.0);
            placed.transform = Some(transform);
            placed.prototype = prototype.id.clone();
            ir.model.occurrences.push(placed);
            OccurrenceId::mint(id).unwrap()
        };
        let boundary = add(
            format!("f3d:model:occurrence#xref-0-{instance}"),
            &native,
            millimetres(translation(x / 10.0, moved.unwrap_or(0.0), 0.0)),
            &holder,
        );
        scopes.insert(boundary.clone(), scope.clone());
        root.occurrences.push(boundary.clone());
        holder.occurrences.push(add(
            format!("{scope}@model:occurrence#body"),
            BODY,
            Transform::identity(),
            &body,
        ));
        let inserted = add(
            format!("{scope}@model:occurrence#insertion"),
            INSERTION,
            millimetres(turned(1.0, 0.0, 0.0)),
            &nested,
        );
        scopes.insert(inserted.clone(), format!("{scope}/xref/part"));
        holder.occurrences.push(inserted);
        nested.occurrences.push(add(
            format!("{scope}/xref/part@model:occurrence#leaf"),
            PART,
            millimetres(translation(0.7, 0.0, 0.0)),
            &part,
        ));
        members.push((
            boundary,
            XrefTable {
                references: vec![inner.clone()],
                ..Default::default()
            },
        ));
        let mut world = insertion;
        world[0][3] += x / 10.0;
        let mut placing = reference(vec![
            with_inline_placement(retained(15728, 1918, &[], translation(x / 10.0, 0.0, 0.0))),
            nested_retained(15752, 4224, world),
        ]);
        if !body_path {
            placing.contained_poses.remove(0);
        }
        placing.id = native;
        if let Some(y) = moved {
            placing.transform = Some(translation(x / 10.0, 0.0, 0.0).try_into().unwrap());
            placing.current_pose = Some(XrefCurrentPose {
                carrier_record_index: 15700,
                frame_bytes: Vec::new().into(),
                transform: Some(translation(x / 10.0, y, 0.0).try_into().unwrap()),
                last_operation_record_index: None,
                superseded: false,
            });
        }
        outer.push(placing);
    }
    ir.model.product_definitions = vec![root, holder, body, nested, part];
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native.design_component_occurrences =
            vec![local_carrier(BODY, 1918), local_carrier(PART, 496)];
        native.xref_references = outer.iter().cloned().chain([inner]).collect();
    });

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut losses = Vec::new();
    let mut protected = std::collections::BTreeSet::new();
    let mut cached = None;
    let ordered = PoseScope {
        token: cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        pass: ContainedPass::Ordered,
        boundary: None,
        instance_scopes: &scopes,
    };
    place_member_boundary_poses_cached(
        &ctx,
        &mut ir,
        &members,
        &mut losses,
        &mut protected,
        ordered,
        &mut cached,
    )
    .unwrap();
    let table = XrefTable {
        references: outer,
        ..Default::default()
    };
    for pass in [ContainedPass::Ordered, ContainedPass::Nested] {
        place_contained_poses_in_members_cached(
            &ctx,
            &mut ir,
            &table,
            &mut losses,
            &mut protected,
            PoseScope { pass, ..ordered },
            &mut cached,
        )
        .unwrap();
    }
    let at = |id: String| {
        ir.model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id.as_str() == id)
            .unwrap()
            .transform
            .unwrap()
    };
    let locals = (0..2)
        .map(|instance| {
            [
                at(format!("f3d:model:occurrence#xref-0-{instance}")),
                at(format!("f3d:holder-{instance}@model:occurrence#insertion")),
                at(format!(
                    "f3d:holder-{instance}/xref/part@model:occurrence#leaf"
                )),
            ]
        })
        .collect();
    (locals, losses.into_iter().map(|loss| loss.code).collect())
}

/// Both designs' paths hold when the placing design repeats the insertion's
/// stored placement: the insertion stands there, and the part stands where
/// the holder's path puts it.
#[test]
fn a_path_that_repeats_the_stored_insertion_keeps_the_contained_part_at_its_pose() {
    let (holders, losses) = placed(turned(1.0, 0.0, 0.0));
    for [insertion, part] in holders {
        assert_same(insertion, millimetres(turned(1.0, 0.0, 0.0)));
        assert_same(
            insertion.compose(part).unwrap(),
            millimetres(turned(3.0, 4.0, 5.0)),
        );
    }
    assert!(!losses.contains(&F3dLossCode::XrefContainedPoseNative.kind()));
}

/// A path of the placing design that puts the insertion elsewhere moves the
/// insertion with its contents, and the part keeps its place inside.
#[test]
fn a_path_that_moves_the_insertion_carries_the_contained_part_along() {
    let (holders, _) = placed(turned(2.0, 0.0, 0.0));
    for [insertion, part] in holders {
        assert_same(insertion, millimetres(turned(2.0, 0.0, 0.0)));
        assert_same(part, millimetres(translation(0.7, 0.0, 0.0)));
    }
}

/// The parts that keep their stated pose are reported in one further note.
#[test]
fn the_parts_that_move_inside_a_repeated_insertion_are_reported() {
    let contained_notes = |insertion| {
        placed(insertion)
            .1
            .into_iter()
            .filter(|loss| *loss == F3dLossCode::XrefContainedPose.kind())
            .count()
    };
    assert_eq!(
        contained_notes(turned(1.0, 0.0, 0.0)),
        contained_notes(turned(2.0, 0.0, 0.0)) + 1
    );
}

/// The path of the insertion can be the only path of the placing design. It
/// then gives the pose of the holder, and the holder already stands where the
/// stored insertion puts it.
#[test]
fn a_lone_path_that_repeats_the_stored_insertion_leaves_the_holder_in_place() {
    let (holders, losses) = placed_by(turned(1.0, 0.0, 0.0), None, false);
    for ([holder, insertion, part], x) in holders.into_iter().zip([0.0, 10.0]) {
        assert_same(holder, millimetres(translation(x, 0.0, 0.0)));
        assert_same(insertion, millimetres(turned(1.0, 0.0, 0.0)));
        assert_same(
            insertion.compose(part).unwrap(),
            millimetres(turned(3.0, 4.0, 5.0)),
        );
    }
    assert!(!losses.contains(&F3dLossCode::XrefContainedPoseNative.kind()));
    assert!(!losses.contains(&F3dLossCode::XrefContainedPoseDisagrees.kind()));
}

/// A holder with its own current pose keeps its place. The path then gives the
/// world pose of the insertion alone, and the part keeps its place inside it.
#[test]
fn a_lone_path_leaves_a_holder_at_its_own_current_pose() {
    let (holders, _) = placed_by(turned(1.0, 0.0, 0.0), Some(6.0), false);
    for ([holder, insertion, part], x) in holders.into_iter().zip([0.0, 10.0]) {
        assert_same(holder, millimetres(translation(x, 6.0, 0.0)));
        assert_same(insertion, millimetres(turned(1.0, -6.0, 0.0)));
        assert_same(part, millimetres(translation(0.7, 0.0, 0.0)));
    }
}

/// A lone path that puts the insertion elsewhere moves the holder, and the
/// part keeps its place inside the insertion.
#[test]
fn a_lone_path_that_moves_the_insertion_moves_its_holder() {
    let (holders, _) = placed_by(turned(2.0, 0.0, 0.0), None, false);
    for ([holder, insertion, part], x) in holders.into_iter().zip([0.0, 10.0]) {
        assert_same(
            holder.compose(insertion).unwrap(),
            millimetres(turned(x + 2.0, 0.0, 0.0)),
        );
        assert_same(
            insertion.compose(part).unwrap(),
            millimetres(turned(3.0, 4.0, 5.0)),
        );
        assert_same(part, millimetres(translation(0.7, 0.0, 0.0)));
    }
}
