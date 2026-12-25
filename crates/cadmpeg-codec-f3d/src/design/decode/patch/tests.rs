// SPDX-License-Identifier: Apache-2.0
use super::surface_patch_normal;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::feature::surface_ops::{
    DesignPatchContinuity, DesignSurfacePatchBoundary, DesignSurfacePatchNormalState,
};
use cadmpeg_f3d_native::records::identity::Located;

const PATCH_GUID: &str = "BF77AE1A-E8F6-43AB-A325-A2C984AF1C6B";

#[test]
fn source_normal_prefixes_require_the_semantic_version_and_bounded_boolean() {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#353",
        DesignFeatureKind::SurfacePatch,
        353,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = 17;
            draft.reference_count_offset = 26;
            draft.paired_byte_offset = 145;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    for (hex, flag) in [
        (
            "030000003333336101000000000000000000000001000000000000000000000004000000",
            false,
        ),
        (
            "030000003332376101000000000000000000000001000000000000000000000104000000",
            true,
        ),
    ] {
        let raw: cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>> =
            json::from_value(cadmpeg_core::json!(hex)).unwrap();
        assert_eq!(raw.len(), 36);
        let mut bytes = vec![0; 145];
        bytes[17..53].copy_from_slice(&raw);
        let normal = surface_patch_normal(&bytes, &scope, Some((PATCH_GUID, 7)));
        assert_eq!(
            normal,
            Some(DesignSurfacePatchNormalState::Explicit {
                reversed: Located {
                    value: flag,
                    offset: 48
                }
            })
        );
        for version in [1, 5, 6] {
            assert_eq!(
                surface_patch_normal(&bytes, &scope, Some((PATCH_GUID, version))),
                None
            );
        }
        assert_eq!(
            surface_patch_normal(
                &bytes,
                &scope,
                Some(("00000000-0000-0000-0000-000000000000", 7))
            ),
            Some(DesignSurfacePatchNormalState::Unsupported)
        );
        assert_eq!(
            surface_patch_normal(&bytes, &scope, None),
            Some(DesignSurfacePatchNormalState::Unsupported)
        );
        for version in [0, 2, 3, 4, 8] {
            assert_eq!(
                surface_patch_normal(&bytes, &scope, Some((PATCH_GUID, version))),
                Some(DesignSurfacePatchNormalState::Unsupported)
            );
        }
        for (at, value) in [(48, 2), (49, 3)] {
            let mut invalid = bytes.clone();
            invalid[at] = value;
            assert_eq!(
                surface_patch_normal(&invalid, &scope, Some((PATCH_GUID, 7))),
                Some(DesignSurfacePatchNormalState::Unsupported)
            );
        }
        assert_eq!(
            surface_patch_normal(&bytes[..52], &scope, Some((PATCH_GUID, 7))),
            Some(DesignSurfacePatchNormalState::Unsupported)
        );
        let other = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:scope#353",
            DesignFeatureKind::Sketch,
            353,
        )
        .unwrap();
        assert_eq!(
            surface_patch_normal(&bytes, &other, Some((PATCH_GUID, 7))),
            None
        );
    }
}

#[test]
fn native_normal_state_composes_with_boundaries_and_validates_its_owner_and_offset() {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#353",
        DesignFeatureKind::SurfacePatch,
        353,
    )
    .unwrap();
    if let DesignScopePayloadMut::SurfacePatch(patch) = scope.payload_mut() {
        patch.normal = Some(DesignSurfacePatchNormalState::Explicit {
            reversed: Located {
                value: true,
                offset: 31,
            },
        });
        patch.boundaries.push(DesignSurfacePatchBoundary {
            scope_reference_ordinal: 0,
            record_index: 360,
            is_seed_selection: false,
            continuity: DesignPatchContinuity::Tangent,
            flip: 2,
            scale: crate::test_support::real(-1.0),
            model_reference: 353,
        });
    }
    let wire = cadmpeg_f3d_native::native::parameter_scope_to_json_value(&scope).unwrap();
    assert_eq!(
        cadmpeg_f3d_native::native::parameter_scope_from_json_value(wire.clone()).unwrap(),
        scope
    );
    for field in ["kind", "surface_patch_normal"] {
        let mut invalid = wire.clone();
        invalid[field] = if field == "kind" {
            cadmpeg_core::json!("Sketch")
        } else {
            serde_json::Value::Null
        };
        assert!(cadmpeg_f3d_native::native::parameter_scope_from_json_value(invalid).is_err());
    }
    let mut invalid = wire;
    invalid["surface_patch_normal"]["reversed"]["offset"] = cadmpeg_core::json!(32);
    assert!(cadmpeg_f3d_native::native::parameter_scope_from_json_value(invalid).is_err());
}
