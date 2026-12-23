// SPDX-License-Identifier: Apache-2.0
//! Validate Canvas and Decal image frames and their Design object joins.

use std::collections::HashSet;

use super::{design_stream, push_constant_finding, Ctx};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::{ids, records};
use cadmpeg_ir::report::check::{Check, Finding};

/// Validate Canvas scope and Design object joins.
pub(super) fn validate_canvas_images(ctx: &Ctx<'_, '_>, findings: &mut Vec<Finding>) {
    let native = ctx.native;
    let mut scope_bindings = HashSet::new();
    let mut geometry_records = HashSet::new();
    let geometry_entities = native
        .design_types
        .iter()
        .filter(|design_type| {
            matches!(
                design_type.module.as_str(),
                records::entity_header::DESIGN_MODULE_BODY
                    | records::entity_header::DESIGN_MODULE_GEOMETRY
                    | records::entity_header::DESIGN_MODULE_SKETCH
            )
        })
        .flat_map(|design_type| {
            let design_segment = ids::design_segment(design_type.id());
            design_type
                .entities
                .values()
                .map(move |suffix| (design_segment, *suffix))
        })
        .collect::<std::collections::HashSet<_>>();
    let component_entities = native
        .design_types
        .iter()
        .filter(|design_type| {
            matches!(
                design_type.module.as_str(),
                records::entity_header::DESIGN_MODULE_FUSION
                    | records::entity_header::DESIGN_MODULE_COMPONENT
            )
        })
        .flat_map(|design_type| {
            let design_segment = ids::design_segment(design_type.id());
            design_type
                .entities
                .values()
                .map(move |suffix| (design_segment, *suffix))
        })
        .collect::<std::collections::HashSet<_>>();
    for image in &native.design_canvas_images {
        let native_stream = design_stream(&image.id);
        let design_segment = ids::design_segment(&image.id);
        let scope = ctx
            .scopes_by_index
            .get(&(native_stream, image.scope_record_index));
        let scope_valid = scope.is_some_and(|scope| {
            scope.kind() == crate::records::feature::scope::DesignFeatureKind::Canvas
        });
        let scope_unique = if scope_valid {
            scope_bindings.insert((native_stream, image.scope_record_index))
        } else {
            false
        };
        let geometry_unique = if scope_unique {
            geometry_records.insert((native_stream, image.geometry().record_index()))
        } else {
            false
        };
        let valid = scope_valid
            && scope_unique
            && geometry_unique
            && scope.is_some_and(|scope| scope.byte_offset() == image.scope_byte_offset())
            && image.plane_entity_suffix.is_none_or(|suffix| {
                geometry_entities.contains(&(design_segment, u64::from(suffix)))
            })
            && component_entities
                .contains(&(design_segment, u64::from(image.component_entity_suffix)));
        if !valid {
            push_constant_finding(
                findings,
                Check::NativeLinks,
                "Fusion Canvas image has an invalid frame or Design object join",
                Some(image.id.clone()),
            );
        }
    }
}

/// Validate Decal native and neutral object joins.
pub(super) fn validate_decal_images(ctx: &Ctx<'_, '_>, findings: &mut Vec<Finding>) {
    const TARGET_ROLE: DesignOperandRole = DesignOperandRole::BODIES_A;
    let mut scope_bindings = HashSet::new();
    let mut asset_records = HashSet::new();
    let fusion_entities = ctx
        .native
        .design_types
        .iter()
        .filter(|design_type| design_type.module == records::entity_header::DESIGN_MODULE_FUSION)
        .flat_map(|design_type| {
            let segment = ids::design_segment(design_type.id());
            design_type
                .entities
                .values()
                .map(move |suffix| (segment, *suffix))
        })
        .collect::<std::collections::HashSet<_>>();
    for image in &ctx.native.design_decal_images {
        let native_stream = design_stream(&image.id);
        let design_segment = ids::design_segment(&image.id);
        let scope = ctx
            .scopes_by_index
            .get(&(native_stream, image.scope_record_index()));
        let group = ctx
            .operand_groups_by_index
            .get(&(native_stream, image.target_group_record_index));
        let scope_valid = scope.is_some_and(|scope| {
            scope.kind() == crate::records::feature::scope::DesignFeatureKind::Decal
        });
        let scope_unique = if scope_valid {
            scope_bindings.insert((native_stream, image.scope_record_index()))
        } else {
            false
        };
        let asset_unique = if scope_unique {
            asset_records.insert((native_stream, image.asset.record_index()))
        } else {
            false
        };
        let valid = scope_valid
            && scope_unique
            && asset_unique
            && scope.is_some_and(|scope| scope.byte_offset() == image.scope_byte_offset())
            && fusion_entities.contains(&(design_segment, u64::from(image.asset.entity_suffix())))
            && group.is_some_and(|group| {
                group.scope_record_index == image.scope_record_index()
                    && group.role() == TARGET_ROLE
            });
        if !valid {
            push_constant_finding(
                findings,
                Check::NativeLinks,
                "Fusion Decal image has an invalid frame or Design object join",
                Some(image.id.clone()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::F3dNative;
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::identity::ReferenceRun;

    fn registered_type(module: &str, suffix: u64, offset: u64) -> SegmentType {
        SegmentType::try_new(
            format!("f3d:Design/MetaStream.dat:design-type#{offset}"),
            SegmentTypeData {
                byte_offset: offset,
                type_guid: "11111111-2222-3333-4444-555555555555"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                type_guid_offset: offset + 4,
                base_type_guid: BaseTypeGuid::Absent,
                version: 1,
                version_offset: offset + 44,
                module: module.into(),
                entities: ReferenceRun::unlocated(vec![suffix]),
            },
        )
        .unwrap()
    }

    #[test]
    fn canvas_support_accepts_sketch_objects_and_checks_object_joins() {
        for (module, registered, accepted) in [
            ("Body", true, true),
            ("Geometry", true, true),
            ("MSketch", true, true),
            ("Fusion", true, false),
            ("MSketch", false, false),
        ] {
            let mut image = crate::test_support::canvas::canvas_image_fixture();
            image.id = "f3d:Design/BulkStream.dat:canvas#0".into();
            let mut draft = DesignParameterScope::empty(
                "f3d:Design/BulkStream.dat:design-parameter-scope#103",
                DesignFeatureKind::Canvas,
                image.scope_record_index,
            )
            .into_draft();
            draft.byte_offset = image.scope_byte_offset();
            draft.reference_count_offset += draft.byte_offset;
            let scope = DesignParameterScope::try_new(draft.with_fixture_layout()).unwrap();
            let mut native = F3dNative {
                design_canvas_images: vec![image],
                design_parameter_scopes: vec![scope],
                design_types: vec![registered_type("Fusion", 201, 100)],
                ..Default::default()
            };
            if registered {
                native.design_types.push(registered_type(module, 200, 200));
            }
            crate::test_support::with_decode_context(|decode| {
                let ir = cadmpeg_ir::examples::unit_cube().unwrap();
                let ctx = Ctx::new(
                    &ir,
                    &native,
                    decode,
                    cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                );
                let mut findings = Vec::new();
                validate_canvas_images(&ctx, &mut findings);
                assert_eq!(
                    findings.is_empty(),
                    accepted,
                    "{module}, registered={registered}"
                );
            });
        }
    }
}
