// SPDX-License-Identifier: Apache-2.0
//! Shared helpers for design-owner unit tests.

use crate::design::sketches::Sketch;
use crate::test_support::{counted_reference_record, put_reference};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::test_support::lp_utf16;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// Run a test with a decode context that has the default resource policy.
pub(crate) fn with_test_decode_context<T>(f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    f(&ctx)
}

/// An empty sketch `id` on the XY plane at the origin.
pub(crate) fn empty_sketch(id: SketchId) -> Sketch {
    Sketch {
        id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    }
}

/// The frame of the plane z = 0 whose `u` axis is x.
pub(crate) fn sketch_frame() -> crate::design::sketches::SketchFrame {
    use cadmpeg_ir::math::{Point3, Vector3};
    crate::design::sketches::SketchFrame::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap()
}

/// A sketch on the plane z = 0 whose profiles are `loops`, each use forward.
pub(crate) fn sketch_of_loops(
    id: cadmpeg_ir::design::ids::SketchId,
    loops: Vec<Vec<cadmpeg_ir::design::ids::SketchEntityId>>,
) -> crate::design::sketches::Sketch {
    use crate::design::sketches::{Sketch, SketchEntityUse};
    let profiles = loops
        .into_iter()
        .map(|ids| {
            ids.into_iter()
                .map(|entity| SketchEntityUse {
                    entity,
                    reversed: false,
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    Sketch {
        id,
        name: None,
        visible: None,
        frame: sketch_frame(),
        origin: None,
        profiles,
        native_ref: None,
    }
}

/// [`sketch_of_loops`] over the entities of `loops`.
pub(crate) fn sketch_with_loops(
    id: cadmpeg_ir::design::ids::SketchId,
    loops: &[&[crate::design::sketches::SketchEntity]],
) -> crate::design::sketches::Sketch {
    let loops = loops
        .iter()
        .map(|entities| entities.iter().map(|entity| entity.id().clone()).collect())
        .collect();
    sketch_of_loops(id, loops)
}

/// The planar sketches of `inputs` with their profiles closed.
pub(crate) fn project_sketch_design(
    ctx: &DecodeContext<'_>,
    inputs: &crate::design::sketch_project::SketchProjectInputs<'_>,
    linear_tolerance: f64,
) -> Result<
    (
        Vec<crate::design::sketches::Sketch>,
        Vec<crate::design::sketches::SketchEntity>,
    ),
    cadmpeg_core::CodecError,
> {
    use crate::design::sketch_project::{close_profiles, project_planar_sketches};
    let (mut sketches, entities) = project_planar_sketches(inputs, linear_tolerance)?;
    close_profiles(ctx, &mut sketches, &entities, linear_tolerance)?;
    Ok((sketches, entities))
}

/// Build a record index under the default test decode policy.
pub(crate) fn indexed_record_offsets_for_test(
    bytes: &[u8],
) -> crate::metastream::IndexedRecordOffsets {
    crate::metastream::IndexedRecordOffsets::build(bytes)
}

/// The parameter scope `record_index` of class `class_tag` at `byte_offset`.
#[track_caller]
pub(crate) fn parse_scope_record(
    bytes: &[u8],
    record_index: u32,
    class_tag: &str,
    byte_offset: usize,
) -> Option<crate::records::feature::scope::DesignParameterScope> {
    crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
        bytes,
        &indexed_record_offsets_for_test(bytes),
        record_index,
        &class_tag.to_owned().try_into().unwrap(),
        u64_from_index(byte_offset),
    )
    .unwrap()
}

/// A `Fusion` segment type row of the design metadata stream.
pub(crate) fn fusion_segment_type(
    guid: &str,
    version: u32,
) -> crate::records::entity_header::SegmentType {
    crate::records::entity_header::SegmentType::try_new(
        "f3d:Design/MetaStream.dat:design-type#0".into(),
        design_type(guid, None, version, "Fusion", vec![]),
    )
    .unwrap()
}

pub(crate) fn legacy_symmetric_extrude_scope(
    scope: crate::records::feature::scope::DesignParameterScope,
    references: [u32; 5],
) -> crate::records::feature::scope::DesignParameterScope {
    use crate::layout::legacy_class_330_symmetric_extrude_frame as layout;
    use crate::layout::shifted_extrude_prologue as prefix;
    use crate::records::feature::extrude::{
        DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
    };
    use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
    use crate::records::identity::ReferenceRun;

    let mut draft = scope.into_draft();
    let at = |relative| draft.byte_offset + u64_from_index(relative);
    draft.class_tag = "330".to_owned().try_into().unwrap();
    draft.paired_class_tag = "262".to_owned().try_into().unwrap();
    draft.frame_length = u64_from_index(layout::LEN);
    draft.reference_count_offset = at(layout::REFERENCE_COUNT);
    draft.reference_members = ReferenceRun::unlocated(references.to_vec());
    let DesignScopePayload::Extrude(extrude) = &mut draft.payload else {
        panic!("Extrude scope");
    };
    extrude
        .get_or_insert_with(Default::default)
        .extrude_prologue = Some(DesignExtrudePrologue::LegacyShifted {
        operation_prefix_marker_offset: None,
        operation: DesignExtrudeOperation::NewBody,
        operation_offset: at(prefix::OPERATION),
        direction_face_extend_values: [3, 2],
        side_extent_discriminators: [1, 0],
        side_extent_discriminator_offsets: [
            at(layout::FIRST_SIDE_EXTENT),
            at(layout::SECOND_SIDE_EXTENT),
        ],
        extent: Some(DesignExtrudeExtent::SymmetricDistance),
        distance_tail: None,
        direction_face_extend_offsets: [at(prefix::DIRECTION), at(prefix::FACE_EXTEND)],
        direction_reversed: false,
        direction_reversed_offset: at(prefix::DIRECTION_REVERSED),
        solid_operation: true,
        solid_operation_offset: at(prefix::GEOMETRY_KIND),
        start: DesignExtrudeStart::ProfilePlane,
        start_offset: at(prefix::START_SUPPORT),
    });
    DesignParameterScope::try_new(draft.with_fixture_layout()).expect("legacy symmetric Extrude")
}

pub(crate) fn parameter_record(
    owner: Option<u32>,
    expression: &str,
    source_kind: &str,
    unit: Option<&str>,
    name: &str,
    evaluated_value: f64,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(b"305");
    out.extend_from_slice(&71u32.to_le_bytes());
    out.extend_from_slice(&[0; 11]);
    let discriminator: u64 = match source_kind {
        "ScaleFactor" => 5,
        "TangencyWeight" => 6,
        _ => 0,
    };
    out.extend_from_slice(&discriminator.to_le_bytes());
    out.push(0);
    out.extend_from_slice(&9u32.to_le_bytes());
    match owner {
        Some(owner) => {
            out.push(1);
            out.extend_from_slice(&owner.to_le_bytes());
            out.extend_from_slice(&[0; 6]);
        }
        None => out.push(0),
    }
    lp_utf16(&mut out, expression);
    out.extend_from_slice(if owner.is_some() {
        &[0; 9]
    } else {
        &[0, 0, 0, 0, 0, 0, 0, 0, 1]
    });
    lp_utf16(&mut out, source_kind);
    out.extend_from_slice(&0u32.to_le_bytes());
    if let Some(unit) = unit {
        lp_utf16(&mut out, unit);
    }
    lp_utf16(&mut out, name);
    out.extend_from_slice(&evaluated_value.to_le_bytes());
    out.extend_from_slice(&[0, 1, 19, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out
}

pub(crate) fn parameter_owner_frame() -> Vec<u8> {
    let mut frame = counted_reference_record(104, *b"292", 44, 1, 12);
    frame[35..39].copy_from_slice(&2u32.to_le_bytes());
    frame[40..48].copy_from_slice(&6.0f64.to_le_bytes());
    put_reference(&mut frame, 48, 45);
    frame[59..63].copy_from_slice(&9u32.to_le_bytes());
    put_reference(&mut frame, 67, 12);
    frame[78] = 1;
    frame[79] = 1;
    put_reference(&mut frame, 81, 46);
    put_reference(&mut frame, 93, 12);
    frame
}

pub(super) fn identity_matrix() -> [[f64; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub(crate) fn design_type(
    type_guid: &str,
    base_type_guid: Option<&str>,
    version: u32,
    module: &str,
    entity_ids: Vec<u64>,
) -> crate::records::entity_header::SegmentTypeData {
    crate::records::entity_header::SegmentTypeData {
        byte_offset: 0,
        type_guid: type_guid.to_owned().try_into().expect("type GUID"),
        type_guid_offset: 0,
        base_type_guid: base_type_guid.map_or(
            crate::records::entity_header::BaseTypeGuid::Absent,
            |value| crate::records::entity_header::BaseTypeGuid::Guid {
                value: value.to_owned().try_into().expect("base GUID"),
                offset: 0,
            },
        ),
        version,
        version_offset: 0,
        module: module.into(),
        entities: crate::records::identity::ReferenceRun::unlocated(entity_ids),
    }
}

pub(super) fn primary_record(
    entity_id: u64,
    bulk_offset: usize,
) -> crate::metastream::RecordIndexEntry {
    crate::metastream::RecordIndexEntry {
        entity_id,
        bulk_offset: u64_from_index(bulk_offset),
    }
}

/// Appends a class `282` point record that spans 208 bytes and reads `inputs`,
/// then the second header that closes it. Returns the offsets of the point
/// record, its position, and its input count.
pub(super) fn append_point_data(
    bytes: &mut Vec<u8>,
    record_index: u32,
    position: [f64; 3],
    reference_type: u32,
    inputs: [u32; 2],
) -> [usize; 3] {
    let point_at = bytes.len();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"282");
    bytes.extend_from_slice(&record_index.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 27]);
    let position_at = bytes.len();
    for value in position {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&reference_type.to_le_bytes());
    for _ in 0..3 {
        bytes.extend_from_slice(&(-1.0f64).to_le_bytes());
    }
    let count_at = bytes.len();
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for target in inputs {
        bytes.push(1);
        bytes.extend_from_slice(&u64::from(target).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
    }
    bytes.resize(point_at + 208, 0);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"259");
    bytes.extend_from_slice(&record_index.to_le_bytes());
    [point_at, position_at, count_at]
}

pub(super) fn push_reference(out: &mut Vec<u8>, reference: u32) {
    out.push(1);
    out.extend_from_slice(&reference.to_le_bytes());
}

pub(super) fn push_genesis_block(out: &mut Vec<u8>, genesis: u64) {
    out.push(1);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&13u32.to_le_bytes());
    out.extend_from_slice(b"EntityGenesis");
    out.extend_from_slice(&23u32.to_le_bytes());
    out.extend_from_slice(b"IntrinsicMetaTypeuint64");
    out.extend_from_slice(&genesis.to_le_bytes());
}

pub(super) fn assembly_operand_frame_fixture(scope_record_index: u32) -> Vec<u8> {
    let mut bytes = vec![0_u8; 648];
    bytes[0..4].copy_from_slice(&3_u32.to_le_bytes());
    bytes[4..7].copy_from_slice(b"273");
    bytes[7..11].copy_from_slice(&scope_record_index.to_le_bytes());
    bytes[20] = 1;
    bytes[25] = 1;
    for (reference_at, transform_at, reference, translation) in [
        (28, 40, 70_u32, [1.0_f64, 2.0, 3.0]),
        (168, 180, 80_u32, [4.0, 5.0, 6.0]),
    ] {
        bytes[reference_at] = 1;
        bytes[reference_at + 1..reference_at + 5].copy_from_slice(&reference.to_le_bytes());
        for (ordinal, value) in [
            1.0,
            0.0,
            0.0,
            translation[0],
            0.0,
            1.0,
            0.0,
            translation[1],
            0.0,
            0.0,
            1.0,
            translation[2],
            0.0,
            0.0,
            0.0,
            1.0,
        ]
        .into_iter()
        .enumerate()
        {
            bytes[transform_at + ordinal * 8..transform_at + ordinal * 8 + 8]
                .copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes[637..641].copy_from_slice(&3_u32.to_le_bytes());
    bytes[641..644].copy_from_slice(b"259");
    bytes[644..648].copy_from_slice(&scope_record_index.to_le_bytes());
    bytes
}

/// The placement of the sketch `suffix` by the Sketch scope `scope`, and the
/// planar sketch that it places.
pub(crate) fn placed_sketch(
    record_index: u32,
    scope: u32,
    suffix: u64,
) -> (
    crate::records::sketch_placement::DesignSketchPlacement,
    crate::design::sketches::Sketch,
) {
    use crate::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement, SketchPlacementMatrix,
    };
    let matrix = SketchPlacementMatrix::try_from([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let placement = DesignSketchPlacement {
        frame: DesignSketchFrame::new(600, DesignSketchFrameForm::ScopeExplicit(matrix)).unwrap(),
        id: format!("f3d:Design/BulkStream.dat:placement#{record_index}"),
        scope_record_index: Some(scope),
        entity_id: format!("0_{suffix}").try_into().unwrap(),
        visibility: None,
        display_name: None,
        class_tag: "300".to_owned().try_into().unwrap(),
        record_index,
        paired_class_tag: "260".to_owned().try_into().unwrap(),
    };
    let sketch = crate::design::sketches::Sketch {
        id: crate::record_ids::neutral_sketch_id(&placement),
        name: None,
        visible: None,
        frame: sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    (placement, sketch)
}

/// A timeline that lists the item records `items`.
pub(crate) fn timeline_of(items: &[u64]) -> crate::records::entity_header::DesignFeatureTimeline {
    crate::records::entity_header::DesignFeatureTimeline::try_new(
        crate::ids::native_design_feature_timeline_id_in_stream(
            "f3d:FusionAssetName[Active]/Design1/BulkStream.dat",
            0,
        ),
        crate::records::entity_header::DesignTimelineFrame::test_items(
            0,
            items
                .iter()
                .map(|&value| crate::records::identity::Located { value, offset: 0 })
                .collect(),
        ),
        crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
        std::num::NonZeroU64::new(1).unwrap(),
        0,
        std::num::NonZeroU64::new(1).unwrap(),
    )
    .unwrap()
}

/// Build exact timeline frames for fixture scopes in their supplied order.
pub(crate) fn synthetic_feature_timelines(
    scopes: &[crate::records::feature::scope::DesignParameterScope],
) -> Vec<crate::records::entity_header::DesignFeatureTimeline> {
    let mut streams = Vec::<(&str, Vec<crate::records::identity::Located<u64>>)>::new();
    for scope in scopes {
        let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
        let item = crate::records::identity::Located {
            value: u64::from(scope.record_index),
            offset: 0,
        };
        if let Some((_, items)) = streams
            .iter_mut()
            .find(|(candidate, _)| *candidate == stream)
        {
            items.push(item);
        } else {
            streams.push((stream, vec![item]));
        }
    }
    streams
        .into_iter()
        .map(|(stream, items)| {
            crate::records::entity_header::DesignFeatureTimeline::try_new(
                crate::ids::native_design_feature_timeline_id_in_stream(stream, 0),
                crate::records::entity_header::DesignTimelineFrame::test_items(0, items),
                crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
                std::num::NonZeroU64::new(1).unwrap(),
                0,
                std::num::NonZeroU64::new(1).unwrap(),
            )
            .unwrap()
        })
        .collect::<Vec<_>>()
}

/// Lengthen a synthetic scope's frame to `frame_length`, keeping its
/// reference table, kind, and ordinal at their distance from the frame end.
pub(crate) fn lengthen_scope_frame(
    draft: &mut crate::records::feature::scope::DesignParameterScopeDraft,
    frame_length: u64,
) {
    let shift = frame_length - draft.frame_length;
    draft.reference_count_offset += shift;
    if let Some(rows) = draft.reference_members.located_rows() {
        draft.reference_members = crate::records::identity::ReferenceRun::located(
            rows.iter()
                .map(|member| crate::records::identity::Located {
                    value: member.value,
                    offset: member.offset + shift,
                })
                .collect(),
        );
    }
    draft.kind_offset += shift;
    draft.feature_ordinal_offset += shift;
    draft.frame_length = frame_length;
    draft.paired_byte_offset += shift;
}

/// Append `records` to the ordered reference table of `scope`, as a scope
/// names the parameter owners that belong to it.
pub(crate) fn name_scope_references(
    scope: &mut crate::records::feature::scope::DesignParameterScope,
    records: impl IntoIterator<Item = u32>,
) {
    let mut members = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    members.extend(records);
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(members);
            draft.layout_fixture_frame();
        })
        .expect("the scope fixture admits its extended reference table");
}

/// The references and counterparts of one synthetic dimension annotation
/// frame with the null locus and one measured member.
pub(crate) struct AnnotationFrameSpec<'a> {
    pub(crate) stream: &'a str,
    /// The frame stores 51-byte typed references in place of eleven-byte
    /// references.
    pub(crate) typed: bool,
    /// The companion whose payload holds the frame.
    pub(crate) container: u32,
    pub(crate) governed_companion: u32,
    pub(crate) governing_owner: u32,
    /// The Sketch container that the paired part names.
    pub(crate) sketch: u32,
    pub(crate) member: u32,
}

/// A dimension annotation frame at byte 100 of `spec.stream` whose offsets
/// agree with its reference form.
pub(crate) fn annotation_frame(
    spec: &AnnotationFrameSpec<'_>,
) -> crate::records::dimensions::DesignDimensionAnnotationFrame {
    use crate::records::dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
        DesignDimensionAnnotationOperand,
    };
    use std::num::NonZeroU32;

    let reference: u64 = if spec.typed { 51 } else { 11 };
    let base = 100;
    let operand = |ordinal: u64| base + 24 + ordinal * (reference + 4);
    let annotation_byte_offset =
        operand(2) + u64_from_index(crate::layout::dimension_annotation_absent_metadata::LEN);
    let governing_owner_reference_offset = annotation_byte_offset + 2 + 1;
    let draft = DesignDimensionAnnotationFrameDraft {
        id: format!("{}:design-dimension-annotation-frame#{base}", spec.stream),
        companion_record_index: Some(spec.container),
        governing_companion_record_index: spec.governed_companion,
        byte_offset: base,
        class_tag: "263".to_owned().try_into().unwrap(),
        record_index: 3,
        frame_length: 400,
        operands: [None, NonZeroU32::new(spec.member)]
            .into_iter()
            .zip(0..)
            .map(
                |(geometry_record_index, ordinal)| DesignDimensionAnnotationOperand {
                    geometry_record_index,
                    geometry_reference_offset: operand(ordinal) + 1,
                    role: 1,
                    role_offset: operand(ordinal) + reference,
                },
            )
            .collect(),
        entity_genesis: None,
        metadata_absent: true,
        annotation_bytes: vec![7, 8],
        annotation_byte_offset,
        governing_owner_record_index: spec.governing_owner,
        governing_owner_reference_offset,
        return_members: vec![crate::records::identity::Located {
            value: NonZeroU32::new(spec.member).unwrap(),
            offset: governing_owner_reference_offset + reference + 4,
        }],
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: base + 400,
        owner_reference: spec.sketch,
        owner_reference_offset: base + 420,
    };
    if spec.typed {
        DesignDimensionAnnotationFrame::try_new_typed(draft, 0).unwrap()
    } else {
        DesignDimensionAnnotationFrame::try_new(draft).unwrap()
    }
}

/// A `BaseFeature` scope of `frame_length` bytes whose one-entry reference
/// table names `metadata_record`. `classes` are the class tag and the paired
/// class tag.
pub(crate) fn base_feature_scope(
    id: &str,
    record_index: u32,
    classes: (&str, &str),
    kind_offset: usize,
    frame_length: usize,
    metadata_record: u32,
) -> crate::records::feature::scope::DesignParameterScope {
    use crate::records::references::DesignClassTag;

    let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
        id,
        crate::records::feature::scope::DesignFeatureKind::BaseFeature,
        record_index,
    );
    scope.class_tag = DesignClassTag::try_from(classes.0.to_owned()).unwrap();
    scope.paired_class_tag = DesignClassTag::try_from(classes.1.to_owned()).unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = u64_from_index(frame_length);
            draft.kind_offset = u64_from_index(kind_offset);
            draft.paired_byte_offset = u64_from_index(frame_length);
            draft.reference_members =
                crate::records::identity::ReferenceRun::unlocated(vec![metadata_record]);
            draft.reference_count_offset =
                draft.kind_offset - 12 - 11 * u64_from_index(draft.reference_members.len());
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// A result-body frame of `body_count` bodies with entities `101..`, passive
/// references `201..`, metadata record 301 and results `401..`, and its scope.
pub(crate) fn base_feature_result_body_frame(
    body_count: usize,
    id: &str,
    record_index: u32,
    classes: (&str, &str),
) -> (
    Vec<u8>,
    crate::records::feature::scope::DesignParameterScope,
) {
    let count = u32::try_from(body_count).expect("fixture value fits u32");
    let frame_length = 262 + 52 * body_count;
    let mut bytes = vec![0u8; frame_length];
    bytes[19] = 1;
    bytes[20..24].copy_from_slice(&(2 * count).to_le_bytes());
    let mut cursor = 24;
    for base in [101u64, 201] {
        for ordinal in 0..u64::from(count) {
            bytes[cursor] = 1;
            bytes[cursor + 1..cursor + 9].copy_from_slice(&(base + ordinal).to_le_bytes());
            cursor += 15;
        }
    }
    bytes[cursor] = 1;
    bytes[cursor + 7..cursor + 11].copy_from_slice(&count.to_le_bytes());
    cursor += 11;
    for ordinal in 0..count {
        crate::test_support::write_marked_reference(&mut bytes, cursor, 201 + ordinal);
        cursor += 11;
    }
    cursor += 1;
    bytes[cursor] = 1;
    bytes[cursor + 1..cursor + 9].copy_from_slice(&301u64.to_le_bytes());
    cursor += 11;
    bytes[cursor..cursor + 4].copy_from_slice(&count.to_le_bytes());
    cursor += 4;
    for ordinal in 0..count {
        crate::test_support::write_marked_reference(&mut bytes, cursor, 401 + ordinal);
        cursor += 11;
    }
    assert!(cursor <= frame_length);
    let scope = base_feature_scope(
        id,
        record_index,
        classes,
        frame_length - 102,
        frame_length,
        301,
    );
    (bytes, scope)
}

/// The history-state lanes of a named scope tail: three marked lanes that share
/// one ordinal. The first lane stores the preceding state and repeats the epoch.
pub(crate) fn push_named_tail_lanes(
    bytes: &mut Vec<u8>,
    [first, second, third]: [u8; 3],
    ordinal: u64,
    previous: u32,
    epoch: u32,
) {
    bytes.extend_from_slice(&[1, first]);
    bytes.extend_from_slice(&ordinal.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&previous.to_le_bytes());
    bytes.extend_from_slice(&epoch.to_le_bytes());
    bytes.extend_from_slice(&0.25f64.to_le_bytes());
    bytes.extend_from_slice(&epoch.to_le_bytes());
    bytes.extend_from_slice(&[1, second]);
    bytes.extend_from_slice(&ordinal.to_le_bytes());
    bytes.extend_from_slice(&[0, 1, 0, 0, 1, third]);
    bytes.extend_from_slice(&ordinal.to_le_bytes());
    bytes.extend_from_slice(&[0; 3]);
}

/// The dimension annotation frame of the operands 40 and 41 after a null operand,
/// with every reference spelled as a 51-byte typed local reference, and paired
/// flag byte `0`.
pub(crate) fn typed_annotation_of(
    stream: &str,
    annotation_bytes: Vec<u8>,
) -> crate::records::dimensions::DesignDimensionAnnotationFrame {
    let owner_reference_at = 194 + u64_from_index(annotation_bytes.len()) + 1;
    let operand =
        |index: u32, at: u64| crate::records::dimensions::DesignDimensionAnnotationOperand {
            geometry_record_index: std::num::NonZeroU32::new(index),
            geometry_reference_offset: at + 1,
            role: 1,
            role_offset: at + 51,
        };
    crate::records::dimensions::DesignDimensionAnnotationFrame::try_new_typed(
        crate::records::dimensions::DesignDimensionAnnotationFrameDraft {
            id: format!("{stream}:design-dimension-annotation-frame#50"),
            companion_record_index: None,
            governing_companion_record_index: 22,
            byte_offset: 0,
            class_tag: crate::records::references::DesignClassTag::try_from("256".to_owned())
                .unwrap(),
            record_index: 50,
            frame_length: 600,
            operands: vec![operand(0, 24), operand(40, 79), operand(41, 134)],
            entity_genesis: None,
            metadata_absent: false,
            annotation_bytes,
            annotation_byte_offset: 194,
            governing_owner_record_index: 21,
            governing_owner_reference_offset: owner_reference_at,
            return_members: [40, 41]
                .into_iter()
                .zip([owner_reference_at + 55, owner_reference_at + 106])
                .map(|(value, offset)| crate::records::identity::Located {
                    value: std::num::NonZeroU32::new(value).unwrap(),
                    offset,
                })
                .collect(),
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "257".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 600,
            owner_reference: 100,
            owner_reference_offset: 620,
        },
        0,
    )
    .unwrap()
}

pub(crate) mod typed_dimension_frame;

/// An unnamed component naming space at `record` for the context `uuid`.
pub(crate) fn component_naming_space(
    record: u64,
    uuid: &str,
) -> crate::records::recipes::DesignComponentNamingSpace {
    crate::records::recipes::DesignComponentNamingSpace {
        id: format!("f3d:Design/BulkStream.dat:component-naming-space#{record}"),
        byte_offset: 0,
        component_record_index: record,
        context_uuid: uuid.to_owned().try_into().unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: None,
    }
}

/// The head of a typed selection record: the indexed header, the record it
/// targets, the optional type identifier, the presence word and the two context
/// identifiers. The child records follow it.
pub(crate) fn selection_envelope_head(
    class_tag: [u8; 3],
    record_index: u32,
    target: u32,
    type_id: Option<&str>,
    presence: u32,
    context: &str,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    crate::test_support::indexed_header(&mut bytes, class_tag, record_index);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(target).to_le_bytes());
    if let Some(type_id) = type_id {
        crate::test_support::lp_ascii(&mut bytes, type_id);
    }
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&presence.to_le_bytes());
    lp_utf16(&mut bytes, "7b3dec6f-f69c-4bfa-a537-9274f341c66e");
    lp_utf16(&mut bytes, context);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes
}
