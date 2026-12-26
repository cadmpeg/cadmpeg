// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignment;
use cadmpeg_f3d_native::records::feature::motion_link::DesignLinkedMotions;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::feature::scope_joint::{Operand, OperandContainer};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};

#[test]
fn motion_link_binds_the_projected_revolute_joints_in_record_order() {
    let [first, second] = [
        DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#100",
            DesignFeatureKind::AsBuilt,
            24,
        )
        .unwrap(),
        DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#500",
            DesignFeatureKind::AsBuilt,
            31,
        )
        .unwrap(),
    ];
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1200",
        DesignFeatureKind::MotionLink,
        36,
    )
    .unwrap();
    let DesignScopePayloadMut::MotionLink(slot) = scope.payload_mut() else {
        panic!("MotionLink scope");
    };
    *slot = Some(DesignLinkedMotions {
        joints: [30, 23],
        freedoms: [ROTATE_Z; 2],
        values: [0.5, 1.25].map(|value| PositiveReal::new(value).unwrap()),
        reversed: false,
    });
    let [first_id, second_id, coupling_id] =
        [&first, &second, &scope].map(neutral_assembly_joint_id);
    let hinge = |id: cadmpeg_ir::products::JointId, name| ScopeJoint {
        form: JointForm::Motion(ScopeMotion {
            kind: JointMotion::Revolute { axis: FrameAxis::Z },
            offset: [0.0, 0.0, 4.0].map(|value| FiniteReal::new(value).unwrap()),
            ..ScopeMotion::RIGID
        }),
        ..ScopeJoint::try_fixed(
            id.as_str(),
            "",
            [name, "support"].map(|object: &str| Operand::root(object.to_owned(), Vec::new())),
        )
        .unwrap()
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
    let link = "f3d:Design/BulkStream.dat:design-parameter-scope#1200";
    let (linked, native) = ((vec![link], Vec::new()), (Vec::new(), vec![link]));
    assert_eq!(project(&scopes, &motions[..1], &paths, &mut joints), native);
    let mut unresolved = joints.clone();
    unresolved.get_mut(first_id.as_str()).unwrap().connectors[1]
        .operand
        .container = OperandContainer::Occurrence {
        occurrence: cadmpeg_ir::ids::OccurrenceId::mint("test:model:occurrence#missing").unwrap(),
        occurrence_path: Vec::new(),
    };
    assert_eq!(project(&scopes, &motions, &paths, &mut unresolved), native);
    assert_eq!(project(&scopes, &motions, &paths, &mut joints), linked);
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
    let mut separate =
        DesignParameterScope::try_empty(&first.id, DesignFeatureKind::Assemble, 90).unwrap();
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
    assert_eq!(project(&scopes, &motions, &paths, &mut joints), linked);
    joints.remove(coupling_id.as_str());
    scopes[0].assembly_alignment_mut().unwrap().joint_reference = None;
    assert_eq!(project(&scopes, &motions, &paths, &mut joints), native);
}

#[test]
fn a_motion_link_of_a_revolute_joint_and_a_slider_is_a_rack_and_pinion() {
    const REVOLUTE: u32 = 23;
    const SLIDER: u32 = 30;
    let project_link = |joints: [u32; 2], freedoms: [u32; 2], stored: [u32; 2]| {
        let scopes = [REVOLUTE, SLIDER].map(|joint| {
            DesignParameterScope::try_empty(
                &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{joint}00"),
                DesignFeatureKind::AsBuilt,
                joint + 1,
            )
            .unwrap()
        });
        let ids = scopes.each_ref().map(neutral_assembly_joint_id);
        let [revolute, slider] = scopes;
        let mut link = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#9000",
            DesignFeatureKind::MotionLink,
            36,
        )
        .unwrap();
        if let DesignScopePayloadMut::MotionLink(slot) = link.payload_mut() {
            *slot = Some(DesignLinkedMotions {
                joints,
                freedoms,
                values: freedoms.map(|freedom| {
                    PositiveReal::new(if freedom == ROTATE_Z { 0.5 } else { 0.25 }).unwrap()
                }),
                reversed: true,
            });
        }
        let form = |freedom: u32| {
            let axis = FrameAxis::Z;
            JointForm::Motion(ScopeMotion {
                kind: if freedom == ROTATE_Z {
                    JointMotion::Revolute { axis }
                } else {
                    JointMotion::Slider { axis }
                },
                ..ScopeMotion::RIGID
            })
        };
        let mut joints = BTreeMap::new();
        for (id, freedom) in ids.iter().zip(stored) {
            let joint = ScopeJoint {
                form: form(freedom),
                ..ScopeJoint::try_fixed(
                    id.as_str(),
                    "",
                    ["part", "support"].map(|object| Operand::root(object.to_owned(), Vec::new())),
                )
                .unwrap()
            };
            joints.insert(id.as_str().to_owned(), joint);
        }
        let motions =
            [(REVOLUTE, stored[0]), (SLIDER, stored[1])].map(|(index, value)| DesignJointMotion {
                id: format!("f3d:Design/BulkStream.dat:design-joint-motion#{index}"),
                activation: None,
                joint_record_index: index,
                joint_byte_offset: 0,
                motion_record_index: index + 100,
                motion_byte_offset: 0,
                freedoms: vec![Located { value, offset: 0 }],
                entry_words: Vec::new(),
                lanes: Vec::new(),
                lanes_malformed: false,
                instances: Vec::new(),
                limits: None,
            });
        let coupling = neutral_assembly_joint_id(&link);
        let links = [revolute, slider, link];
        let counts = project(
            &links,
            &motions,
            &LocalOccurrencePaths::default(),
            &mut joints,
        );
        let counts = (counts.0.len(), counts.1.len());
        (counts, joints.remove(coupling.as_str()), ids)
    };
    for (joints, freedoms) in [
        ([REVOLUTE, SLIDER], [ROTATE_Z, SLIDE_Z]),
        ([SLIDER, REVOLUTE], [SLIDE_Z, ROTATE_Z]),
    ] {
        let (counts, coupling, ids) = project_link(joints, freedoms, [ROTATE_Z, SLIDE_Z]);
        assert_eq!(counts, (1, 0));
        let JointForm::RackPinion { ratio, joints } = coupling.expect("the coupling").form else {
            panic!("a rack and pinion")
        };
        assert!((ratio.get() + 0.2).abs() < 1e-12, "{ratio:?}");
        assert_eq!(joints, ids);
    }
    let (counts, coupling, _) =
        project_link([REVOLUTE, SLIDER], [ROTATE_Z, SLIDE_Z], [ROTATE_Z; 2]);
    assert_eq!((counts, coupling), ((0, 1), None));
    let (counts, coupling, _) = project_link([REVOLUTE, SLIDER], [SLIDE_Z; 2], [SLIDE_Z; 2]);
    assert_eq!((counts, coupling), ((0, 1), None));
}
