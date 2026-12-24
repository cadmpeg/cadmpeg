// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::assembly::DesignAssemblyAlignment;
use crate::records::feature::motion_link::DesignLinkedRotations;
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::feature::scope_joint::{Operand, OperandContainer};
use crate::records::identity::Located;
use cadmpeg_ir::scalar::PositiveReal;

#[test]
fn motion_link_binds_the_projected_revolute_joints_in_record_order() {
    let [first, second] = [
        DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#100",
            DesignFeatureKind::AsBuilt,
            24,
        ),
        DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#500",
            DesignFeatureKind::AsBuilt,
            31,
        ),
    ];
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1200",
        DesignFeatureKind::MotionLink,
        36,
    );
    let DesignScopePayloadMut::MotionLink(slot) = scope.payload_mut() else {
        panic!("MotionLink scope");
    };
    *slot = Some(DesignLinkedRotations {
        joints: [30, 23],
        angles: [0.5, 1.25].map(|value| PositiveReal::new(value).unwrap()),
    });
    let [first_id, second_id, coupling_id] =
        [&first, &second, &scope].map(neutral_assembly_joint_id);
    let hinge = |id: cadmpeg_ir::products::JointId, name| ScopeJoint {
        form: JointForm::Motion(ScopeMotion {
            kind: JointMotion::Revolute { axis: FrameAxis::Z },
            offset: [0.0, 0.0, 4.0].map(|value| FiniteReal::new(value).unwrap()),
            ..ScopeMotion::RIGID
        }),
        ..ScopeJoint::fixed(
            id.as_str(),
            "",
            [name, "support"].map(|object: &str| Operand::root(object.to_owned(), Vec::new())),
        )
    };
    let mut joints = BTreeMap::from([
        (
            first_id.as_str().to_owned(),
            hinge(first_id.clone(), "first gear"),
        ),
        (
            second_id.as_str().to_owned(),
            hinge(second_id.clone(), "second gear"),
        ),
    ]);
    let motions = [23, 30].map(|index| DesignJointMotion {
        id: format!("f3d:Design/BulkStream.dat:design-joint-motion#{index}"),
        activation: None,
        joint_record_index: index,
        joint_byte_offset: 0,
        motion_record_index: index + 100,
        motion_byte_offset: 0,
        freedoms: vec![Located {
            value: ROTATE_Z,
            offset: 0,
        }],
        entry_words: Vec::new(),
        lanes: Vec::new(),
        lanes_malformed: false,
        instances: Vec::new(),
        limits: None,
    });
    let scopes = [first, second, scope];
    let paths = LocalOccurrencePaths::default();
    assert_eq!(project(&scopes, &motions[..1], &paths, &mut joints), (0, 1));
    let mut unresolved = joints.clone();
    unresolved.get_mut(first_id.as_str()).unwrap().connectors[1]
        .operand
        .container = OperandContainer::Occurrence {
        occurrence: cadmpeg_ir::ids::OccurrenceId::mint("test:model:occurrence#missing").unwrap(),
        occurrence_path: Vec::new(),
    };
    assert_eq!(project(&scopes, &motions, &paths, &mut unresolved), (0, 1));
    assert_eq!(project(&scopes, &motions, &paths, &mut joints), (1, 0));
    let coupling = &joints[coupling_id.as_str()];
    let JointForm::Gears {
        ratio,
        joints: coupled,
    } = &coupling.form
    else {
        panic!("gear coupling");
    };
    assert_eq!(coupled, &[second_id.clone(), first_id.clone()]);
    assert!((ratio.get() - 2.5).abs() < f64::EPSILON);
    assert_eq!(
        coupling.connectors.each_ref(),
        [
            &joints[second_id.as_str()].connectors[0],
            &joints[first_id.as_str()].connectors[0],
        ]
    );
    assert_eq!(coupling.scope, scopes[2].id);

    let [first, second, scope] = scopes;
    let mut separate = DesignParameterScope::empty(&first.id, DesignFeatureKind::Assemble, 90);
    let mut alignment = DesignAssemblyAlignment::try_new(0.0, [0.0; 3], Vec::new(), None).unwrap();
    alignment.joint_reference = Some(Located {
        value: 23,
        offset: 0,
    });
    if let DesignScopePayloadMut::Assemble(slot) = separate.payload_mut() {
        *slot = Some(alignment);
    }
    joints.remove(coupling_id.as_str());
    let separate_id = neutral_assembly_joint_id(&separate);
    let mut joint = joints.remove(first_id.as_str()).unwrap();
    joint.id = separate_id.clone();
    joints.insert(separate_id.as_str().to_owned(), joint);
    let mut scopes = [separate, second, scope];
    assert_eq!(project(&scopes, &motions, &paths, &mut joints), (1, 0));
    joints.remove(coupling_id.as_str());
    scopes[0].assembly_alignment_mut().unwrap().joint_reference = None;
    assert_eq!(project(&scopes, &motions, &paths, &mut joints), (0, 1));
}
