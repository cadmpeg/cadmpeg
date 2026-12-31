// SPDX-License-Identifier: Apache-2.0
//! External occurrences placed by their contained occurrences' component paths.

use crate::test_support::path_carrier::{
    carrier_record, carrier_record_closed_by, element, single_closing_reference,
};
use crate::test_support::translation;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;

use crate::loss::F3dLossCode;
use crate::test_support::{
    inline_typed_cross_document_reference, local_reference, typed_cross_document_reference,
};
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use cadmpeg_f3d_native::records::xref::{
    XrefContainedPose, XrefOwnedPose, XrefPlacementSource, XrefReference,
};

mod member_nested;
mod nested_path;
mod owner_chain;
mod repeated_insertion;

const ROLE: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
const NESTED_ROLE: &str = "ccccdddd-eeee-ffff-0000-111122223333";
const ROOT_COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const PLACEMENT: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";

fn owner_elements(owners: &[u64]) -> impl Iterator<Item = Vec<u8>> + '_ {
    std::iter::once(8506)
        .chain(owners.iter().copied())
        .zip(0..)
        .map(|(target, discriminator)| element(local_reference(target), discriminator))
}

fn carrier(
    entity_id: u64,
    first_type: &str,
    second_role: &str,
    contained: u64,
    owners: &[u64],
    transform: [[f64; 4]; 4],
) -> Vec<u8> {
    let mut elements = vec![
        element(typed_cross_document_reference(250, first_type, ROLE), 20),
        element(
            typed_cross_document_reference(contained, PLACEMENT, second_role),
            4,
        ),
    ];
    elements.extend(owner_elements(owners));
    carrier_record(
        b"257",
        entity_id,
        &elements,
        Some(transform),
        &single_closing_reference(8506, true),
    )
}

fn owned_carrier(entity_id: u64, owners: &[u64], transform: [[f64; 4]; 4]) -> Vec<u8> {
    let locals = std::iter::once(8506)
        .chain(owners.iter().copied())
        .collect::<Vec<_>>();
    owned_path_carrier(entity_id, &locals, &[8506], transform)
}

fn owned_path_carrier(
    entity_id: u64,
    locals: &[u64],
    closing: &[u64],
    transform: [[f64; 4]; 4],
) -> Vec<u8> {
    let mut elements = vec![element(
        typed_cross_document_reference(250, ROOT_COMPONENT, ROLE),
        20,
    )];
    elements.extend(
        locals
            .iter()
            .zip(0..)
            .map(|(&target, discriminator)| element(local_reference(target), discriminator)),
    );
    let mut chain = u32::try_from(closing.len()).unwrap().to_le_bytes().to_vec();
    for &target in closing {
        chain.extend(local_reference(target));
    }
    chain.push(2);
    chain.extend_from_slice(&1_u32.to_le_bytes());
    chain.extend_from_slice(&42_u32.to_le_bytes());
    chain.extend(local_reference(8));
    carrier_record(b"257", entity_id, &elements, Some(transform), &chain)
}

fn owned(entity_id: u64, owners: &[u64], world: [[f64; 4]; 4]) -> XrefOwnedPose {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let bytes = owned_carrier(entity_id, owners, world);
    let pose = crate::xref::owned_component_path_pose(&bytes, magic).unwrap();
    XrefOwnedPose {
        carrier_record_index: pose.carrier_record_index,
        frame_bytes: bytes.into(),
        owner_record_indices: pose.owner_record_indices,
        transform: pose.transform.map(|rows| rows.try_into().unwrap()),
        superseded: false,
    }
}

fn typed_owned(entity_id: u64, owners: &[u64], world: [[f64; 4]; 4]) -> XrefOwnedPose {
    let mut pose = owned(entity_id, owners, world);
    let mut bytes = pose.frame_bytes.to_vec();
    let mut at = 24;
    cadmpeg_f3d_native::bytes::take_reference(&bytes, &mut at).unwrap();
    at += 4;
    for target in std::iter::once(8506).chain(owners.iter().copied()) {
        bytes.splice(at..at + 11, inline_local(target, PLACEMENT));
        at += 55;
    }
    pose.frame_bytes = bytes.into();
    pose
}

fn reference(contained_poses: Vec<XrefContainedPose>) -> XrefReference {
    with_owned(contained_poses, Vec::new())
}

fn with_owned(
    contained_poses: Vec<XrefContainedPose>,
    owned_poses: Vec<XrefOwnedPose>,
) -> XrefReference {
    XrefReference {
        current_pose: None,
        operation_pose: None,
        contained_poses,
        owned_poses,
        nested_contained_poses: Vec::new(),
        hidden_contained: Vec::new(),
        id: "f3d:xref:reference#0-occurrence-0".to_owned(),
        ordinal: 0,
        occurrence_ordinal: 0,
        placement_source: Some(XrefPlacementSource {
            frame_bytes: Vec::new().into(),
            occurrence_guid: None,
            stream: "Design".to_owned(),
            carrier_record_index: 8506,
            owner: None,
        }),
        from: "root.f3d".to_owned().try_into().unwrap(),
        relative_path: "part.f3d".to_owned().try_into().unwrap(),
        neutron_role: ROLE.to_owned().try_into().unwrap(),
        neutron_data: String::new(),
        transform: None,
    }
}

fn retained(
    entity_id: u64,
    contained: u64,
    owners: &[u64],
    world: [[f64; 4]; 4],
) -> XrefContainedPose {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let bytes = carrier(entity_id, ROOT_COMPONENT, ROLE, contained, owners, world);
    let pose = crate::xref::contained_component_path_pose(&bytes, magic).unwrap();
    XrefContainedPose {
        carrier_record_index: pose.carrier_record_index,
        frame_bytes: bytes.into(),
        contained_record_index: pose.contained_record_index,
        owner_record_indices: pose.owner_record_indices,
        transform: pose.transform.map(|rows| rows.try_into().unwrap()),
    }
}

type Parents = Vec<(String, Option<String>)>;

fn occurrence(id: &str, native_ref: Option<&str>, x: f64) -> Occurrence {
    let mut occurrence = Occurrence::new(
        OccurrenceId::mint(id).unwrap(),
        cadmpeg_ir::ids::ProductDefinitionId::mint(format!("{id}/definition")).unwrap(),
        Transform::affine([
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]),
    );
    occurrence.native_ref = native_ref.and_then(cadmpeg_ir::native::native_record_id);
    occurrence
}

fn own(model: &mut cadmpeg_ir::document::Model, parents: &Parents) {
    for occurrence in &model.occurrences {
        model.product_definitions.push(ProductDefinition::new(
            occurrence.prototype.clone(),
            Storage::Embedded,
        ));
    }
    for (id, parent) in parents {
        let parent = parent
            .as_deref()
            .map(|parent| OccurrenceId::mint(parent).unwrap());
        crate::tree::place_under(
            model,
            parent.as_ref(),
            OccurrenceId::mint(id.as_str()).unwrap(),
        );
    }
}

fn parented(rows: &[(&str, Option<&str>)]) -> Parents {
    rows.iter()
        .map(|(id, parent)| ((*id).to_owned(), parent.map(str::to_owned)))
        .collect()
}

fn local_carrier(id: &str, record_index: u32) -> DesignComponentOccurrence {
    DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: id.to_owned(),
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "290".to_owned(),
        )
        .unwrap(),
        record_index,
        byte_offset: u64::from(record_index),
        component_record_index: 1,
        component_guid: "2ad641b3-9ea3-4e5f-a4da-926c3faeccae"
            .to_owned()
            .try_into()
            .unwrap(),
        occurrence_guid: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
            format!("00000000-0000-4000-8000-{record_index:012}"),
        )
        .unwrap()
        .into(),
        placement: DesignComponentOccurrencePlacement::Base,
        owner_entity: 1,
    })
    .unwrap()
}

fn place(poses: Vec<XrefContainedPose>) -> (Transform, Vec<cadmpeg_ir::report::loss::LossKind>) {
    place_reference(reference(poses))
}

fn place_reference(
    reference: XrefReference,
) -> (Transform, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let (transform, losses, _) = place_reference_stored_at(reference, 10.0);
    (transform, losses)
}

fn place_reference_stored_at(
    reference: XrefReference,
    stored_x: f64,
) -> (Transform, Vec<cadmpeg_ir::report::loss::LossKind>, usize) {
    let (ir, losses, count) = placed_reference(reference, stored_x);
    (ir.model.occurrences[3].transform.unwrap(), losses, count)
}

fn placed_reference(
    reference: XrefReference,
    stored_x: f64,
) -> (
    cadmpeg_ir::CadIr,
    Vec<cadmpeg_ir::report::loss::LossKind>,
    usize,
) {
    placed_reference_edit(reference, stored_x, |_, _| {})
}

fn placed_reference_edit(
    reference: XrefReference,
    stored_x: f64,
    prepare: impl FnOnce(&mut cadmpeg_ir::CadIr, &mut Parents),
) -> (
    cadmpeg_ir::CadIr,
    Vec<cadmpeg_ir::report::loss::LossKind>,
    usize,
) {
    const OWNER: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#9222";
    const OUTER: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#9300";
    const PART: &str = "f3d:role/occurrence-0@Design/BulkStream.dat:design-component-occurrence#";
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.occurrences = vec![
        occurrence("f3d:model:occurrence#root", None, 0.0),
        occurrence("f3d:model:occurrence#outer", Some(OUTER), 0.0),
        occurrence("f3d:model:occurrence#owner", Some(OWNER), 5.0),
        occurrence(
            "f3d:model:occurrence#owner:xref-0-0",
            Some("f3d:xref:reference#0-occurrence-0"),
            stored_x,
        ),
        occurrence(
            "f3d:role/occurrence-0@model:occurrence#member-root",
            None,
            0.0,
        ),
        occurrence(
            "f3d:role/occurrence-0@model:occurrence#part-496",
            Some(&format!("{PART}496")),
            30.0,
        ),
        occurrence(
            "f3d:role/occurrence-0@model:occurrence#part-497",
            Some(&format!("{PART}497")),
            -30.0,
        ),
    ];
    let mut parents = parented(&[
        ("f3d:model:occurrence#root", None),
        (
            "f3d:model:occurrence#outer",
            Some("f3d:model:occurrence#root"),
        ),
        (
            "f3d:model:occurrence#owner",
            Some("f3d:model:occurrence#outer"),
        ),
        (
            "f3d:model:occurrence#owner:xref-0-0",
            Some("f3d:model:occurrence#owner"),
        ),
        (
            "f3d:role/occurrence-0@model:occurrence#member-root",
            Some("f3d:model:occurrence#owner:xref-0-0"),
        ),
        (
            "f3d:role/occurrence-0@model:occurrence#part-496",
            Some("f3d:role/occurrence-0@model:occurrence#member-root"),
        ),
        (
            "f3d:role/occurrence-0@model:occurrence#part-497",
            Some("f3d:role/occurrence-0@model:occurrence#member-root"),
        ),
    ]);
    prepare(&mut ir, &mut parents);
    own(&mut ir.model, &parents);
    let first_native = ir.model.occurrences[5].native_ref.clone().unwrap();
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native.design_component_occurrences = vec![
            local_carrier(OWNER, 9222),
            local_carrier(OUTER, 9300),
            local_carrier(first_native.as_str(), 496),
            local_carrier(&format!("{PART}497"), 497),
        ];
        native.xref_references = vec![reference.clone()];
    });
    let table = crate::xref::XrefTable {
        references: vec![reference],
        ..Default::default()
    };
    let mut losses = Vec::new();
    let left_identity = place_contained_poses(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut ir,
        &table,
        &mut losses,
    )
    .unwrap();
    (
        ir,
        losses.into_iter().map(|loss| loss.code).collect(),
        left_identity,
    )
}

fn place_contained_poses_in_members(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    table: &crate::xref::XrefTable,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    protected: &mut std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    scope: super::super::PoseScope<'_>,
) -> Result<usize, cadmpeg_core::CodecError> {
    let mut cached = None;
    super::super::place_contained_poses_in_members_cached(
        ctx,
        ir,
        table,
        losses,
        protected,
        scope,
        &mut cached,
    )
}

pub(super) fn place_contained_poses_with_protected(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    table: &crate::xref::XrefTable,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    protected: &mut std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    pass: super::super::ContainedPass,
    boundary: Option<&cadmpeg_ir::ids::OccurrenceId>,
) -> Result<usize, cadmpeg_core::CodecError> {
    place_contained_poses_in_members(
        ctx,
        ir,
        table,
        losses,
        protected,
        super::super::PoseScope {
            token: cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            pass,
            boundary,
            instance_scopes: &super::super::InstanceScopes::new(),
        },
    )
}

fn place_contained_poses(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    table: &crate::xref::XrefTable,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<usize, cadmpeg_core::CodecError> {
    let mut protected = std::collections::BTreeSet::new();
    let ordered = place_contained_poses_with_protected(
        ctx,
        ir,
        table,
        losses,
        &mut protected,
        super::super::ContainedPass::Ordered,
        None,
    )?;
    let nested = place_contained_poses_with_protected(
        ctx,
        ir,
        table,
        losses,
        &mut protected,
        super::super::ContainedPass::Nested,
        None,
    )?;
    Ok(ordered + nested)
}

#[test]
fn an_external_occurrence_takes_the_pose_its_contained_occurrences_give() {
    let poses = || {
        vec![
            retained(11, 496, &[9222], translation(23.0, 4.0, 0.0)),
            retained(12, 497, &[9222], translation(17.0, 4.0, 0.0)),
        ]
    };
    let (transform, losses) = place(poses());
    let rows = transform.rows();
    assert!(
        (rows[0][3] - 195.0).abs() < 1e-9 && (rows[1][3] - 40.0).abs() < 1e-9,
        "{rows:?}"
    );
    assert_eq!(losses, [F3dLossCode::XrefContainedPose.kind()]);

    for x in [23.0, 25.0] {
        let mut shorter = poses();
        shorter.push(retained(13, 496, &[], translation(x, 4.0, 0.0)));
        let (transform, losses) = place(shorter);
        assert!(
            (transform.rows()[0][3] - 195.0).abs() < 1e-9,
            "{:?}",
            transform.rows()
        );
        assert_eq!(losses, [F3dLossCode::XrefContainedPose.kind()]);
    }

    let mut disagreeing = poses();
    disagreeing[1] = retained(12, 497, &[9222], translation(18.0, 4.0, 0.0));
    let (transform, losses) = place(disagreeing);
    assert!((transform.rows()[0][3] - 10.0).abs() < 1e-9);
    assert_eq!(losses, [F3dLossCode::XrefContainedPoseDisagrees.kind()]);

    let (transform, losses) = place(vec![retained(
        11,
        496,
        &[1234],
        translation(23.0, 4.0, 0.0),
    )]);
    assert!((transform.rows()[0][3] - 10.0).abs() < 1e-9);
    assert_eq!(losses, [F3dLossCode::XrefContainedPoseNative.kind()]);
}

#[test]
fn an_owned_external_occurrence_takes_its_own_pose_unless_a_contained_pose_places_it() {
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    let bytes = owned_carrier(11, &[9222], translation(20.0, 4.0, 0.0));
    let pose = crate::xref::owned_component_path_pose(&bytes, magic).unwrap();
    assert_eq!(
        (
            pose.placement_record_index,
            pose.owner_record_indices.as_slice(),
            pose.role.as_str()
        ),
        (8506, &[9222][..], ROLE)
    );
    assert!(crate::xref::owned_component_path_pose(
        &owned_carrier(11, &[], translation(20.0, 4.0, 0.0)),
        magic
    )
    .is_none());
    assert!(crate::xref::contained_component_path_pose(&bytes, magic).is_none());
    let reference = with_owned(
        Vec::new(),
        vec![owned(11, &[9222], translation(20.0, 4.0, 0.0))],
    );
    assert!(crate::xref::owned_poses_match(&reference));
    let mut moved = reference.clone();
    moved.owned_poses[0].transform = Some(translation(21.0, 4.0, 0.0).try_into().unwrap());
    assert!(!crate::xref::owned_poses_match(&moved));

    let (transform, losses) = place_reference(reference);
    assert!(
        (transform.rows()[0][3] - 195.0).abs() < 1e-9,
        "{:?}",
        transform.rows()
    );
    assert_eq!(losses, [F3dLossCode::XrefOwnedPose.kind()]);

    let (transform, losses) = place_reference(with_owned(
        Vec::new(),
        vec![
            owned(11, &[9222], translation(20.0, 4.0, 0.0)),
            owned(12, &[9222], translation(21.0, 4.0, 0.0)),
        ],
    ));
    assert!(
        (transform.rows()[0][3] - 10.0).abs() < 1e-9,
        "{:?}",
        transform.rows()
    );
    assert_eq!(losses, [F3dLossCode::XrefOwnedPoseDisagrees.kind()]);

    let (transform, losses) = place_reference(with_owned(
        Vec::new(),
        vec![
            owned(12, &[9222], translation(21.0, 4.0, 0.0)),
            owned(11, &[9222, 9300], translation(20.0, 4.0, 0.0)),
        ],
    ));
    assert!(
        (transform.rows()[0][3] - 195.0).abs() < 1e-9,
        "{:?}",
        transform.rows()
    );
    assert_eq!(losses, [F3dLossCode::XrefOwnedPose.kind()]);

    let mut scaled = translation(20.0, 4.0, 0.0);
    scaled[0][0] = 2.0;
    assert!(
        crate::xref::owned_component_path_pose(&owned_carrier(13, &[9222], scaled), magic)
            .is_none()
    );

    let (transform, losses) = place_reference(with_owned(
        vec![retained(12, 496, &[9222], translation(33.0, 4.0, 0.0))],
        vec![owned(11, &[9222], translation(20.0, 4.0, 0.0))],
    ));
    assert!(
        (transform.rows()[0][3] - 295.0).abs() < 1e-9,
        "{:?}",
        transform.rows()
    );
    assert_eq!(
        losses,
        [
            F3dLossCode::XrefContainedPose.kind(),
            F3dLossCode::XrefOwnedPoseNative.kind()
        ]
    );
}

fn inline_local(target: u64, type_guid: &str) -> Vec<u8> {
    use cadmpeg_test_support::bytes::push_lp;
    let mut bytes = vec![1];
    bytes.extend_from_slice(&target.to_le_bytes());
    push_lp(&mut bytes, type_guid);
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// The path elements of a nested-design carrier: the root component of the
/// design that the referenced design places, this document's placement 8506,
/// and the placement `contained` in the referenced design.
fn nested_elements(contained: u64) -> [Vec<u8>; 3] {
    [
        element(
            inline_typed_cross_document_reference(152, ROOT_COMPONENT, NESTED_ROLE),
            48,
        ),
        element(inline_local(8506, PLACEMENT), 0),
        element(
            inline_typed_cross_document_reference(contained, PLACEMENT, ROLE),
            2,
        ),
    ]
}

/// A nested-design carrier that stores its [`nested_elements`] in `order`.
fn nested_carrier(
    entity_id: u64,
    order: [usize; 3],
    contained: u64,
    world: [[f64; 4]; 4],
) -> Vec<u8> {
    let elements = nested_elements(contained);
    let mut chain = 2_u32.to_le_bytes().to_vec();
    chain.extend(inline_local(8506, PLACEMENT));
    chain.extend(inline_typed_cross_document_reference(
        contained, PLACEMENT, ROLE,
    ));
    carrier_record_closed_by(
        b"284",
        entity_id,
        &order.map(|index| elements[index].clone()),
        Some(world),
        &chain,
        &[
            inline_typed_cross_document_reference(152, ROOT_COMPONENT, NESTED_ROLE),
            local_reference(3),
        ],
    )
}

fn nested_retained(entity_id: u64, contained: u64, world: [[f64; 4]; 4]) -> XrefContainedPose {
    nested_pose(nested_carrier(entity_id, [0, 1, 2], contained, world))
}

fn nested_pose(bytes: Vec<u8>) -> XrefContainedPose {
    let pose = crate::xref::contained_component_path_pose(&bytes, None).unwrap();
    XrefContainedPose {
        carrier_record_index: pose.carrier_record_index,
        frame_bytes: bytes.into(),
        contained_record_index: pose.contained_record_index,
        owner_record_indices: pose.owner_record_indices,
        transform: pose.transform.map(|rows| rows.try_into().unwrap()),
    }
}

/// A nested-design carrier that lists a local owner states a saved state: it
/// moves nothing, and it is reported also when the reference has no other pose.
#[test]
fn a_nested_design_carrier_with_a_local_owner_stays_native() {
    let [component, placement, contained] = nested_elements(496);
    let mut chain = 3_u32.to_le_bytes().to_vec();
    chain.extend(local_reference(9222));
    chain.extend(inline_local(8506, PLACEMENT));
    chain.extend(inline_typed_cross_document_reference(496, PLACEMENT, ROLE));
    let bytes = carrier_record_closed_by(
        b"284",
        12,
        &[
            component,
            placement,
            element(local_reference(9222), 1),
            contained,
        ],
        Some(translation(9.0, 0.0, 0.0)),
        &chain,
        &[
            inline_typed_cross_document_reference(152, ROOT_COMPONENT, NESTED_ROLE),
            local_reference(3),
        ],
    );
    let pose = nested_pose(bytes);
    assert_eq!(pose.owner_record_indices, [9222]);
    let (ir, losses, _) = placed_reference(reference(vec![pose]), 10.0);
    for (position, expected) in [(3, 10.0), (5, 30.0), (6, -30.0)] {
        let x = ir.model.occurrences[position].transform.unwrap().rows()[0][3];
        assert!((x - expected).abs() < 1e-9, "{position}: {x}");
    }
    assert_eq!(losses, [F3dLossCode::XrefContainedPoseNative.kind()]);
}

#[test]
fn a_nested_design_carrier_can_name_the_nested_occurrence_before_the_component() {
    let world = translation(20.0, 0.3, 5.0);
    for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
        let bytes = nested_carrier(11, order, 166, world);
        let pose = crate::xref::contained_component_path_pose(&bytes, None).unwrap();
        assert_eq!(
            (
                pose.component_record_index,
                pose.contained_record_index,
                pose.placement_record_index,
                pose.owner_record_indices.as_slice(),
                pose.role.as_str(),
                pose.transform,
            ),
            (152, 166, 8506, &[][..], ROLE, Some(world)),
            "{order:?}"
        );
        assert!(
            crate::xref::component_path_names_contained(&bytes, 8506, 166),
            "{order:?}"
        );
    }
    // The specification gives no form with the component before the nested
    // occurrence and the document placement last.
    let bytes = nested_carrier(11, [0, 2, 1], 166, world);
    assert!(crate::xref::contained_component_path_pose(&bytes, None).is_none());
}

#[test]
fn conflicting_contained_carriers_keep_the_child_and_place_the_insertion() {
    let (ir, losses, _) = placed_reference(
        with_owned(
            vec![
                retained(12, 496, &[9222], translation(33.0, 4.0, 0.0)),
                retained(13, 496, &[9222], translation(34.0, 4.0, 0.0)),
            ],
            vec![typed_owned(11, &[9222], translation(20.0, 4.0, 0.0))],
        ),
        10.0,
    );
    assert!((ir.model.occurrences[3].transform.unwrap().rows()[0][3] - 195.0).abs() < 1e-9);
    assert!((ir.model.occurrences[5].transform.unwrap().rows()[0][3] - 30.0).abs() < 1e-9);
    assert_eq!(
        losses,
        [
            F3dLossCode::XrefContainedPoseDisagrees.kind(),
            F3dLossCode::XrefOwnedPose.kind()
        ]
    );
}

fn repeat_occurrence(ir: &mut cadmpeg_ir::CadIr, parents: &mut Parents, source: usize, id: &str) {
    let mut repeated = ir.model.occurrences[source].clone();
    repeated.id = OccurrenceId::mint(id).unwrap();
    repeated.prototype =
        cadmpeg_ir::ids::ProductDefinitionId::mint(format!("{}/definition", repeated.id)).unwrap();
    parents.push((repeated.id.as_str().to_owned(), parents[source].1.clone()));
    ir.model.occurrences.push(repeated);
}

#[test]
fn repeated_insertions_require_a_unique_owner_qualified_component_path() {
    let (ir, losses, _) = placed_reference_edit(
        with_owned(
            vec![retained(12, 496, &[9222], translation(33.0, 4.0, 0.0))],
            vec![typed_owned(11, &[9222], translation(20.0, 4.0, 0.0))],
        ),
        10.0,
        |ir, parents| {
            repeat_occurrence(ir, parents, 3, "f3d:model:occurrence#repeated-insertion");
        },
    );
    assert!((ir.model.occurrences[3].transform.unwrap().rows()[0][3] - 10.0).abs() < 1e-9);
    assert!((ir.model.occurrences[7].transform.unwrap().rows()[0][3] - 10.0).abs() < 1e-9);
    assert_eq!(
        losses,
        [
            F3dLossCode::XrefOwnedPoseNative.kind(),
            F3dLossCode::XrefContainedPoseNative.kind()
        ]
    );
}

#[test]
fn contained_world_poses_use_the_inverse_of_the_rotated_insertion_frame() {
    let mut pose = translation(20.0, 4.0, 0.0);
    pose[0][0] = 0.0;
    pose[0][1] = -1.0;
    pose[1][0] = 1.0;
    pose[1][1] = 0.0;
    let (ir, _, _) = placed_reference(
        with_owned(
            vec![retained(12, 496, &[9222], translation(33.0, 4.0, 0.0))],
            vec![typed_owned(11, &[9222], pose)],
        ),
        10.0,
    );
    let local = ir.model.occurrences[5].transform.unwrap().rows();
    assert!(local[0][3].abs() < 1e-9);
    assert!((local[1][3] + 130.0).abs() < 1e-9);
}

#[test]
fn contained_component_paths_refuse_two_member_scopes_below_one_insertion() {
    let (ir, losses, _) = placed_reference_edit(
        with_owned(
            vec![retained(12, 496, &[9222], translation(33.0, 4.0, 0.0))],
            vec![typed_owned(11, &[9222], translation(20.0, 4.0, 0.0))],
        ),
        10.0,
        |ir, parents| {
            ir.model
                .occurrences
                .push(occurrence("f3d:other@model:occurrence#root", None, 0.0));
            parents.push((
                "f3d:other@model:occurrence#root".to_owned(),
                Some("f3d:model:occurrence#owner:xref-0-0".to_owned()),
            ));
        },
    );
    assert!((ir.model.occurrences[5].transform.unwrap().rows()[0][3] - 30.0).abs() < 1e-9);
    assert_eq!(
        losses,
        [
            F3dLossCode::XrefOwnedPose.kind(),
            F3dLossCode::XrefContainedPoseNative.kind()
        ]
    );
}

#[test]
fn typed_contained_pose_without_an_own_carrier_composes_in_each_member_instance() {
    const REFERENCE: &str = "f3d:source/occurrence-0@xref:reference#0-occurrence-0";
    const PART: &str =
        "f3d:source/occurrence-0/xref/part@Design/BulkStream.dat:design-component-occurrence#496";
    let mut pose = retained(12, 496, &[], translation(3.0, 4.0, 5.0));
    let mut bytes = pose.frame_bytes.to_vec();
    let mut at = 24;
    for _ in 0..2 {
        cadmpeg_f3d_native::bytes::take_reference(&bytes, &mut at).unwrap();
        at += 4;
    }
    bytes.splice(at..at + 11, inline_local(8506, PLACEMENT));
    pose.frame_bytes = bytes.into();
    let mut reference = reference(vec![pose]);
    reference.id = REFERENCE.to_owned();
    assert!(crate::xref::contained_poses_match(&reference));
    let table = crate::xref::XrefTable {
        references: vec![reference.clone()],
        ..Default::default()
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut parents = Parents::new();
    for instance in 0..2 {
        let boundary = format!("f3d:model:occurrence#source-{instance}");
        let insertion = format!("f3d:source-{instance}@model:occurrence#insertion");
        let root = format!("f3d:source-{instance}/xref/part@model:occurrence#root");
        let leaf = format!("f3d:source-{instance}/xref/part@model:occurrence#leaf");
        ir.model.occurrences.extend([
            occurrence(&boundary, None, f64::from(instance) * 100.0),
            occurrence(&insertion, Some(REFERENCE), 0.0),
            occurrence(&root, None, 0.0),
            occurrence(&leaf, Some(PART), 0.0),
        ]);
        parents.extend(parented(&[
            (&boundary, None),
            (&insertion, Some(&boundary)),
            (&root, Some(&insertion)),
            (&leaf, Some(&root)),
        ]));
    }
    own(&mut ir.model, &parents);
    ir.model.occurrences[4].transform = Transform::affine([
        [0.0, -1.0, 0.0, 100.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native.design_component_occurrences = vec![local_carrier(PART, 496)];
        native.xref_references = vec![reference];
    });
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut protected = std::collections::BTreeSet::new();
    let mut losses = Vec::new();
    for index in [0, 4] {
        let boundary = ir.model.occurrences[index].id.clone();
        place_contained_poses_with_protected(
            &ctx,
            &mut ir,
            &table,
            &mut losses,
            &mut protected,
            super::super::ContainedPass::Ordered,
            Some(&boundary),
        )
        .unwrap();
    }
    for index in [0, 4] {
        assert_eq!(
            ir.model.occurrences[index + 1].transform,
            Some(Transform::identity())
        );
        let local = ir.model.occurrences[index + 3].transform.unwrap().rows();
        for (row, expected) in local.iter().zip([30.0, 40.0, 50.0]) {
            assert!((row[3] - expected).abs() < 1e-9);
        }
        let world = ir.model.occurrences[index]
            .transform
            .unwrap()
            .compose(ir.model.occurrences[index + 3].transform.unwrap())
            .unwrap();
        let expected = if index == 0 {
            [30.0, 40.0, 50.0]
        } else {
            [60.0, 30.0, 50.0]
        };
        for (row, expected) in world.rows().iter().zip(expected) {
            assert!((row[3] - expected).abs() < 1e-9);
        }
    }
    assert_eq!(losses.len(), 2);
    assert!(losses
        .iter()
        .all(|loss| loss.code == F3dLossCode::XrefContainedPose.kind()));
    let absent = OccurrenceId::mint("f3d:model:occurrence#absent-source").unwrap();
    assert!(place_contained_poses_with_protected(
        &ctx,
        &mut ir,
        &table,
        &mut losses,
        &mut protected,
        super::super::ContainedPass::Ordered,
        Some(&absent),
    )
    .is_err());
}

#[test]
fn placements_of_one_shared_member_each_take_their_own_contained_pose() {
    const OWNER: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#9222";
    let definition = |id: &str| {
        ProductDefinition::new(
            cadmpeg_ir::ids::ProductDefinitionId::mint(id).unwrap(),
            Storage::Embedded,
        )
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut root = definition("f3d:model:component#root");
    root.occurrences = vec![OccurrenceId::mint("f3d:model:occurrence#owner").unwrap()];
    let mut owner_definition = definition("f3d:model:component#owner");
    let mut member = definition("f3d:member@model:component#root");
    ir.model
        .occurrences
        .push(occurrence("f3d:model:occurrence#owner", Some(OWNER), 5.0));
    ir.model.occurrences[0].prototype = owner_definition.id.clone();
    let mut references = Vec::new();
    let mut carriers = vec![local_carrier(OWNER, 9222)];
    let mut scopes = crate::f3z::merge::InstanceScopes::new();
    let mut parts = Vec::new();
    for placement in 0..4_u32 {
        let id = format!("f3d:model:occurrence#owner:xref-0-{placement}");
        let native = format!("f3d:xref:reference#0-occurrence-{placement}");
        let mut xref = occurrence(&id, Some(&native), 10.0);
        xref.prototype = member.id.clone();
        owner_definition
            .occurrences
            .push(OccurrenceId::mint(id.as_str()).unwrap());
        scopes.insert(xref.id.clone(), format!("f3d:instance-{placement}"));
        ir.model.occurrences.push(xref);
        let part = format!("f3d:instance-{placement}@model:occurrence#part");
        let part_native =
            format!("f3d:instance-{placement}@Design:design-component-occurrence#496");
        let mut leaf = occurrence(&part, Some(&part_native), 30.0);
        leaf.prototype =
            cadmpeg_ir::ids::ProductDefinitionId::mint(format!("{part}/definition")).unwrap();
        member.occurrences.push(leaf.id.clone());
        carriers.push(local_carrier(&part_native, 496));
        parts.push(leaf);
        let mut reference = reference(vec![retained(
            11 + u64::from(placement),
            496,
            &[9222],
            translation(23.0 + f64::from(placement), 4.0, 0.0),
        )]);
        reference.id = native;
        reference.occurrence_ordinal = placement;
        references.push(reference);
    }
    ir.model.occurrences.extend(parts);
    ir.model.product_definitions = vec![root, owner_definition, member];
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native.design_component_occurrences = carriers;
        native.xref_references = references.clone();
    });
    let table = crate::xref::XrefTable {
        references,
        ..Default::default()
    };
    let mut losses = Vec::new();
    place_contained_poses_in_members(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut ir,
        &table,
        &mut losses,
        &mut std::collections::BTreeSet::new(),
        super::super::PoseScope {
            token: cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            pass: super::super::ContainedPass::Ordered,
            boundary: None,
            instance_scopes: &scopes,
        },
    )
    .unwrap();
    for placement in 0..4_usize {
        let x = ir.model.occurrences[1 + placement]
            .transform
            .unwrap()
            .rows()[0][3];
        let expected = 10.0 * (23.0 + f64::from(u32::try_from(placement).unwrap())) - 35.0;
        assert!((x - expected).abs() < 1e-9, "placement {placement}: {x}");
    }
}

/// A holder member placed twice holds one insertion of a nested member below
/// its local occurrence. No other occurrence places the nested member, so its
/// records sit in a nested scope. The holder's cross-document carriers store
/// two parts of the nested member, moved as one: the insertion moves in each
/// holder placement, and the parts keep their places inside it.
#[test]
fn a_member_boundary_moves_the_nested_insertion_in_each_placement_of_its_holder() {
    const REFERENCE: &str = "f3d:holder-0@xref:reference#0-occurrence-0";
    const OWNER: &str = "f3d:holder-0@Design/BulkStream.dat:design-component-occurrence#20";
    const PARTS: [(&str, u32, f64); 2] = [
        (
            "f3d:holder-0/xref/part@Design/BulkStream.dat:design-component-occurrence#496",
            496,
            0.0,
        ),
        (
            "f3d:holder-0/xref/part@Design/BulkStream.dat:design-component-occurrence#497",
            497,
            7.0,
        ),
    ];
    let definition = |id: &str| {
        ProductDefinition::new(
            cadmpeg_ir::ids::ProductDefinitionId::mint(id).unwrap(),
            Storage::Embedded,
        )
    };
    let mut reference = reference(vec![
        retained(12, 496, &[20], translation(3.0, 4.0, 5.0)),
        retained(13, 497, &[20], translation(3.7, 4.0, 5.0)),
    ]);
    reference.id = REFERENCE.to_owned();
    let mut root = definition("f3d:model:component#root");
    let mut holder = definition("f3d:holder-0@model:component#root");
    let mut carriage = definition("f3d:holder-0@model:component#carriage");
    let mut nested = definition("f3d:holder-0/xref/part@model:component#root");
    let mut scopes = crate::f3z::merge::InstanceScopes::new();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut tables = Vec::new();
    let place = |ir: &mut cadmpeg_ir::CadIr,
                 id: &str,
                 native: &str,
                 x: f64,
                 prototype: &ProductDefinition| {
        let mut placed = occurrence(id, Some(native), x);
        placed.prototype = prototype.id.clone();
        ir.model.occurrences.push(placed);
        OccurrenceId::mint(id).unwrap()
    };
    for (instance, x) in [0.0, 100.0].into_iter().enumerate() {
        let scope = format!("f3d:holder-{instance}");
        let boundary = place(
            &mut ir,
            &format!("f3d:model:occurrence#xref-0-{instance}"),
            &format!("f3d:xref:reference#0-occurrence-{instance}"),
            x,
            &holder,
        );
        scopes.insert(boundary.clone(), scope.clone());
        root.occurrences.push(boundary.clone());
        holder.occurrences.push(place(
            &mut ir,
            &format!("{scope}@model:occurrence#carriage"),
            OWNER,
            2.0,
            &carriage,
        ));
        let insertion = place(
            &mut ir,
            &format!("{scope}@model:occurrence#insertion"),
            REFERENCE,
            0.0,
            &nested,
        );
        scopes.insert(insertion.clone(), format!("{scope}/xref/part"));
        carriage.occurrences.push(insertion);
        for (native, record, x) in PARTS {
            nested.occurrences.push(place(
                &mut ir,
                &format!("{scope}/xref/part@model:occurrence#{record}"),
                native,
                x,
                &definition("f3d:holder-0/xref/part@model:component#leaf"),
            ));
        }
        tables.push((
            boundary,
            crate::xref::XrefTable {
                references: vec![reference.clone()],
                ..Default::default()
            },
        ));
    }
    ir.model.product_definitions = vec![root, holder, carriage, nested];
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |native| {
        native.design_component_occurrences = PARTS
            .iter()
            .map(|(native, record, _)| local_carrier(native, *record))
            .chain([local_carrier(OWNER, 20)])
            .collect();
        native.xref_references = vec![reference];
    });
    let mut losses = Vec::new();
    super::super::place_member_boundary_poses_cached(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &mut ir,
        &tables,
        &mut losses,
        &mut std::collections::BTreeSet::new(),
        super::super::PoseScope {
            token: cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            pass: super::super::ContainedPass::Ordered,
            boundary: None,
            instance_scopes: &scopes,
        },
        &mut None,
    )
    .unwrap();
    let at = |id: String| {
        let transform = ir
            .model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id.as_str() == id)
            .unwrap()
            .transform
            .unwrap();
        [0, 1, 2].map(|row| transform.rows()[row][3])
    };
    for instance in 0..2 {
        let insertion = at(format!("f3d:holder-{instance}@model:occurrence#insertion"));
        for (value, expected) in insertion.into_iter().zip([28.0, 40.0, 50.0]) {
            assert!(
                (value - expected).abs() < 1e-9,
                "holder {instance}: {insertion:?}"
            );
        }
        for (_, record, x) in PARTS {
            let part = at(format!(
                "f3d:holder-{instance}/xref/part@model:occurrence#{record}"
            ));
            assert!((part[0] - x).abs() < 1e-9, "holder {instance}: {part:?}");
        }
    }
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&F3dLossCode::XrefContainedPose.kind(); 2]
    );
}
