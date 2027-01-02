// SPDX-License-Identifier: Apache-2.0
//! Shared helpers for design-owner unit tests.

use crate::design::sketches::Sketch;
use crate::test_support::{counted_reference_record, put_reference};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::test_support::lp_utf16;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

pub(crate) fn with_test_decode_context<T>(f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    f(&ctx)
}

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

pub(crate) fn sketch_frame() -> crate::design::sketches::SketchFrame {
    use cadmpeg_ir::math::{Point3, Vector3};
    crate::design::sketches::SketchFrame::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap()
}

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

pub(crate) fn indexed_record_offsets_for_test(
    bytes: &[u8],
) -> crate::metastream::IndexedRecordOffsets {
    crate::metastream::IndexedRecordOffsets::build(bytes)
}

#[track_caller]
pub(crate) fn parse_scope_record(
    bytes: &[u8],
    record_index: u32,
    class_tag: &str,
    byte_offset: usize,
) -> Option<cadmpeg_f3d_native::records::feature::scope::DesignParameterScope> {
    crate::design::decode::scopes::parameter_scope::parse_parameter_scope(
        bytes,
        &indexed_record_offsets_for_test(bytes),
        record_index,
        &class_tag.to_owned().try_into().unwrap(),
        u64_from_index(byte_offset),
    )
    .unwrap()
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

/// A millimetre dimension parameter of record 20 that record 21 owns, in the
/// stream `f3d:A`.
pub(crate) fn millimetre_parameter(
    source_ordinal: u32,
    source_kind: &str,
    expression: &str,
    name: &str,
    evaluated_value: f64,
) -> cadmpeg_f3d_native::records::parameters::DesignParameter {
    dimension_parameter(
        (source_ordinal, source_kind),
        expression,
        name,
        (evaluated_value, "mm"),
    )
}

/// [`millimetre_parameter`] with a stated unit.
pub(crate) fn dimension_parameter(
    (source_ordinal, source_kind): (u32, &str),
    expression: &str,
    name: &str,
    (evaluated_value, unit): (f64, &str),
) -> cadmpeg_f3d_native::records::parameters::DesignParameter {
    use cadmpeg_f3d_native::records::identity::{Located, RecordedValue};
    use cadmpeg_f3d_native::records::parameters::{
        DesignParameter, DesignParameterDiscriminator, DesignParameterDraft, DesignParameterSource,
    };

    DesignParameter::try_from(DesignParameterDraft {
        id: "f3d:A:design-parameter#20".into(),
        byte_offset: 0,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "305".to_owned(),
        )
        .unwrap(),
        record_index: 20,
        source_ordinal,
        source: DesignParameterSource::new(
            source_kind.into(),
            Some(21),
            Some(Located {
                value: DesignParameterDiscriminator::Code0,
                offset: 22,
            }),
        )
        .unwrap(),
        expression: expression.into(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: Some(RecordedValue {
            value: unit.into(),
            offset: 70,
        }),
        name: name.into(),
        name_offset: 80,
        evaluated_value,
        evaluated_value_offset: 90,
    })
    .unwrap()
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
) -> cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
    cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
        byte_offset: 0,
        type_guid: type_guid.to_owned().try_into().expect("type GUID"),
        type_guid_offset: 0,
        base_type_guid: base_type_guid.map_or(
            cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Absent,
            |value| cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
                value: value.to_owned().try_into().expect("base GUID"),
                offset: 0,
            },
        ),
        version,
        version_offset: 0,
        module: module.into(),
        entities: cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(entity_ids),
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

pub(crate) fn placed_sketch(
    record_index: u32,
    scope: u32,
    suffix: u64,
) -> (
    cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement,
    crate::design::sketches::Sketch,
) {
    use cadmpeg_f3d_native::records::sketch_placement::{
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

pub(crate) fn timeline_with(
    stream: &str,
    byte_offset: u64,
    frame_length: u64,
    source_ordinal: u32,
    count_offset: u64,
    items: &[u64],
) -> cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline {
    cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline::try_new(
        cadmpeg_f3d_native::ids::native_design_feature_timeline_id_in_stream(stream, byte_offset),
        cadmpeg_f3d_native::records::entity_header::DesignTimelineFrame::test_items(
            byte_offset,
            items
                .iter()
                .map(|&value| cadmpeg_f3d_native::records::identity::Located { value, offset: 0 })
                .collect(),
        )
        .unwrap(),
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("256".to_owned())
            .unwrap(),
        std::num::NonZeroU64::new(frame_length).unwrap(),
        source_ordinal,
        std::num::NonZeroU64::new(count_offset).unwrap(),
    )
    .unwrap()
}

pub(crate) fn timeline_of(
    items: &[u64],
) -> cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline {
    timeline_with(
        "f3d:FusionAssetName[Active]/Design1/BulkStream.dat",
        0,
        1,
        0,
        1,
        items,
    )
}

/// The order records of a design without a Design body map.
pub(crate) fn order_of(
    timelines: &[cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline],
) -> cadmpeg_f3d_native::records::feature::derived_base::OrderRecords<'_> {
    cadmpeg_f3d_native::records::feature::derived_base::OrderRecords {
        timelines,
        bodies: &[],
    }
}

pub(crate) fn synthetic_feature_timelines(
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
) -> Vec<cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline> {
    let mut streams = Vec::<(
        &str,
        Vec<cadmpeg_f3d_native::records::identity::Located<u64>>,
    )>::new();
    for scope in scopes {
        let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)
            .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
        let item = cadmpeg_f3d_native::records::identity::Located {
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
            cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline::try_new(
                cadmpeg_f3d_native::ids::native_design_feature_timeline_id_in_stream(stream, 0),
                cadmpeg_f3d_native::records::entity_header::DesignTimelineFrame::test_items(
                    0, items,
                )
                .unwrap(),
                cadmpeg_f3d_native::records::references::DesignClassTag::try_from("256".to_owned())
                    .unwrap(),
                std::num::NonZeroU64::new(1).unwrap(),
                0,
                std::num::NonZeroU64::new(1).unwrap(),
            )
            .unwrap()
        })
        .collect::<Vec<_>>()
}

pub(crate) fn lengthen_scope_frame(
    draft: &mut cadmpeg_f3d_native::records::feature::scope::DesignParameterScopeDraft,
    frame_length: u64,
) {
    let shift = frame_length - draft.frame_length;
    draft.reference_count_offset += shift;
    if let Some(rows) = draft.reference_members.located_rows() {
        draft.reference_members = cadmpeg_f3d_native::records::identity::ReferenceRun::located(
            rows.iter()
                .map(|member| cadmpeg_f3d_native::records::identity::Located {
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

pub(crate) fn name_scope_references(
    scope: &mut cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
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
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(members);
            draft.layout_fixture_frame();
        })
        .expect("the scope fixture admits its extended reference table");
}

pub(crate) struct AnnotationFrameSpec<'a> {
    pub(crate) stream: &'a str,
    /// The frame stores 51-byte typed references in place of eleven-byte
    /// references.
    pub(crate) typed: bool,
    pub(crate) container: u32,
    pub(crate) governed_companion: u32,
    pub(crate) governing_owner: u32,
    pub(crate) sketch: u32,
    pub(crate) member: u32,
}

/// A dimension annotation frame at byte 100 of `spec.stream` whose offsets
/// agree with its reference form.
pub(crate) fn annotation_frame(
    spec: &AnnotationFrameSpec<'_>,
) -> cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame {
    annotation_frame_of(spec, &[spec.member], vec![7, 8])
}

/// The frame of [`annotation_frame`] with `annotation_bytes`, that measures
/// `members`, given in ascending order, in place of the member of `spec`.
pub(crate) fn annotation_frame_of(
    spec: &AnnotationFrameSpec<'_>,
    members: &[u32],
    annotation_bytes: Vec<u8>,
) -> cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame {
    use cadmpeg_f3d_native::records::dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
        DesignDimensionAnnotationOperand,
    };
    use std::num::NonZeroU32;

    let reference: u64 = if spec.typed { 51 } else { 11 };
    let base = 100;
    let operand = |ordinal: u64| base + 24 + ordinal * (reference + 4);
    let annotation_byte_offset = operand(u64_from_index(members.len()) + 1)
        + u64_from_index(crate::layout::dimension_annotation_absent_metadata::LEN);
    let annotation_length = u64_from_index(annotation_bytes.len());
    let governing_owner_reference_offset = annotation_byte_offset + annotation_length + 1;
    let frame_length = 398 + annotation_length;
    let draft = DesignDimensionAnnotationFrameDraft {
        id: format!("{}:design-dimension-annotation-frame#{base}", spec.stream),
        companion_record_index: Some(spec.container),
        governing_companion_record_index: spec.governed_companion,
        byte_offset: base,
        class_tag: "263".to_owned().try_into().unwrap(),
        record_index: 3,
        frame_length,
        operands: std::iter::once(None)
            .chain(members.iter().map(|member| NonZeroU32::new(*member)))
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
        annotation_bytes,
        annotation_byte_offset,
        governing_owner_record_index: spec.governing_owner,
        governing_owner_reference_offset,
        return_members: members
            .iter()
            .zip(0..)
            .map(
                |(member, ordinal)| cadmpeg_f3d_native::records::identity::Located {
                    value: NonZeroU32::new(*member).unwrap(),
                    offset: governing_owner_reference_offset + reference + 4 + ordinal * reference,
                },
            )
            .collect(),
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: base + frame_length,
        owner_reference: spec.sketch,
        owner_reference_offset: base + frame_length + 20,
    };
    if spec.typed {
        DesignDimensionAnnotationFrame::try_new_typed(draft, 0).unwrap()
    } else {
        DesignDimensionAnnotationFrame::try_new(draft).unwrap()
    }
}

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
) -> cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame {
    let owner_reference_at = 194 + u64_from_index(annotation_bytes.len()) + 1;
    let operand = |index: u32, at: u64| {
        cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationOperand {
            geometry_record_index: std::num::NonZeroU32::new(index),
            geometry_reference_offset: at + 1,
            role: 1,
            role_offset: at + 51,
        }
    };
    cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame::try_new_typed(
        cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrameDraft {
            id: format!("{stream}:design-dimension-annotation-frame#50"),
            companion_record_index: Some(22),
            governing_companion_record_index: 22,
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "256".to_owned(),
            )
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
                .map(
                    |(value, offset)| cadmpeg_f3d_native::records::identity::Located {
                        value: std::num::NonZeroU32::new(value).unwrap(),
                        offset,
                    },
                )
                .collect(),
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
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

pub(crate) fn component_naming_space(
    record: u64,
    uuid: &str,
) -> cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace {
    cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace {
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
        cadmpeg_test_support::bytes::push_lp(&mut bytes, type_id);
    }
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&presence.to_le_bytes());
    lp_utf16(&mut bytes, "7b3dec6f-f69c-4bfa-a537-9274f341c66e");
    lp_utf16(&mut bytes, context);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes
}

pub(crate) fn nested_selection_envelope(
    outer: [u8; 3],
    record_index: u32,
    context: &str,
    inner: [[u8; 3]; 4],
    identity: &[u8],
    next_tag: [u8; 3],
    next_index: u32,
) -> Vec<u8> {
    let mut bytes =
        selection_envelope_head(outer, record_index, record_index + 3, None, 1, context);
    for (offset, tag) in inner.into_iter().enumerate() {
        crate::test_support::indexed_header(
            &mut bytes,
            tag,
            record_index + u32::try_from(offset).unwrap(),
        );
    }
    bytes.extend_from_slice(identity);
    crate::test_support::indexed_header(&mut bytes, next_tag, next_index);
    bytes
}

pub(crate) fn entity_selection_draft(
    id: String,
    scope_record_index: u32,
    record_index: u32,
    primary_identity: u64,
) -> cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperandDraft {
    cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperandDraft {
        id,
        scope_record_index,
        group_record_index: 100,
        group_member_ordinal: 0,
        record_index,
        byte_offset: 0,
        class_tag: "267".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 32,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 108,
        serialization_form:
            cadmpeg_f3d_native::records::topology::entity_selection::SelectionSerializationForm::Zero,
        identity_record_index: record_index + 2,
        identity_record_offset: 200,
        primary_identity,
        primary_identity_offset: 221,
        secondary: None,
        historical_edge_candidates: Vec::new(),
        historical_face_candidates: Vec::new(),
        resolved_edge_slot: None,
        next_record_index: record_index + 3,
        next_byte_offset: 229,
    }
}

pub(crate) fn body_recipe_reference(
    design_reference: u64,
    form: u32,
) -> cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeReference {
    cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeReference {
        design_reference,
        design_reference_offset: 25,
        form,
        form_offset: 33,
        candidate_faces: Vec::new(),
        preceding_candidate_faces: Vec::new(),
        preceding_body_slots: Vec::new(),
    }
}

pub(crate) fn body_recipe_operand_draft(
    stream: &str,
    scope_record_index: u32,
    record_index: u32,
) -> cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperandDraft {
    cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperandDraft {
        id: format!("{stream}:design-body-recipe-operand#{record_index}"),
        scope_record_index,
        owner:
            cadmpeg_f3d_native::records::topology::body_recipe::DesignOperandOwner::ScopeReference {
                scope_reference_ordinal: 0,
            },
        record_index,
        byte_offset: 0,
        class_tag: "312".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 56,
        context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 132,
        selector_tail: None,
        references: vec![body_recipe_reference(301, 33)],
        nested_record_index: u64::from(record_index + 3),
        nested_record_index_offset: 38,
        recipe_id: format!("{stream}:recipe#{record_index}"),
        resolved_face_slot: None,
        resolved_body_state_id: None,
        resolved_body_slot: None,
        resolved_body_face_slots: Vec::new(),
        next_record_index: record_index + 4,
        next_byte_offset: 300,
    }
}

pub(crate) fn located_members(
    members: &[u32],
    start_offset: u64,
) -> Vec<cadmpeg_f3d_native::records::identity::Located<u32>> {
    members
        .iter()
        .zip((start_offset..).step_by(11))
        .map(|(&value, offset)| cadmpeg_f3d_native::records::identity::Located { value, offset })
        .collect()
}

pub(crate) fn operand_group_draft(
    id: String,
    scope_record_index: u32,
    record_index: u32,
    members: Vec<cadmpeg_f3d_native::records::identity::Located<u32>>,
    operand_role: cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole,
) -> cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupDraft {
    cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupDraft {
        id,
        scope_record_index,
        scope_reference_ordinal: 0,
        record_index,
        byte_offset: 0,
        class_tag: "277".to_owned().try_into().unwrap(),
        members,
        lost_edge_references: Vec::new(),
        frame:
            cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupFrame::try_from(
                crate::test_support::operand_group_frame(0, 18),
            )
            .unwrap(),
        operand_role,
        role_offset: 0,
        paired_class_tag: "258".to_owned().try_into().unwrap(),
        paired_byte_offset: 0,
    }
}

fn merge_json(mut base: serde_json::Value, extra: &serde_json::Value) -> serde_json::Value {
    if let (Some(dst), Some(src)) = (base.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    base
}

pub(crate) fn edge_operand_with(
    id: &str,
    scope: u32,
    record: u32,
    class_tag: &str,
    recipe_id: &str,
    program: &[i32],
    extra: &serde_json::Value,
) -> cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand {
    let base = cadmpeg_core::json!({
        "id": id, "scope_record_index": scope, "scope_reference_ordinal": 0,
        "record_index": record, "byte_offset": 0, "class_tag": class_tag,
        "paired_byte_offset": 16, "paired_class_tag": "260",
        "recipe_record_index": record + 3, "recipe_record_byte_offset": 32,
        "recipe_id": recipe_id, "recipe_prefix_offset": 43, "recipe_prefix_bytes": "",
        "recipe_references": [], "recipe_program_offset": 0, "recipe_program": program,
        "next_record_index": record + 4, "next_byte_offset": 160
    });
    cadmpeg_core::serde_erase::json::from_value(merge_json(base, extra))
        .expect("edge operand fixture")
}

pub(crate) fn bounded_face_operand_with(
    id: &str,
    scope: u32,
    group: u32,
    record: u32,
    ordinal: u32,
    recipe_id: &str,
    extra: &serde_json::Value,
) -> cadmpeg_f3d_native::records::topology::face::DesignFaceOperand {
    let base = cadmpeg_core::json!({
        "id": id, "scope_record_index": scope, "scope_reference_ordinal": ordinal + 1,
        "group_record_index": group, "group_member_ordinal": ordinal,
        "record_index": record, "byte_offset": 0, "class_tag": "310",
        "paired_byte_offset": 16, "paired_class_tag": "259",
        "recipe_record_index": record + 3, "recipe_record_byte_offset": 32,
        "recipe_id": recipe_id, "recipe_prefix_offset": 43, "recipe_prefix_bytes": "",
        "recipe_references": [], "recipe_kind": "bounded_face",
        "recipe_program_offset": 0, "recipe_program": [0],
        "recipe_node_offsets": [], "recipe_nodes": [],
        "next_record_index": record + 4, "next_byte_offset": 160
    });
    cadmpeg_core::serde_erase::json::from_value(merge_json(base, extra))
        .expect("bounded face operand fixture")
}

pub(crate) fn two_side_leaf_face_operand(
    scope: u32,
    group: u32,
    recipe_id: &str,
    extra: &serde_json::Value,
) -> cadmpeg_f3d_native::records::topology::face::DesignFaceOperand {
    let side = cadmpeg_core::json!({
        "field_count": 1, "header_value": 0, "payload_entry_count": 0,
        "payload_prefix": [], "scalars": [], "entries": []
    });
    let leaf = cadmpeg_core::json!({
        "recipe_program": [0, -1, 1], "recipe_node_offsets": [0],
        "recipe_nodes": [{
            "byte_offset": 0, "end_byte_offset": 12, "program": [0, -1, 1],
            "recipe_structure": { "root": 0, "prelude": [0, 2], "sides": [side, side], "postlude": [] }
        }],
        "candidate_faces": ["f3d:brep:entity#10"]
    });
    bounded_face_operand_with(
        "f3d:test:face-operand#200",
        scope,
        group,
        200,
        0,
        recipe_id,
        &merge_json(leaf, extra),
    )
}

pub(crate) fn parameter_owner_wire(
    stream: &str,
    scope_record_index: u32,
    record_index: u32,
) -> cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
    cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
        id: format!("{stream}:design-parameter-owner#{record_index}"),
        byte_offset: 0,
        frame_length: 104,
        class_tag: "292".to_owned().try_into().unwrap(),
        record_index,
        scope_record_index,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(0.2).unwrap(),
        evaluated_value_offset: 40,
        parameter_record_index: record_index + 1,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: record_index + 2,
    }
}

pub(crate) fn sketch_point_draft(
    id: String,
    record_index: u32,
) -> cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
    cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
        id,
        record_index,
        owner_reference: None,
        geometry_group: None,
        class_tag: "256".to_owned().try_into().unwrap(),
        byte_offset: 0,
        coordinate_offset: 141,
        companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
            std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
            cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector0State0,
            Some(2),
            0.0,
        ),
        paired_reference: 0,
        coordinates: cadmpeg_ir::math::Point2::new(0.0, 0.0),
    }
}

pub(crate) fn segment_type(
    id: String,
    byte_offset: u64,
    type_guid: &str,
    version: u32,
    entities: Vec<u64>,
) -> cadmpeg_f3d_native::records::entity_header::SegmentType {
    cadmpeg_f3d_native::records::entity_header::SegmentType::try_new(
        id,
        cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
            byte_offset,
            ..design_type(type_guid, None, version, "Fusion", entities)
        },
    )
    .unwrap()
}
