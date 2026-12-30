// SPDX-License-Identifier: Apache-2.0
//! The joint sides whose operand path names the document root (f3d
//! §3.1, "Assembly operands").

use cadmpeg_f3d_native::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
    DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, DesignAssemblyOperandQualifier,
    TYPED_OCCURRENCE_PATH_TYPE_GUID,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::feature::scope_joint::{Connector, OperandContainer};
use cadmpeg_f3d_native::records::identity::Located;

const ROOT_KEY: &str = "00000000-0000-0000-0000-000000000000";
const PART_KEY: &str = "11111111-1111-1111-1111-11111111111a";
const IDENTITY: &str = "22222222-2222-2222-2222-22222222222b";
const ORIGIN: u32 = 80;
const PLACEMENT: u32 = 90;

/// The rows of a frame at `x` centimetres along the x axis.
fn at(x: f64) -> [[f64; 4]; 4] {
    [
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn path(record_index: u32, key: &str, identities: u64) -> DesignAssemblyOperandQualifier {
    let path = DesignAssemblyOperandPath::try_new_typed(
        DesignAssemblyOperandPathLink {
            locator_reference_offset: 0,
            locator_record_index: record_index - 1,
            locator_class_tag: "337".to_owned().try_into().unwrap(),
            locator_byte_offset: 0,
            locator_scope_reference_offset: 0,
            wrapper_record_index: record_index + 1,
            wrapper_reference_offset: 0,
            wrapper_class_tag: "341".to_owned().try_into().unwrap(),
            wrapper_byte_offset: 0,
            path_reference_offset: 0,
        },
        record_index,
        "384".to_owned().try_into().unwrap(),
        Some(
            TYPED_OCCURRENCE_PATH_TYPE_GUID
                .to_owned()
                .try_into()
                .unwrap(),
        ),
        100,
        vec![Located {
            value: key.to_owned().try_into().unwrap(),
            offset: 200,
        }],
        (0..identities)
            .map(|ordinal| Located {
                value: IDENTITY.to_owned().try_into().unwrap(),
                offset: 300 + ordinal,
            })
            .collect(),
    )
    .unwrap();
    DesignAssemblyOperandQualifier::OccurrencePath { path }
}

/// A joint whose sides are at `x` centimetres and name `references`. The
/// first side's path names the document root and the second side's a part.
fn joint_scope(references: [u32; 2], x: f64) -> DesignParameterScope {
    let frames = references.map(|reference_record_index| DesignAssemblyOperandFrame {
        reference_record_index,
        reference_offset: 0,
        transform: at(x).try_into().unwrap(),
        transform_offset: 0,
    });
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#3",
        DesignFeatureKind::Assemble,
        3,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.payload = DesignScopePayload::Assemble(Some(
                DesignAssemblyAlignment::try_new(
                    0.0,
                    [0.0; 3],
                    Vec::new(),
                    Some(DesignAssemblyAlignmentForm::qualified(
                        frames,
                        [path(11, ROOT_KEY, 2), path(21, PART_KEY, 4)],
                    )),
                )
                .unwrap(),
            ));
        })
        .unwrap();
    scope
}

fn origin_scope(id: u32, x: f64) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("f3d:Design/BulkStream.dat:joint-origin#{id}"),
        DesignFeatureKind::JointOrigin,
        ORIGIN,
    )
    .unwrap();
    scope.with_joint_origin_transform(at(x).try_into().unwrap());
    scope
}

fn feature(scope: &DesignParameterScope) -> String {
    crate::record_ids::neutral_feature_id(scope)
        .as_str()
        .to_owned()
}

fn connectors(scopes: &[DesignParameterScope]) -> [Connector; 2] {
    let projection = crate::design::assembly::project_assembly_joints(
        scopes,
        &[],
        &crate::design::components::ComponentInserts::default(),
        &[],
    );
    let [joint] = projection.joints.as_slice() else {
        panic!("one joint: {projection:?}")
    };
    joint.connectors.clone()
}

#[test]
fn a_root_side_names_the_joint_origin_of_its_connector_reference() {
    let origin = origin_scope(1, 2.0);
    let [root, part] = connectors(&[origin.clone(), joint_scope([ORIGIN, PLACEMENT], 2.0)]);
    assert_eq!(root.operand.container, OperandContainer::Root);
    assert_eq!(root.joint_origin, Some(feature(&origin)));
    assert!(root.operand.subelements.is_empty());
    assert_eq!(part.joint_origin, None);
    assert!(matches!(
        part.operand.container,
        OperandContainer::External { .. }
    ));
    assert_eq!(part.operand.object, PART_KEY);
}

#[test]
fn a_side_with_a_part_path_keeps_its_path_when_it_names_a_joint_origin() {
    let origin = origin_scope(1, 2.0);
    let [root, part] = connectors(&[origin, joint_scope([PLACEMENT, ORIGIN], 2.0)]);
    assert_eq!(root.operand.object, ROOT_KEY);
    assert_eq!((root.joint_origin, part.joint_origin), (None, None));
    assert!(matches!(
        part.operand.container,
        OperandContainer::External { .. }
    ));
    assert_eq!(part.operand.object, PART_KEY);
}

#[test]
fn a_root_side_with_two_joint_origins_at_its_reference_stays_native() {
    let [root, _] = connectors(&[
        origin_scope(1, 2.0),
        origin_scope(2, 2.0),
        joint_scope([ORIGIN, PLACEMENT], 2.0),
    ]);
    assert_eq!(root.operand.container, OperandContainer::Root);
    assert_eq!(root.operand.object, ROOT_KEY);
    assert_eq!(root.joint_origin, None);
}

#[test]
fn a_root_side_of_a_joint_origin_without_a_read_frame_stays_native() {
    let origin = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:joint-origin#1",
        DesignFeatureKind::JointOrigin,
        ORIGIN,
    )
    .unwrap();
    let [root, _] = connectors(&[origin, joint_scope([ORIGIN, PLACEMENT], 2.0)]);
    assert_eq!(root.operand.object, ROOT_KEY);
    assert_eq!(root.joint_origin, None);
}

#[test]
fn a_root_side_keeps_the_frame_of_its_own_state_when_the_joint_origin_moved_later() {
    let origin = origin_scope(1, 5.0);
    let [root, _] = connectors(&[origin.clone(), joint_scope([ORIGIN, PLACEMENT], 2.0)]);
    assert_eq!(root.joint_origin, Some(feature(&origin)));
    assert!((root.frame.rows()[0][3] - 20.0).abs() < 1e-12);
}
