// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;

use crate::design::geometry::ProfileGeometryWork;
use crate::design::sketches::{Sketch, SketchEntity};
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveEntry, DesignProfileCurveLoop, DesignProfileCurveSelection,
};
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;

use super::super::{
    bind_extrude_profile_selections, EntitySelectionPathResolution, ExtrudeBindInputs,
    ExtrudeProfileResolution, SketchCurveSelectionResolution,
};

pub(super) fn circle_region_scope(
    scope_idx: u32,
    op_idx: u32,
    region_idx: u32,
    curve_primary: u32,
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    let operand: DesignSketchProfileOperand =
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "scope_reference_ordinal": 0,
            "record_index": op_idx,
            "byte_offset": 10,
            "class_tag": "301",
            "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
            "asset_id_offset": 20,
            "entity_id": "0_42",
            "entity_suffix": 42,
            "entity_reference_offset": 100,
            "paired_class_tag": "259",
            "paired_byte_offset": 200,
            "region_selection": {
                "record_index": region_idx,
                "byte_offset": 300,
                "class_tag": "302",
                "region_count_offset": 336,
                "regions": [{
                    "member_count_offset": 340,
                    "members": [{
                        "kind": 3,
                        "kind_offset": 0,
                        "curve_primary_id": curve_primary,
                        "curve_primary_id_offset": 4,
                        "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0],
                        "incidence_words_offset": 8
                    }]
                }],
                "companion_class_tag": "260",
                "companion_byte_offset": 700
            }
        }))
        .unwrap();
    let mut scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        &format!("f3d:Design/BulkStream.dat:scope#{scope_idx}"),
        cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::Extrude(Some(
            cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope {
                extrude_profile: Some(operand),
                ..cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope::default()
            },
        )),
        scope_idx,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 124;
            draft.paired_byte_offset = 124;
        })
        .unwrap();
    scope
}

pub(super) fn bind_sketch_profiles(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    extrusions: &mut [crate::design::extrusions::Extrusion<'_>],
    sketches: &[Sketch],
    entities: &[SketchEntity],
    curves: &[SketchCurveIdentity],
    profile_work: &ProfileGeometryWork,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    bind_extrude_profile_selections(
        extrusions,
        &ExtrudeBindInputs {
            groups: &[],
            members: &[],
            sketches,
            curve_resolution: &SketchCurveSelectionResolution {
                groups: &crate::design::scope_members::ScopeGroups::of(&[]),
                paths: EntitySelectionPathResolution {
                    operands: Operands::held(&[]),
                    profile_curves: &[],
                    placements: &[],
                    curve_identities: curves,
                    sketches,
                    sketch_entities: entities,
                    spatial_sketches: &[],
                    spatial_sketch_entities: &[],
                },
            },
            resolution: ExtrudeProfileResolution {
                entities,
                spatial_sketches: &[],
                spatial_entities: &[],
                histories: &[],
                scope_histories: &ScopeHistories::default(),
                linear_tolerance: 1.0e-6,
                angular_tolerance: 1.0e-9,
                profile_work,
                ctx,
            },
        },
        &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
    )
    .unwrap()
}

pub(in crate::design::profile_select) fn loop_selection(
    record_index: u32,
    ordinal: u32,
    primaries: &[u64],
    outer: bool,
) -> DesignProfileCurveSelection {
    let mut selection = DesignProfileCurveSelection {
        id: format!("stream:profile-{record_index}"),
        scope_record_index: 7,
        group_record_index: 9,
        group_member_ordinal: ordinal,
        record_index,
        byte_offset: 100,
        owner_text: "42".into(),
        owner_text_offset: 200,
        sketch_scope_record_index: 7,
        sketch_scope_offset: 300,
        scope_sketch_containers: Vec::new(),
        identity_record_offset: 500,
        identity_end_offset: 0,
        lost_reference_records: Vec::new(),
        groups: vec![
            cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileRegionGroup {
                region: vec![DesignProfileCurveLoop {
                    outer,
                    entries: primaries
                        .iter()
                        .zip(0u64..)
                        .map(|(primary, index)| DesignProfileCurveEntry {
                            primary_id: *primary,
                            primary_id_offset: 588 + 40 * index,
                            secondary_id: 0,
                            entry_fields: [1, 1, 1],
                            assumed_kind: None,
                        })
                        .collect(),
                }],
                ..Default::default()
            },
        ],
    };
    selection.identity_end_offset = selection.lists_end().unwrap_or(0);
    selection
}
