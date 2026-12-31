// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_test_support::design::bare_feature;

use crate::test_support::component_occurrence;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::joint_motion::{DesignJointLimitLanes, DesignJointRest};
use cadmpeg_f3d_native::records::identity::Located;

mod limit_coordinates;
mod slots;

const ZERO_GUID: &str = "00000000-0000-0000-0000-000000000000";

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

fn scope(ordinal: u32) -> String {
    format!("{STREAM}:design-parameter-scope#{ordinal}")
}

fn occurrence(name: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("f3d:model:occurrence#{name}")).unwrap()
}

fn definition(name: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("f3d:model:product-definition#{name}")).unwrap()
}

const CARRIED: &str = "e1ac1a2e-15ee-4bb1-b9ab-1f1b3ec6ad54";

fn carrier() -> DesignComponentOccurrence {
    component_occurrence(STREAM, 40, 159, CARRIED)
}

struct Model {
    definitions: Vec<ProductDefinition>,
    occurrences: Vec<Occurrence>,
}

impl Model {
    fn new() -> Self {
        let mut root = ProductDefinition::new(
            definition("root"),
            Storage::File {
                document: ExternalDocument::default(),
                source: None,
            },
        );
        root.occurrences = vec![occurrence("a"), occurrence("b")];
        let mut part_a = ProductDefinition::new(definition("part-a"), Storage::Embedded);
        part_a.occurrences = vec![occurrence("c")];
        let part_b = ProductDefinition::new(definition("part-b"), Storage::Embedded);
        let part_c = ProductDefinition::new(definition("part-c"), Storage::Embedded);
        let mut unplaced = ProductDefinition::new(definition("unplaced"), Storage::Embedded);
        unplaced.occurrences = vec![occurrence("d")];
        let placed = Some(Transform::identity());
        Self {
            definitions: vec![root, part_a, part_b, part_c, unplaced],
            occurrences: vec![
                Occurrence::new(occurrence("a"), definition("part-a"), placed),
                Occurrence::new(occurrence("b"), definition("part-b"), placed),
                {
                    let mut c = Occurrence::new(occurrence("c"), definition("part-c"), placed);
                    c.native_ref = cadmpeg_ir::native::native_record_id(carrier().id);
                    c
                },
                Occurrence::new(occurrence("d"), definition("part-b"), None),
            ],
        }
    }
}

fn frame(rows: [[f64; 4]; 3]) -> Transform {
    Transform::affine(rows).unwrap()
}

const STORED: [[f64; 4]; 3] = [
    [1.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0, 2.0],
    [0.0, 0.0, 1.0, 3.0],
];

const TURNED: [[f64; 4]; 3] = [
    [1.0, 0.0, 0.0, 1.0],
    [0.0, 0.0, 1.0, 2.0],
    [0.0, -1.0, 0.0, 3.0],
];

fn connector(operand: Operand, rows: [[f64; 4]; 3]) -> Connector {
    Connector {
        operand,
        frame: frame(rows),
        member_root: None,
        origin: None,
        joint_origin: None,
    }
}

fn revolute() -> JointForm {
    JointForm::Motion(ScopeMotion {
        kind: JointMotion::Revolute { axis: FrameAxis::Z },
        ..ScopeMotion::RIGID
    })
}

fn joint(name: &str, ordinal: u32, form: JointForm, connectors: [Connector; 2]) -> ScopeJoint {
    ScopeJoint {
        id: JointId::mint(joint_id(name)).unwrap(),
        scope: scope(ordinal),
        form,
        connectors,
        sense: None,
        refused: false,
    }
}

fn design(key: &str, operation: FeatureOperation) -> Feature {
    bare_feature(
        FeatureId::mint(format!("f3d:model:feature#{key}")).unwrap(),
        operation,
    )
}

fn unresolved(key: &str, joint: &ScopeJoint) -> Feature {
    Feature {
        native_ref: cadmpeg_ir::native::native_record_id(joint.scope.clone()),
        ..design(key, FeatureOperation::unresolved(OperationFamily::Joint))
    }
}

fn motion(ordinal: u32, codes: &[u32], lanes: Option<DesignJointLimitLanes>) -> DesignJointMotion {
    DesignJointMotion {
        id: format!("{STREAM}:design-joint-motion#{ordinal}"),
        activation: None,
        joint_record_index: ordinal - 1,
        joint_byte_offset: 0,
        motion_record_index: ordinal + 1,
        motion_byte_offset: 0,
        freedoms: codes
            .iter()
            .map(|&value| Located { value, offset: 0 })
            .collect(),
        entry_words: Vec::new(),
        lanes: Vec::new(),
        lanes_malformed: false,
        instances: Vec::new(),
        limits: lanes,
    }
}

fn lanes(
    flags: (u8, u8),
    minimum: f64,
    maximum: f64,
    rest: Option<(u8, f64)>,
) -> DesignJointLimitLanes {
    DesignJointLimitLanes {
        flags_offset: 0,
        first_flag: flags.0,
        second_flag: flags.1,
        maximum,
        minimum,
        values_offset: 0,
        rest: rest.map(|(flag, value)| DesignJointRest { flag, value }),
        rest_malformed: false,
    }
}

fn finite(value: f64) -> FiniteReal {
    FiniteReal::new(value).unwrap()
}

fn restate(
    features: &mut [Feature],
    joints: &[ScopeJoint],
    sources: &[(u32, Source<'_>)],
) -> Vec<LossNote> {
    restate_with(features, joints, sources).0
}

fn restate_with(
    features: &mut [Feature],
    joints: &[ScopeJoint],
    sources: &[(u32, Source<'_>)],
) -> (Vec<LossNote>, Vec<FeatureId>) {
    restate_keyed(features, joints, sources, &[])
}

#[track_caller]
fn rigid_group(feature: &Feature) -> &cadmpeg_ir::design::ops::assembly::RigidGroup {
    let FeatureOperation::RigidGroup(group) = &feature.definition.operation else {
        panic!("a rigid group: {:?}", feature.definition.operation)
    };
    group
}

fn joint_origin(key: &str) -> Feature {
    design(
        key,
        FeatureOperation::Native {
            kind: codec_name("JointOrigin").unwrap(),
            marker: None,
            geometry: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    )
}

fn pick_contexts(feature: &Feature) -> Vec<Option<PickContext>> {
    the_joint(feature)
        .connectors
        .iter()
        .map(|connector| only_pick(construction(connector)).context.clone())
        .collect()
}

fn restate_keyed(
    features: &mut [Feature],
    joints: &[ScopeJoint],
    sources: &[(u32, Source<'_>)],
    carriers: &[DesignComponentOccurrence],
) -> (Vec<LossNote>, Vec<FeatureId>) {
    let model = Model::new();
    let scopes = sources
        .iter()
        .map(|(ordinal, _)| scope(*ordinal))
        .collect::<Vec<_>>();
    let inputs = Inputs::new(
        joints,
        scopes
            .iter()
            .zip(sources)
            .map(|(scope, (_, source))| (scope.as_str(), *source))
            .collect(),
        Places::new(
            &model.definitions,
            &model.occurrences,
            &OperandKeys::new(carriers, &[], &[]),
        ),
    );
    let owned = features
        .iter()
        .map(|feature| feature.component.is_some())
        .collect::<Vec<_>>();
    let mut losses = Vec::new();
    project(features, &definition("root"), &inputs, &mut losses);
    let cleared = features
        .iter()
        .zip(owned)
        .filter(|(feature, owned)| *owned && feature.component.is_none())
        .map(|(feature, _)| feature.id.clone())
        .collect();
    (losses, cleared)
}

fn joint_id(name: &str) -> String {
    format!("f3d:model:joint#{name}")
}

fn feature_id(name: &str) -> String {
    format!("f3d:model:feature#{name}")
}

fn the_joint(feature: &Feature) -> &Joint {
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        panic!("a joint: {:?}", feature.definition.operation)
    };
    joint
}

fn construction(
    connector: &JointConnector,
) -> &Construction<cadmpeg_ir::design::construction::kinds::Frame> {
    let JointConnector::Frame(construction) = connector else {
        panic!("a frame connector")
    };
    construction
}

fn only_pick(
    construction: &Construction<cadmpeg_ir::design::construction::kinds::Frame>,
) -> &Picked {
    let [input] = construction.inputs.as_slice() else {
        panic!("one input")
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("a pick input")
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("named picks")
    };
    let [pick] = members.as_slice() else {
        panic!("one pick")
    };
    pick
}

fn path(names: &[&str]) -> OccurrencePath {
    OccurrencePath(
        names
            .iter()
            .map(|name| PathStep::new(StepRef::Occurrence(occurrence(name))))
            .collect(),
    )
}

fn fixed_rows(
    construction: &Construction<cadmpeg_ir::design::construction::kinds::Frame>,
) -> [[f64; 4]; 3] {
    let [PostStep::Fixed(step)] = construction.after.as_slice() else {
        panic!("one fixed step")
    };
    step.affine_rows()
}

#[test]
fn a_revolute_about_y_states_the_stored_frames_and_its_limits_and_rest() {
    let mut joint = joint(
        "hinge",
        40,
        JointForm::Motion(ScopeMotion {
            kind: JointMotion::Revolute { axis: FrameAxis::Y },
            angle: finite(0.3),
            ..ScopeMotion::RIGID
        }),
        [
            connector(
                Operand::occurrence(occurrence("a"), "a-origin".to_owned(), Vec::new()),
                STORED,
            ),
            connector(
                Operand::occurrence(occurrence("c"), "c-origin".to_owned(), Vec::new()),
                STORED,
            ),
        ],
    );
    joint.sense = Some(DesignJointFrameSense::Opposed);
    let motion = motion(40, &[1], Some(lanes((1, 1), -0.5, 0.5, Some((1, 0.25)))));
    let mut features = [unresolved("hinge", &joint)];
    let losses = restate(
        &mut features,
        &[joint],
        &[(
            40,
            Source {
                motion: Some(&motion),
                ..Source::default()
            },
        )],
    );
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyJointLimitsAssumed.kind()]
    );
    let joint = the_joint(&features[0]);
    let JointKind::Motion {
        motion,
        offset,
        limits,
        ..
    } = &joint.kind
    else {
        panic!("a motion")
    };
    assert_eq!(motion, &JointMotion::Revolute { axis: FrameAxis::Y });
    assert_eq!(
        offset,
        &JointOffset {
            x: Some(Dimension::Literal(Length::new(0.0).unwrap())),
            y: Some(Dimension::Literal(Length::new(0.0).unwrap())),
            z: Some(Dimension::Literal(Length::new(0.0).unwrap())),
            angle: Some(Dimension::Literal(Angle::new(0.3).unwrap())),
            ..JointOffset::new()
        }
    );
    assert_eq!(
        limits,
        &[AxisLimits::Rotation {
            axis: FrameAxis::Y,
            limits: Some(Bounds {
                min: Some(Dimension::Literal(Angle::new(-0.5).unwrap())),
                max: Some(Dimension::Literal(Angle::new(0.5).unwrap())),
                ..Bounds::new()
            }),
            rest: Some(Dimension::Literal(Angle::new(0.25).unwrap())),
        }]
    );
    assert_eq!(joint.alignment, Some(Alignment::Opposed));
    for (connector, names, object) in [
        (&joint.connectors[0], &["a"][..], "a-origin"),
        (&joint.connectors[1], &["a", "c"][..], "c-origin"),
    ] {
        let construction = construction(connector);
        let pick = only_pick(construction);
        assert_eq!(pick.target, PickTarget::Component);
        assert_eq!(pick.context, Some(PickContext::Occurrence(path(names))));
        assert_eq!(
            pick.native.as_ref().map(|name| &name.value),
            Some(&NativeNameValue::Text(NonBlankString::new(object).unwrap()))
        );
        assert_eq!(fixed_rows(construction), STORED);
        let resolved = construction.resolved.as_ref().unwrap();
        assert_eq!(Vector3::from(resolved.y_axis), Vector3::new(0.0, 1.0, 0.0));
    }
}

#[test]
fn a_slider_along_x_states_the_stored_frames_and_its_limits() {
    let joint = joint(
        "slide",
        60,
        JointForm::Motion(ScopeMotion {
            kind: JointMotion::Slider { axis: FrameAxis::X },
            offset: [finite(0.0), finite(0.0), finite(4.0)],
            ..ScopeMotion::RIGID
        }),
        [
            connector(
                Operand::occurrence(occurrence("a"), "a-origin".to_owned(), Vec::new()),
                STORED,
            ),
            connector(
                Operand::occurrence(occurrence("c"), "c-origin".to_owned(), Vec::new()),
                STORED,
            ),
        ],
    );
    let motion = motion(60, &[6], Some(lanes((1, 1), 0.0, 2.0, None)));
    let mut features = [unresolved("slide", &joint)];
    let losses = restate(
        &mut features,
        &[joint],
        &[(
            60,
            Source {
                motion: Some(&motion),
                ..Source::default()
            },
        )],
    );
    assert!(losses.is_empty(), "{losses:?}");
    let joint = the_joint(&features[0]);
    let JointKind::Motion {
        motion,
        offset,
        limits,
        ..
    } = &joint.kind
    else {
        panic!("a motion")
    };
    assert_eq!(motion, &JointMotion::Slider { axis: FrameAxis::X });
    assert_eq!(
        offset.z,
        Some(Dimension::Literal(Length::new(-4.0).unwrap()))
    );
    assert_eq!(
        limits,
        &[AxisLimits::Translation {
            axis: FrameAxis::X,
            limits: Some(Bounds {
                min: Some(Dimension::Literal(Length::new(-20.0).unwrap())),
                max: Some(Dimension::Literal(Length::new(0.0).unwrap())),
                ..Bounds::new()
            }),
            rest: None,
        }]
    );
    for connector in &joint.connectors {
        assert_eq!(fixed_rows(construction(connector)), STORED);
    }
}

const OVER: [[f64; 4]; 3] = [
    [1.0, 0.0, 0.0, 1.0],
    [0.0, -1.0, 0.0, 2.0],
    [0.0, 0.0, -1.0, 3.0],
];

fn displaced(
    kind: JointMotion,
    sense: Option<DesignJointFrameSense>,
    second: [[f64; 4]; 3],
) -> (JointOffset, Vec<LossNote>) {
    let mut joint = joint(
        "moved",
        61,
        JointForm::Motion(ScopeMotion {
            kind,
            angle: finite(std::f64::consts::FRAC_PI_2),
            offset: [finite(1.0), finite(2.0), finite(3.0)],
            limits: None,
        }),
        [connector(on("a"), STORED), connector(on("b"), second)],
    );
    joint.sense = sense;
    let mut features = [unresolved("moved", &joint)];
    let losses = restate(&mut features, &[joint], &[]);
    let JointKind::Motion { offset, .. } = &the_joint(&features[0]).kind else {
        panic!("a motion")
    };
    (offset.clone(), losses)
}

fn displacement(at: [f64; 3], angle: f64, opposed: bool) -> Transform {
    let (sin, cos) = angle.sin_cos();
    let over = if opposed { -1.0 } else { 1.0 };
    frame([
        [cos, -sin * over, 0.0, at[0]],
        [sin, cos * over, 0.0, at[1]],
        [0.0, 0.0, over, at[2]],
    ])
}

#[test]
fn an_offset_places_the_second_frame_in_the_first() {
    let length = |stated: &Option<Dimension<Length>>| match stated {
        Some(Dimension::Literal(value)) => value.get(),
        other => panic!("a literal: {other:?}"),
    };
    let quarter = std::f64::consts::FRAC_PI_2;
    for (sense, second, opposed) in [
        (Some(DesignJointFrameSense::Aligned), STORED, false),
        (Some(DesignJointFrameSense::Opposed), STORED, true),
        (None, STORED, false),
        (None, OVER, true),
    ] {
        let (offset, losses) = displaced(JointMotion::Rigid, sense, second);
        assert!(losses.is_empty(), "{losses:?}");
        let Some(Dimension::Literal(angle)) = offset.angle else {
            panic!("a literal angle: {offset:?}")
        };
        let neutral = displacement(
            [length(&offset.x), length(&offset.y), length(&offset.z)],
            angle.get(),
            opposed,
        );
        let scope = displacement([1.0, 2.0, 3.0], quarter, opposed);
        assert!(
            neutral
                .compose(scope)
                .unwrap()
                .agrees_with(Transform::identity(), 1e-12, 1e-12),
            "{sense:?} {opposed}: {offset:?}"
        );
    }
}

#[test]
fn an_offset_without_a_sense_is_charged() {
    let aligned = displaced(
        JointMotion::Ball,
        Some(DesignJointFrameSense::Aligned),
        STORED,
    );
    assert!(aligned.1.is_empty(), "{:?}", aligned.1);
    let (offset, losses) = displaced(JointMotion::Ball, None, OVER);
    assert_eq!(offset, aligned.0);
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyJointOffsetAssumed.kind()]
    );
}

#[test]
fn a_slider_on_a_joint_origin_keeps_a_disabled_rest_as_a_source_setting() {
    let mut joint = joint(
        "slide",
        50,
        JointForm::Motion(ScopeMotion {
            kind: JointMotion::Slider { axis: FrameAxis::Z },
            offset: [finite(1.0), finite(0.0), finite(0.0)],
            ..ScopeMotion::RIGID
        }),
        [
            connector(
                Operand::root("f3d:model:feature#origin".to_owned(), Vec::new()),
                STORED,
            ),
            connector(
                Operand::occurrence(occurrence("b"), "b-origin".to_owned(), Vec::new()),
                STORED,
            ),
        ],
    );
    joint.sense = Some(DesignJointFrameSense::Aligned);
    let motion = motion(50, &[8], Some(lanes((1, 1), 0.0, 2.0, Some((0, 1.5)))));
    let mut features = [joint_origin("origin"), unresolved("slide", &joint)];
    let losses = restate(
        &mut features,
        &[joint],
        &[(
            50,
            Source {
                as_built: true,
                motion: Some(&motion),
                ..Source::default()
            },
        )],
    );
    assert!(losses.is_empty(), "{losses:?}");
    let joint = the_joint(&features[1]);
    let JointKind::Motion { motion, limits, .. } = &joint.kind else {
        panic!("a motion")
    };
    assert_eq!(motion, &JointMotion::Slider { axis: FrameAxis::Z });
    assert_eq!(
        limits,
        &[AxisLimits::Translation {
            axis: FrameAxis::Z,
            limits: Some(Bounds {
                min: Some(Dimension::Literal(Length::new(-20.0).unwrap())),
                max: Some(Dimension::Literal(Length::new(0.0).unwrap())),
                ..Bounds::new()
            }),
            rest: None,
        }]
    );
    assert_eq!(
        joint
            .source_settings
            .get(&codec_name("rest_value_disabled").unwrap()),
        Some(&NativeOption::Length(Dimension::Literal(
            Length::new(15.0).unwrap()
        )))
    );
    assert_eq!(
        joint.native_options.get(&codec_name("joint_mode").unwrap()),
        Some(&NativeOption::Text(Dimension::Literal(
            NonBlankString::new("As-built").unwrap()
        )))
    );
    let origin = construction(&joint.connectors[0]);
    assert_eq!(
        only_pick(origin).target,
        PickTarget::Datum {
            feature: FeatureId::mint("f3d:model:feature#origin").unwrap(),
            part: None,
        }
    );
    assert!(origin.after.is_empty());
    assert!(origin.resolved.is_some());
}

#[test]
fn other_freedom_codes_state_a_native_motion_with_native_lanes() {
    let motion = motion(60, &[6, 7], Some(lanes((1, 1), -1.0, 1.0, None)));
    let joint = joint(
        "pin",
        60,
        JointForm::Motion(ScopeMotion {
            kind: motion.kind(),
            ..ScopeMotion::RIGID
        }),
        [
            connector(
                Operand::occurrence(occurrence("a"), "a-origin".to_owned(), Vec::new()),
                STORED,
            ),
            connector(
                Operand::occurrence(occurrence("b"), "b-origin".to_owned(), Vec::new()),
                STORED,
            ),
        ],
    );
    let mut features = [unresolved("pin", &joint)];
    let losses = restate(
        &mut features,
        &[joint],
        &[(
            60,
            Source {
                motion: Some(&motion),
                ..Source::default()
            },
        )],
    );
    let joint = the_joint(&features[0]);
    let JointKind::Motion { motion, limits, .. } = &joint.kind else {
        panic!("a motion")
    };
    assert_eq!(
        motion,
        &JointMotion::Native(NonBlankString::new("f3d:freedom:6,7").unwrap())
    );
    assert!(limits.is_empty());
    assert_eq!(
        joint
            .native_options
            .get(&codec_name("limit_minimum").unwrap()),
        Some(&NativeOption::Real(Dimension::Literal(finite(-1.0))))
    );
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyJointLimitsUnread.kind()]
    );
}

fn fixed() -> JointForm {
    JointForm::Motion(ScopeMotion::RIGID)
}

fn on(name: &str) -> Operand {
    Operand::occurrence(occurrence(name), format!("{name}-origin"), Vec::new())
}

#[test]
fn an_as_built_group_states_its_members_and_keeps_their_locators() {
    let first = joint(
        "group",
        80,
        fixed(),
        [connector(on("a"), STORED), connector(on("b"), STORED)],
    );
    let member = joint(
        "group:2",
        80,
        fixed(),
        [connector(on("a"), STORED), connector(on("c"), TURNED)],
    );
    let unbound = joint(
        "group:3",
        80,
        fixed(),
        [
            connector(on("a"), STORED),
            connector(
                Operand::external(None, "listed".to_owned(), Vec::new()),
                STORED,
            ),
        ],
    );
    let mut features = [unresolved("group", &first)];
    let losses = restate(
        &mut features,
        &[first, member, unbound],
        &[(
            80,
            Source {
                group: true,
                ..Source::default()
            },
        )],
    );
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyOperandDescentUnresolved.kind()]
    );
    let group = rigid_group(&features[0]);
    assert_eq!(
        group.members,
        [path(&["a"]), path(&["b"]), path(&["a", "c"])].into()
    );
    let text = |name: &str| match group.native_options.get(&codec_name(name).unwrap()) {
        Some(NativeOption::Text(Dimension::Literal(text))) => text.as_str().to_owned(),
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(
        text("locator.2"),
        format!(
            "{}/{}: 1 0 0 1 0 0 1 2 0 -1 0 3",
            occurrence("a"),
            occurrence("c")
        )
    );
    assert_eq!(text("unresolved_member.3"), "listed");
    assert!(text("locator.3").starts_with("listed: "));
}

#[test]
fn a_group_member_without_an_occurrence_path_is_listed_by_its_record() {
    use cadmpeg_f3d_native::records::feature::assembly::{
        DesignAssemblyOperandFrame, DesignAssemblyOperandQualifier,
    };
    use cadmpeg_f3d_native::records::references::DesignClassTag;

    let additional = [50, 51].map(|record| DesignQualifiedAssemblyOperand {
        qualifier: DesignAssemblyOperandQualifier::JointOrigin {
            scope_record_index: record,
            class_tag: DesignClassTag::try_from("306".to_owned()).unwrap(),
            byte_offset: 100,
            paired_class_tag: DesignClassTag::try_from("306".to_owned()).unwrap(),
            paired_byte_offset: 120,
        },
        frame: DesignAssemblyOperandFrame {
            reference_record_index: record,
            reference_offset: 0,
            transform: Transform::identity().rows().try_into().unwrap(),
            transform_offset: 0,
        },
    });
    let pair = joint(
        "group",
        80,
        fixed(),
        [connector(on("a"), STORED), connector(on("b"), STORED)],
    );
    let mut features = [unresolved("group", &pair)];
    let losses = restate(
        &mut features,
        &[pair],
        &[(
            80,
            Source {
                group: true,
                additional_members: &additional,
                ..Source::default()
            },
        )],
    );
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyOperandDescentUnresolved.kind()]
    );
    let group = rigid_group(&features[0]);
    assert_eq!(group.members, [path(&["a"]), path(&["b"])].into());
    for (ordinal, record) in [(2, 50), (3, 51)] {
        for (key, value) in [
            ("unresolved_member", format!("record {record}")),
            (
                "locator",
                format!("record {record}: 1 0 0 0 0 1 0 0 0 0 1 0"),
            ),
        ] {
            assert_eq!(
                group
                    .native_options
                    .get(&codec_name(&format!("{key}.{ordinal}")).unwrap()),
                Some(&NativeOption::Text(Dimension::Literal(
                    NonBlankString::new(value).unwrap()
                )))
            );
        }
    }
}

#[test]
fn the_kind_of_a_rigid_as_built_scope_selects_its_operation_and_its_loss() {
    use crate::design::assembly::RigidAsBuilt;
    use crate::loss::F3dLossCode;

    for (rigid, loss) in [
        (RigidAsBuilt::Joint, None),
        (
            RigidAsBuilt::JointAssumed,
            Some(F3dLossCode::AssemblyRigidJointAssumed),
        ),
        (RigidAsBuilt::Group, None),
        (
            RigidAsBuilt::PairAssumed,
            Some(F3dLossCode::AssemblyRigidGroupAssumed),
        ),
        (
            RigidAsBuilt::GroupAgainstCode,
            Some(F3dLossCode::AssemblyRigidGroupAssumed),
        ),
    ] {
        let pair = joint(
            "pair",
            80,
            fixed(),
            [connector(on("a"), STORED), connector(on("b"), STORED)],
        );
        let mut features = [unresolved("pair", &pair)];
        let losses = restate(
            &mut features,
            &[pair],
            &[(
                80,
                Source {
                    as_built: !rigid.is_group(),
                    group: rigid.is_group(),
                    rigid: Some(rigid),
                    ..Source::default()
                },
            )],
        );
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            loss.into_iter().map(F3dLossCode::kind).collect::<Vec<_>>(),
            "{rigid:?}"
        );
        if matches!(rigid, RigidAsBuilt::Joint | RigidAsBuilt::JointAssumed) {
            assert!(matches!(
                &the_joint(&features[0]).kind,
                JointKind::Motion {
                    motion: JointMotion::Rigid,
                    ..
                }
            ));
        } else {
            assert!(matches!(
                features[0].definition.operation,
                FeatureOperation::RigidGroup(_)
            ));
        }
    }
}

/// A joint keeps its component where the connector paths do not start at it:
/// each pick reaches its occurrence through the scope's definition (§5.8,
/// `InContext`).
#[test]
fn a_joint_of_occurrences_outside_its_component_picks_through_the_scope_definition() {
    let as_built = Source {
        as_built: true,
        rigid: Some(crate::design::assembly::RigidAsBuilt::Joint),
        ..Source::default()
    };
    for source in [Source::default(), as_built] {
        let fixed_pair = joint(
            "pair",
            82,
            fixed(),
            [connector(on("a"), STORED), connector(on("c"), STORED)],
        );
        let mut feature = unresolved("pair", &fixed_pair);
        feature.component = Some(definition("part-b"));
        let mut features = [feature];
        let (losses, cleared) = restate_with(&mut features, &[fixed_pair], &[(82, source)]);
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(features[0].component, Some(definition("part-b")));
        let contexts = pick_contexts(&features[0]);
        let through = |names: &[&str]| {
            Some(PickContext::InContext {
                assembly: DefinitionRef::new(definition("root")),
                own: Some(path(&["b"])),
                target: Some(path(names)),
            })
        };
        assert_eq!(contexts, [through(&["a"]), through(&["a", "c"])]);
        assert!(cleared.is_empty());
    }
}

#[test]
fn a_group_of_members_outside_its_component_leaves_the_component_out_with_a_loss() {
    let own = Operand::root(ZERO_GUID.to_owned(), Vec::new());
    for (first, members) in [
        (on("c"), [path(&["a"]), path(&["a", "c"])]),
        (own, [path(&["a"]), path(&["b"])]),
    ] {
        let set = joint(
            "set",
            85,
            fixed(),
            [connector(first, STORED), connector(on("a"), STORED)],
        );
        let mut feature = unresolved("set", &set);
        feature.component = Some(definition("part-b"));
        let mut features = [feature];
        let (losses, cleared) = restate_with(
            &mut features,
            &[set],
            &[(
                85,
                Source {
                    group: true,
                    ..Source::default()
                },
            )],
        );
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(
            loss.code,
            F3dLossCode::AssemblyRigidGroupComponentOmitted.kind()
        );
        assert!(loss.message.contains(features[0].id.as_str()));
        assert_eq!(features[0].component, None);
        let group = rigid_group(&features[0]);
        assert_eq!(group.members, members.into());
        assert_eq!(cleared, [features[0].id.clone()]);
    }
}

/// The keys of an operand that name no occurrence below the one its path
/// resolves to name occurrences the document does not hold: the connector
/// picks the component through their native steps (§5.8), at the stored
/// frame in that component's coordinates.
#[test]
fn an_operand_below_the_held_occurrences_picks_its_component_through_native_steps() {
    let deep = joint(
        "deep",
        86,
        fixed(),
        [
            connector(on("a"), STORED),
            connector(
                Operand::occurrence(
                    occurrence("b"),
                    "b-origin".to_owned(),
                    vec!["deeper-key".to_owned()],
                ),
                STORED,
            ),
        ],
    );
    let mut features = [unresolved("deep", &deep)];
    let (losses, cleared) = restate_with(&mut features, &[deep], &[(86, Source::default())]);
    assert!(losses.is_empty(), "{losses:?}");
    let construction = construction(&the_joint(&features[0]).connectors[1]);
    let pick = only_pick(construction);
    assert_eq!(pick.target, PickTarget::Component);
    let mut below = path(&["b"]);
    below.0.push(PathStep::new(StepRef::Native(
        native_name(["deeper-key"]).unwrap(),
    )));
    assert_eq!(pick.context, Some(PickContext::Occurrence(below)));
    assert_eq!(
        pick.native.as_ref().map(|name| &name.value),
        Some(&NativeNameValue::Text(
            NonBlankString::new("b-origin").unwrap()
        ))
    );
    assert_eq!(fixed_rows(construction), STORED);
    assert_eq!(
        construction.resolved,
        FrameValue::from_transform(&frame(STORED))
    );
    assert!(cleared.is_empty());

    let group = joint(
        "deep-group",
        87,
        fixed(),
        [
            connector(on("a"), STORED),
            connector(
                Operand::occurrence(
                    occurrence("b"),
                    "b-origin".to_owned(),
                    vec!["deeper-key".to_owned()],
                ),
                STORED,
            ),
        ],
    );
    let member = joint(
        "deep-group:2",
        87,
        fixed(),
        [connector(on("a"), STORED), connector(on("c"), STORED)],
    );
    let mut features = [unresolved("deep-group", &group)];
    let losses = restate(
        &mut features,
        &[group, member],
        &[(
            87,
            Source {
                group: true,
                ..Source::default()
            },
        )],
    );
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyOperandDescentUnresolved.kind()]
    );
    let group = rigid_group(&features[0]);
    assert_eq!(group.members, [path(&["a"]), path(&["a", "c"])].into());
    assert_eq!(
        group
            .native_options
            .get(&codec_name("unresolved_member.1").unwrap()),
        Some(&NativeOption::Text(Dimension::Literal(
            NonBlankString::new(format!("{}/b-origin/deeper-key", occurrence("b"))).unwrap()
        )))
    );
}

#[test]
fn motion_links_couple_the_features_of_their_member_joints() {
    struct Case {
        name: &'static str,
        first: (&'static str, JointForm),
        second: (&'static str, JointForm),
        link: fn([cadmpeg_ir::JointId; 2]) -> JointForm,
        expected: Coupling,
    }
    let member = |name: &str, ordinal: u32, form: JointForm| {
        joint(
            name,
            ordinal,
            form,
            [connector(on("a"), STORED), connector(on("b"), STORED)],
        )
    };
    let cases = [
        Case {
            name: "a_motion_link_couples_the_features_of_its_two_revolute_joints",
            first: ("first", revolute()),
            second: ("second", revolute()),
            link: |joints| JointForm::Gears {
                ratio: finite(-2.0),
                joints,
            },
            expected: Coupling::Gear {
                ratio: Some(Dimension::Literal(finite(-2.0))),
                radii: [None, None],
            },
        },
        Case {
            name: "a_motion_link_of_a_revolute_joint_and_a_slider_couples_their_features",
            first: ("pinion", revolute()),
            second: (
                "rack",
                JointForm::Motion(ScopeMotion {
                    kind: JointMotion::Slider { axis: FrameAxis::Z },
                    ..ScopeMotion::RIGID
                }),
            ),
            link: |joints| JointForm::RackPinion {
                ratio: finite(-0.2),
                joints,
            },
            expected: Coupling::RackPinion {
                ratio: Some(Dimension::Literal(finite(-0.2))),
                pitch_radius: None,
            },
        },
    ];
    for case in cases {
        let first = member(case.first.0, 90, case.first.1);
        let second = member(case.second.0, 92, case.second.1);
        let link = member(
            "link",
            94,
            (case.link)([first.id.clone(), second.id.clone()]),
        );
        let mut features = [
            unresolved(case.first.0, &first),
            unresolved(case.second.0, &second),
            unresolved("link", &link),
        ];
        let losses = restate(&mut features, &[first, second, link], &[]);
        assert!(losses.is_empty(), "{}: {losses:?}", case.name);
        let FeatureOperation::Joint(link_joint) = &features[2].definition.operation else {
            panic!(
                "{}: expected a joint, got {:?}",
                case.name, features[2].definition.operation
            );
        };
        let JointKind::Coupling { coupling, joints } = &link_joint.kind else {
            panic!("{}: expected a coupling", case.name);
        };
        assert_eq!(coupling, &case.expected, "{}", case.name);
        let Picks::Named(members) = &joints
            .as_ref()
            .unwrap_or_else(|| panic!("{}: expected coupled joints", case.name))
            .picks
        else {
            panic!("{}: expected named picks", case.name);
        };
        assert_eq!(
            members
                .as_slice()
                .iter()
                .map(|pick| pick.target.clone())
                .collect::<Vec<_>>(),
            [case.first.0, case.second.0].map(|name| {
                PickTarget::Feature(
                    FeatureId::mint(feature_id(name))
                        .unwrap_or_else(|e| panic!("{}: feature id {name}: {e}", case.name)),
                )
            }),
            "{}",
            case.name
        );
    }
}

#[test]
fn a_joint_of_two_motion_records_is_rigid_with_a_loss() {
    let joint = joint(
        "doubled",
        71,
        fixed(),
        [connector(on("a"), STORED), connector(on("b"), STORED)],
    );
    let mut features = [unresolved("doubled", &joint)];
    let losses = restate(
        &mut features,
        &[joint],
        &[(
            71,
            Source {
                ambiguous: true,
                ..Source::default()
            },
        )],
    );
    let JointKind::Motion { motion, .. } = &the_joint(&features[0]).kind else {
        panic!("a motion")
    };
    assert_eq!(motion, &JointMotion::Rigid);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        F3dLossCode::AssemblyJointMotionAssumedRigid.kind()
    );
    assert!(
        loss.message.contains(&format!(
            "{} (assembly joint {})",
            feature_id("doubled"),
            joint_id("doubled")
        )),
        "{}",
        loss.message
    );
}

#[test]
fn an_external_operand_frame_is_an_offset_with_no_resolved_value() {
    let document = NonBlankString::new("inserted-document");
    let inserted = joint(
        "inserted",
        88,
        fixed(),
        [
            connector(on("a"), STORED),
            connector(
                Operand::external(
                    document,
                    "inserted-key".to_owned(),
                    vec!["origin".to_owned()],
                ),
                TURNED,
            ),
        ],
    );
    let mut features = [unresolved("inserted", &inserted)];
    let losses = restate(&mut features, &[inserted], &[(88, Source::default())]);
    assert!(losses.is_empty(), "{losses:?}");
    let construction = construction(&the_joint(&features[0]).connectors[1]);
    let pick = only_pick(construction);
    assert_eq!(pick.target, PickTarget::Native { within: None });
    assert_eq!(pick.context, None);
    assert_eq!(
        pick.native.as_ref().map(|name| &name.value),
        Some(&NativeNameValue::Text(
            NonBlankString::new("inserted-document/inserted-key/origin").unwrap()
        ))
    );
    assert_eq!(fixed_rows(construction), TURNED);
    assert_eq!(construction.resolved, None);
}

#[test]
fn a_group_listing_of_a_partly_descended_member_keeps_every_stored_key() {
    let first = joint(
        "listed",
        92,
        fixed(),
        [connector(on("a"), STORED), connector(on("b"), STORED)],
    );
    let partial = joint(
        "listed:2",
        92,
        fixed(),
        [
            connector(on("a"), STORED),
            connector(
                Operand::occurrence(
                    occurrence("a"),
                    "a-key".to_owned(),
                    vec![CARRIED.to_owned(), "deeper-key".to_owned()],
                ),
                STORED,
            ),
        ],
    );
    let feature = unresolved("listed", &first);
    let mut features = [feature];
    let (losses, cleared) = restate_keyed(
        &mut features,
        &[first, partial],
        &[(
            92,
            Source {
                group: true,
                ..Source::default()
            },
        )],
        &[carrier()],
    );
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyOperandDescentUnresolved.kind()]
    );
    let group = rigid_group(&features[0]);
    assert_eq!(group.members, [path(&["a"]), path(&["b"])].into());
    assert_eq!(
        group
            .native_options
            .get(&codec_name("unresolved_member.2").unwrap()),
        Some(&NativeOption::Text(Dimension::Literal(
            NonBlankString::new(format!("{}/a-key/{CARRIED}/deeper-key", occurrence("a"))).unwrap()
        )))
    );
    assert!(cleared.is_empty());
}

#[test]
fn a_root_group_keeps_the_scope_definition_as_its_component() {
    let first = joint(
        "root-set",
        89,
        fixed(),
        [connector(on("a"), STORED), connector(on("z"), STORED)],
    );
    let second = joint(
        "root-set:2",
        89,
        fixed(),
        [connector(on("a"), STORED), connector(on("b"), STORED)],
    );
    let mut feature = unresolved("root-set", &first);
    feature.component = Some(definition("root"));
    let mut features = [feature];
    let (losses, cleared) = restate_with(
        &mut features,
        &[first, second],
        &[(
            89,
            Source {
                group: true,
                ..Source::default()
            },
        )],
    );
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyOperandDescentUnresolved.kind()]
    );
    assert_eq!(features[0].component, Some(definition("root")));
    let group = rigid_group(&features[0]);
    assert_eq!(group.members, [path(&["a"]), path(&["b"])].into());
    assert!(cleared.is_empty());
}

#[test]
fn a_root_operand_of_a_component_feature_picks_in_that_component() {
    let mut root_frame = STORED;
    root_frame[0][3] = 12.0;
    let pair = joint(
        "root-pair",
        90,
        fixed(),
        [
            connector(Operand::root("root-key".to_owned(), Vec::new()), root_frame),
            connector(on("b"), STORED),
        ],
    );
    for owner_count in [0, 1, 2] {
        let mut feature = unresolved("root-pair", &pair);
        feature.component = Some(definition("part-a"));
        let mut features = [feature];
        let mut model = Model::new();
        let mut placed_at = Transform::identity().affine_rows();
        placed_at[0][3] = 10.0;
        model.occurrences[0].transform = Some(frame(placed_at));
        if owner_count == 0 {
            model.definitions[0]
                .occurrences
                .retain(|id| *id != occurrence("a"));
        }
        if owner_count == 2 {
            let repeated = occurrence("a-second");
            model.definitions[0].occurrences.push(repeated.clone());
            model
                .occurrences
                .push(Occurrence::new(repeated, definition("part-a"), None));
        }
        let joints = [pair.clone()];
        let inputs = Inputs::new(
            &joints,
            HashMap::new(),
            Places::new(
                &model.definitions,
                &model.occurrences,
                &OperandKeys::new(&[], &[], &[]),
            ),
        );
        let mut losses = Vec::new();
        project(&mut features, &definition("root"), &inputs, &mut losses);
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            Vec::from_iter(
                (owner_count != 1).then_some(F3dLossCode::AssemblyOperandDescentUnresolved.kind())
            ),
            "{owner_count}"
        );
        assert_eq!(features[0].component, Some(definition("part-a")));
        let through = |target: Option<OccurrencePath>| {
            Some(PickContext::InContext {
                assembly: DefinitionRef::new(definition("root")),
                own: (owner_count == 1).then(|| path(&["a"])),
                target,
            })
        };
        let joint = the_joint(&features[0]);
        let root = construction(&joint.connectors[0]);
        let cached_x = root.resolved.as_ref().unwrap().origin.coordinates()[0].get();
        assert_eq!(cached_x, 12.0);
        assert_eq!(cached_x - placed_at[0][3], 2.0);
        let root = only_pick(root);
        assert_eq!(root.target, PickTarget::Native { within: None });
        let own = if owner_count == 1 {
            through(Some(path(&["a"])))
        } else {
            Some(PickContext::Definition(DefinitionRef::new(definition(
                "part-a",
            ))))
        };
        assert_eq!(root.context, own);
        assert_eq!(
            only_pick(construction(&joint.connectors[1])).context,
            through(Some(path(&["b"])))
        );
    }
}

#[test]
fn a_datum_of_another_definition_is_picked_through_its_occurrence() {
    let pair = joint(
        "datum-pair",
        91,
        fixed(),
        [
            connector(
                Operand::root("f3d:model:feature#b-origin".to_owned(), Vec::new()),
                STORED,
            ),
            connector(on("a"), STORED),
        ],
    );
    let mut origin = joint_origin("b-origin");
    origin.component = Some(definition("part-b"));
    let mut features = [origin, unresolved("datum-pair", &pair)];
    let losses = restate(&mut features, &[pair], &[(91, Source::default())]);
    assert!(losses.is_empty(), "{losses:?}");
    let datum = only_pick(construction(&the_joint(&features[1]).connectors[0]));
    assert_eq!(
        datum.target,
        PickTarget::Datum {
            feature: FeatureId::mint("f3d:model:feature#b-origin").unwrap(),
            part: None,
        }
    );
    assert_eq!(datum.context, Some(PickContext::Occurrence(path(&["b"]))));
}

#[test]
fn a_root_side_picks_the_joint_origin_that_has_a_feature() {
    let root_path = Operand::root(ZERO_GUID.to_owned(), Vec::new());
    let unread_path = Operand::native_connector(scope(92), 80);
    for operand in [root_path.clone(), unread_path] {
        let pair = joint(
            "root-origin",
            92,
            fixed(),
            [
                Connector {
                    joint_origin: Some(feature_id("origin")),
                    ..connector(operand, STORED)
                },
                connector(on("a"), STORED),
            ],
        );
        let mut features = [joint_origin("origin"), unresolved("root-origin", &pair)];
        restate(&mut features, &[pair], &[(92, Source::default())]);
        let side = construction(&the_joint(&features[1]).connectors[0]);
        assert_eq!(
            only_pick(side).target,
            PickTarget::Datum {
                feature: FeatureId::mint(feature_id("origin")).unwrap(),
                part: None,
            }
        );
        assert_eq!(side.resolved, FrameValue::from_transform(&frame(STORED)));
    }

    let unlisted = joint(
        "root-origin",
        92,
        fixed(),
        [
            Connector {
                joint_origin: Some(feature_id("origin")),
                ..connector(root_path, STORED)
            },
            connector(on("a"), STORED),
        ],
    );
    let mut features = [unresolved("root-origin", &unlisted)];
    restate(&mut features, &[unlisted], &[(92, Source::default())]);
    assert_eq!(
        the_joint(&features[0]).connectors[0],
        JointConnector::on_component(
            None,
            cadmpeg_ir::design::selection::Anchor::Current,
            frame(STORED)
        )
    );
}

#[test]
fn an_operand_key_that_names_a_child_occurrence_reaches_it() {
    let carried = joint(
        "carried",
        84,
        fixed(),
        [
            connector(on("b"), STORED),
            connector(
                Operand::occurrence(
                    occurrence("a"),
                    "c-origin".to_owned(),
                    vec![CARRIED.to_owned()],
                ),
                STORED,
            ),
        ],
    );
    let mut features = [unresolved("carried", &carried)];
    let (losses, _) = restate_keyed(
        &mut features,
        &[carried],
        &[(84, Source::default())],
        &[carrier()],
    );
    assert!(losses.is_empty(), "{losses:?}");
    let construction = construction(&the_joint(&features[0]).connectors[1]);
    let pick = only_pick(construction);
    assert_eq!(pick.target, PickTarget::Component);
    assert_eq!(
        pick.context,
        Some(PickContext::Occurrence(path(&["a", "c"])))
    );
    assert_eq!(
        construction.resolved,
        FrameValue::from_transform(&frame(STORED))
    );
}

#[test]
fn a_joint_feature_binds_the_first_joint_of_its_scope() {
    let pair = |name, second| {
        joint(
            name,
            62,
            fixed(),
            [connector(on("a"), STORED), connector(on(second), STORED)],
        )
    };
    let joints = [pair("pair", "b"), pair("pair:2", "c")];
    let mut features = [
        unresolved("pair", &joints[0]),
        design(
            "unscoped",
            FeatureOperation::unresolved(OperationFamily::Joint),
        ),
    ];
    let refused = features.clone();
    let losses = restate(&mut features, &joints, &[]);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        only_pick(construction(&the_joint(&features[0]).connectors[1])).context,
        Some(PickContext::Occurrence(path(&["b"])))
    );
    assert_eq!(features[1], refused[1]);

    let mut left = joints[1].clone();
    left.refused = true;
    let mut features = refused.clone();
    let losses = restate(&mut features, &[left], &[]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::AssemblyDesignJointUnprojected.kind()
    );
    assert!(losses[0].message.contains(features[0].id.as_str()));
    assert_eq!(features, refused);
}

mod geometric_relationship;
mod motion_suppression;
mod projection;

#[test]
fn a_group_root_member_names_the_owning_definition() {
    let stored = joint(
        "own-root",
        96,
        fixed(),
        [
            connector(
                Operand::root(
                    "00000000-0000-0000-0000-000000000000".to_owned(),
                    Vec::new(),
                ),
                STORED,
            ),
            connector(on("c"), TURNED),
        ],
    );
    let mut features = [unresolved("own-root", &stored)];
    features[0].component = Some(definition("part-a"));
    let losses = restate(
        &mut features,
        &[stored],
        &[(
            96,
            Source {
                group: true,
                ..Source::default()
            },
        )],
    );
    assert!(losses.is_empty(), "{losses:?}");
    let group = rigid_group(&features[0]);
    assert_eq!(group.members, [path(&[]), path(&["c"])].into());
    assert_eq!(features[0].component, Some(definition("part-a")));
}

#[test]
fn places_matches_ir_placements_first_wins_on_duplicate_owner() {
    let shared = occurrence("shared");
    let mut first = ProductDefinition::new(definition("first"), Storage::Embedded);
    first.occurrences = vec![shared.clone()];
    let mut second = ProductDefinition::new(definition("second"), Storage::Embedded);
    second.occurrences = vec![shared.clone()];
    let definitions = [first, second];
    let occurrences = [Occurrence::new(
        shared.clone(),
        definition("part"),
        Some(Transform::identity()),
    )];
    let ir_placements = cadmpeg_ir::products::Placements::new(&definitions, &occurrences);
    let places = Places::new(&definitions, &occurrences, &OperandKeys::new(&[], &[], &[]));
    let expected = ir_placements.owner(&shared).map(|def| &def.id);
    assert_eq!(places.owner(&shared), expected);
}

#[test]
fn a_yielding_key_of_another_document_leaves_the_occurrence_of_a_settled_key() {
    let mut model = Model::new();
    let insert =
        crate::test_support::keyed_insert("f3d:k1@Design1/BulkStream.dat", (90, 9), CARRIED, true);
    model.occurrences[3].native_ref = cadmpeg_ir::native::native_record_id(insert.id.clone());
    let key = CARRIED.to_owned().try_into().unwrap();
    let carriers = [carrier()];
    for (carriers, reached) in [(&carriers[..], "part-c"), (&[], "part-b")] {
        let scopes = [insert.clone()];
        if carriers.is_empty() {
            model.definitions[1].occurrences.push(occurrence("d"));
            model.definitions.pop();
        }
        let keys = OperandKeys::new(carriers, &[], &scopes).among(&model.occurrences);
        let places = Places::new(&model.definitions, &model.occurrences, &keys);
        let owner = definition("root");
        let named = places
            .named_since(std::slice::from_ref(&key), &owner)
            .unwrap();
        assert_eq!(*named.definition, definition(reached));
    }
}
