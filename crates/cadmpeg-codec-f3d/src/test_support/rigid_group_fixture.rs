// SPDX-License-Identifier: Apache-2.0
//! The scope of a rigid group.

use cadmpeg_ir::transform::Transform;

use cadmpeg_f3d_native::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
    DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, DesignAssemblyOperandQualifier,
    DesignQualifiedAssemblyOperand, TYPED_OCCURRENCE_PATH_TYPE_GUID,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload, DesignScopeTailFlags,
};
use cadmpeg_f3d_native::records::identity::Located;

const COMP_GUID: &str = "11111111-1111-4111-8111-111111111111";

pub(crate) fn rigid_scope(id: &str, flags: Option<DesignScopeTailFlags>) -> DesignParameterScope {
    let qualifier = |locator: u32| {
        let link = DesignAssemblyOperandPathLink {
            locator_reference_offset: 0,
            locator_record_index: locator,
            locator_class_tag: "337".to_owned().try_into().unwrap(),
            locator_byte_offset: 0,
            locator_scope_reference_offset: 0,
            wrapper_record_index: locator + 3,
            wrapper_reference_offset: 0,
            wrapper_class_tag: "341".to_owned().try_into().unwrap(),
            wrapper_byte_offset: 0,
            path_reference_offset: 0,
        };
        let path = DesignAssemblyOperandPath::try_new_typed(
            link,
            locator + 1,
            "384".to_owned().try_into().unwrap(),
            Some(
                TYPED_OCCURRENCE_PATH_TYPE_GUID
                    .to_owned()
                    .try_into()
                    .unwrap(),
            ),
            100,
            vec![Located {
                value: COMP_GUID.to_owned().try_into().unwrap(),
                offset: 200,
            }],
            (0..4)
                .map(|idx| Located {
                    value: COMP_GUID.to_owned().try_into().unwrap(),
                    offset: 250 + idx * 50,
                })
                .collect(),
        )
        .unwrap();
        DesignAssemblyOperandQualifier::OccurrencePath { path }
    };
    let frame = |index| DesignAssemblyOperandFrame {
        reference_record_index: index,
        reference_offset: 0,
        transform: Transform::identity().rows().try_into().unwrap(),
        transform_offset: 0,
    };
    let mut scope = DesignParameterScope::try_empty(id, DesignFeatureKind::Assemble, 100).unwrap();
    scope
        .try_edit(|draft| {
            crate::design::test_support::lengthen_scope_frame(draft, 268);
            draft.reference_count_offset = 164;
            draft.feature_ordinal_offset = 192;
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(Vec::new());
            draft.layout_fixture_references();
            let alignment = DesignAssemblyAlignment::try_new(
                0.0,
                [0.0; 3],
                Vec::new(),
                Some(DesignAssemblyAlignmentForm::qualified(
                    [frame(30), frame(40)],
                    [qualifier(30), qualifier(40)],
                )),
            )
            .unwrap()
            .with_additional_members(vec![DesignQualifiedAssemblyOperand {
                qualifier: qualifier(50),
                frame: frame(50),
            }])
            .unwrap();
            draft.payload = DesignScopePayload::AsBuilt(Some(alignment));
        })
        .unwrap();
    scope.tail_flags = flags;
    assert!(crate::design::assembly::rigid_as_built_scope(&scope));
    scope
}
