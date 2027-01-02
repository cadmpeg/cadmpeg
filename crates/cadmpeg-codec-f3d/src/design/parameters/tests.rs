// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use cadmpeg_ir::design::ids::FeatureId;

use super::{bind_names, read, Inputs, Owner};
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterDraft, DesignParameterSource,
};

fn parameter(
    record_index: u32,
    name: &str,
    expression: &str,
    owner: Option<u32>,
) -> DesignParameter {
    let kind = owner.map_or("User Parameter", |_| "AlongDistance");
    parameter_of_kind(kind, record_index, name, expression, owner)
}

fn parameter_of_kind(
    kind: &str,
    record_index: u32,
    name: &str,
    expression: &str,
    owner: Option<u32>,
) -> DesignParameter {
    DesignParameter::try_from(DesignParameterDraft {
        id: format!("f3d:Design/BulkStream.dat:design-parameter#{record_index}"),
        byte_offset: 0,
        class_tag: "301".to_owned().try_into().unwrap(),
        record_index,
        source_ordinal: record_index,
        source: DesignParameterSource::new(kind.into(), owner, None).unwrap(),
        expression: expression.into(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: None,
        name: name.into(),
        name_offset: 80,
        evaluated_value: 2.0,
        evaluated_value_offset: 90,
    })
    .unwrap()
}

#[test]
fn a_dimension_frame_names_the_sketch_of_an_owner_without_a_scope() {
    use crate::design::test_support::typed_dimension_frame::{
        annotation_of, owner, unscoped_owner, STREAM,
    };
    const SKETCH: u32 = 201;
    const OTHER_SKETCH: u32 = 203;
    let stream = cadmpeg_f3d_native::ids::native_scope(STREAM);
    let owners = [
        unscoped_owner(70, 500, 71, 72),
        unscoped_owner(80, 700, 81, 82),
        unscoped_owner(90, 900, 91, 92),
        owner(100, 1100, 101, 102),
    ];
    let frames = [
        annotation_of(400, 70, SKETCH),
        annotation_of(600, 80, SKETCH),
        annotation_of(660, 80, OTHER_SKETCH),
        annotation_of(1000, 100, SKETCH),
    ];
    assert_eq!(
        super::sketch_owners(&owners, &frames),
        HashMap::from([((stream.as_str(), 70), SKETCH)])
    );
}

#[test]
fn fusion_arithmetic_binds_only_unambiguous_same_stream_names_before_ordering() {
    let records = [
        parameter(1, "d1", "2 mm", None),
        parameter(2, "d1", "3 mm", None),
        parameter(3, "d9", "2d1 - 1 mm + d1(1)", None),
    ];
    let mut parameters = read(
        &Inputs {
            parameters: &records,
            ..Inputs::default()
        },
        &mut vec![],
    );
    for (index, parameter) in parameters[..2].iter_mut().enumerate() {
        parameter.owner =
            Owner::Feature(FeatureId::mint(format!("f3d:model:feature#sketch:{index}")).unwrap());
    }
    bind_names(&mut parameters, &HashMap::new());
    assert!(parameters[2].dependencies.is_empty());
    parameters[1].record = "f3d:Other/BulkStream.dat:design-parameter#other".into();
    parameters[0].expression = "\"d9\" + 1e-2 mm".into();
    bind_names(&mut parameters, &HashMap::new());
    assert_eq!(parameters[2].dependencies, [parameters[0].id.clone()]);
    assert!(parameters[0].dependencies.is_empty());
}

#[test]
fn a_parameter_whose_owner_is_not_read_gives_the_document_no_name() {
    let width = parameter(1, "Width", "2", None);
    let half = parameter(2, "Half", "Width / 2", None);
    let depth = parameter(3, "Depth", "Elsewhere", None);
    let same = parameter(4, "Width", "3", Some(99));
    let other = parameter(5, "Elsewhere", "3", Some(99));
    let parameters = [width, half, depth, same, other];
    let inputs = Inputs {
        parameters: &parameters,
        ..Inputs::default()
    };
    let stated = read(&inputs, &mut Vec::new());
    let dependencies = |name: &str| {
        let parameter = stated.iter().find(|parameter| parameter.name == name);
        parameter.unwrap().dependencies.clone()
    };
    let width = crate::record_ids::neutral_parameter_id(&parameters[0]);
    assert_eq!(dependencies("Half"), [width]);
    assert_eq!(dependencies("Depth"), []);
}

#[test]
fn a_listed_datum_envelope_owns_parameters_of_its_joint_origin_feature() {
    use cadmpeg_f3d_native::records::feature::assembly::{
        DesignAssemblyAlignment, DesignAssemblyAlignmentForm,
    };
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    use cadmpeg_f3d_native::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};
    use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

    let mut envelope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:assembly#10",
        DesignFeatureKind::Assemble,
        10,
    )
    .unwrap();
    let DesignScopePayloadMut::Assemble(slot) = envelope.payload_mut() else {
        panic!("assembly payload")
    };
    *slot = Some(
        DesignAssemblyAlignment::try_new(
            0.0,
            [0.0; 3],
            vec![],
            Some(DesignAssemblyAlignmentForm::DatumEnvelope {
                joint_origin_scope_record_index: 20,
            }),
        )
        .unwrap(),
    );
    let mut origin = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:joint-origin#20",
        DesignFeatureKind::JointOrigin,
        20,
    )
    .unwrap();
    origin.with_joint_origin_transform(SketchPlacementMatrix::IDENTITY);
    let timelines =
        crate::design::test_support::synthetic_feature_timelines(std::slice::from_ref(&envelope));
    let scopes = [envelope, origin];
    let parameters = [parameter(29, "Offset", "2", Some(30))];
    let owners = [DesignParameterOwner::try_from(DesignParameterOwnerWire {
        frame_length: 99,
        class_tag: "302".to_owned().try_into().unwrap(),
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap(),
        parameter_record_index: 29,
        variant: None,
        companion_record_index: 31,
        ..crate::design::test_support::parameter_owner_wire("f3d:Design/BulkStream.dat", 10, 30)
    })
    .unwrap()];
    let inputs = Inputs {
        parameters: &parameters,
        owners: &owners,
        scopes: &scopes,
        ordinals: crate::design::features::ordinals(
            &scopes,
            crate::design::test_support::order_of(&timelines),
        ),
        ..Inputs::default()
    };
    assert_eq!(
        read(&inputs, &mut vec![])[0].owner,
        super::Owner::Feature(crate::record_ids::neutral_feature_id(&scopes[1]))
    );

    let unlisted = Inputs {
        ordinals: crate::design::features::ordinals(
            &scopes,
            crate::design::test_support::order_of(&[]),
        ),
        ..inputs
    };
    assert_eq!(
        read(&unlisted, &mut vec![])[0].owner,
        super::Owner::Unresolved(30)
    );
}

#[test]
fn a_parameter_of_the_thread_of_a_hole_records_the_hole() {
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayload,
    };
    use cadmpeg_f3d_native::records::feature::thread::{
        DesignThreadConstruction, DesignThreadForm,
    };
    use cadmpeg_f3d_native::records::identity::Located;
    use cadmpeg_f3d_native::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};

    let thread = |record: u32, owner: u32| {
        let mut construction: DesignThreadConstruction =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "form": "standard_extended", "class": "6H", "designation_offset": 100,
                "designation": "M4x0.7", "nominal_size_text": "4", "nominal_size": 4.0,
                "profile": "ISO Metric profile", "major_diameter": 0.4,
                "minor_diameter": 0.33, "pitch_diameter": 0.36, "pitch": 0.07,
                "modeled": false, "angle": 60.0, "face_group_record_indices": [],
                "extended": {"external": false, "right_handed": true}
            }))
            .unwrap();
        construction.form = DesignThreadForm::CompactExtended(Located {
            value: std::num::NonZeroU32::new(owner).unwrap(),
            offset: 0,
        });
        DesignParameterScope::try_empty(
            &format!("f3d:Design/BulkStream.dat:thread#{record}"),
            DesignScopePayload::Thread(Some(construction)),
            record,
        )
        .unwrap()
    };
    let hole = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:hole#10",
        DesignFeatureKind::Hole,
        10,
    )
    .unwrap();
    let extrude = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:extrude#20",
        DesignFeatureKind::Extrude,
        20,
    )
    .unwrap();
    let owner = |record: u32, scope: u32| {
        DesignParameterOwner::try_from(DesignParameterOwnerWire {
            frame_length: 99,
            class_tag: "302".to_owned().try_into().unwrap(),
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(0.4).unwrap(),
            parameter_record_index: record - 1,
            variant: None,
            companion_record_index: record + 1,
            ..crate::design::test_support::parameter_owner_wire(
                "f3d:Design/BulkStream.dat",
                scope,
                record,
            )
        })
        .unwrap()
    };
    let parameters = [
        parameter(41, "d5", "4 mm", Some(42)),
        parameter(51, "d6", "4 mm", Some(52)),
        parameter(61, "d7", "4 mm", Some(62)),
    ];
    let owners = [owner(42, 40), owner(52, 50), owner(62, 60)];
    let holes = |scopes: &[DesignParameterScope]| {
        let timelines = crate::design::test_support::synthetic_feature_timelines(&scopes[..2]);
        let inputs = Inputs {
            parameters: &parameters,
            owners: &owners,
            scopes,
            ordinals: crate::design::features::ordinals(
                scopes,
                crate::design::test_support::order_of(&timelines),
            ),
            ..Inputs::default()
        };
        let stated = read(&inputs, &mut vec![]);
        ["d5", "d6", "d7"].map(|name| {
            let parameter = stated.iter().find(|parameter| parameter.name == name);
            parameter.and_then(|parameter| parameter.host.clone())
        })
    };
    let hole_feature = Some(super::Host::Hole(crate::record_ids::neutral_feature_id(
        &hole,
    )));
    let one = [
        hole.clone(),
        extrude.clone(),
        thread(40, 10),
        thread(50, 20),
    ];
    assert_eq!(holes(&one), [hole_feature.clone(), None, None]);
    let two = vec![
        hole.clone(),
        extrude.clone(),
        thread(40, 10),
        thread(50, 20),
        thread(60, 10),
    ];
    assert_eq!(holes(&two), [None, None, None]);
    let undecoded = |stream: &str| {
        vec![
            hole.clone(),
            extrude.clone(),
            thread(40, 10),
            thread(50, 20),
            DesignParameterScope::try_empty(
                &format!("f3d:{stream}/BulkStream.dat:thread#60"),
                DesignScopePayload::Thread(None),
                60,
            )
            .unwrap(),
        ]
    };
    assert_eq!(holes(&undecoded("Design")), [None, None, None]);
    assert_eq!(holes(&undecoded("Design2")), [hole_feature, None, None]);
    let unlisted = [extrude, thread(40, 10), hole, thread(50, 20)];
    assert_eq!(holes(&unlisted), [None, None, None]);
}

#[test]
fn an_axis_parameter_with_an_ambiguous_owner_is_a_loss_and_keeps_its_definition() {
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use cadmpeg_f3d_native::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};

    let mut axis = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:axis#10",
        DesignFeatureKind::WorkAxis,
        10,
    )
    .unwrap();
    crate::design::test_support::name_scope_references(&mut axis, [30, 40]);
    let owner = |record: u32, parameter: u32, local_ordinal: u32| {
        DesignParameterOwner::try_from(DesignParameterOwnerWire {
            frame_length: 99,
            class_tag: "302".to_owned().try_into().unwrap(),
            local_ordinal,
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap(),
            parameter_record_index: parameter,
            variant: None,
            companion_record_index: record + 1,
            ..crate::design::test_support::parameter_owner_wire(
                "f3d:Design/BulkStream.dat",
                10,
                record,
            )
        })
        .unwrap()
    };
    let timelines =
        crate::design::test_support::synthetic_feature_timelines(std::slice::from_ref(&axis));
    let scopes = [axis];
    let feature = Owner::Feature(crate::record_ids::neutral_feature_id(&scopes[0]));
    let parameters = [
        parameter(29, "d1", "2", Some(30)),
        parameter(39, "d2", "2", Some(40)),
    ];
    for (backlink, charged) in [(29, false), (32, true)] {
        let owners = [owner(30, backlink, 0), owner(40, 39, 1)];
        let inputs = Inputs {
            parameters: &parameters,
            owners: &owners,
            scopes: &scopes,
            ordinals: crate::design::features::ordinals(
                &scopes,
                crate::design::test_support::order_of(&timelines),
            ),
            ..Inputs::default()
        };
        let mut losses = Vec::new();
        let stated = read(&inputs, &mut losses);
        let named = |name: &str| {
            stated
                .iter()
                .find(|parameter| parameter.name == name)
                .unwrap_or_else(|| panic!("parameter {name}"))
        };
        assert_eq!(named("d1").expression, "2");
        assert_eq!(named("d1").owner == feature, !charged);
        assert_eq!(named("d2").owner, feature);
        let charges = losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::F3dLossCode::FeatureWorkAxisBindingUnresolved.kind()
            })
            .collect::<Vec<_>>();
        assert_eq!(charges.len(), usize::from(charged), "{losses:?}");
        assert!(charges
            .iter()
            .all(|loss| loss.message.contains(&parameters[0].id)));
    }
}

mod joint_origins {
    use crate::design::parameters::{read, Host, Inputs, Owner, Parameter};
    use crate::design::test_support::{name_scope_references, synthetic_feature_timelines};
    use crate::record_ids::neutral_feature_id;
    use cadmpeg_f3d_native::records::feature::assembly::{
        DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
        DesignAssemblyOperandQualifier, DesignQualifiedAssemblyOperand,
    };
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayload,
    };
    use cadmpeg_f3d_native::records::parameters::{
        DesignParameter, DesignParameterOwner, DesignParameterOwnerWire,
    };
    use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

    fn id(stream: &str, record: u32) -> String {
        format!("f3d:{stream}/BulkStream.dat:scope#{record}")
    }

    fn assemble(
        stream: &str,
        record: u32,
        form: DesignAssemblyAlignmentForm,
    ) -> DesignParameterScope {
        DesignParameterScope::try_empty(
            &id(stream, record),
            DesignScopePayload::Assemble(Some(
                DesignAssemblyAlignment::try_new(0.0, [0.0; 3], Vec::new(), Some(form)).unwrap(),
            )),
            record,
        )
        .unwrap()
    }

    fn frame(reference_record_index: u32) -> DesignAssemblyOperandFrame {
        DesignAssemblyOperandFrame {
            reference_record_index,
            reference_offset: 0,
            transform: SketchPlacementMatrix::IDENTITY,
            transform_offset: 0,
        }
    }

    fn joint(stream: &str, record: u32, origins: [u32; 2]) -> DesignParameterScope {
        let frames = origins.map(frame);
        assemble(
            stream,
            record,
            DesignAssemblyAlignmentForm::Frames { frames },
        )
    }

    fn origin(record: u32) -> DesignParameterScope {
        let mut origin = DesignParameterScope::try_empty(
            &id("Design", record),
            DesignFeatureKind::JointOrigin,
            record,
        )
        .unwrap();
        origin.with_joint_origin_transform(SketchPlacementMatrix::IDENTITY);
        origin
    }

    fn owner(record: u32, scope: u32, local_ordinal: u32) -> DesignParameterOwner {
        DesignParameterOwner::try_from(DesignParameterOwnerWire {
            frame_length: if scope == 0 { 68 } else { 99 },
            class_tag: "302".to_owned().try_into().unwrap(),
            local_ordinal,
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap(),
            parameter_record_index: record - 1,
            variant: None,
            companion_record_index: record + 1,
            ..crate::design::test_support::parameter_owner_wire(
                "f3d:Design/BulkStream.dat",
                scope,
                record,
            )
        })
        .unwrap()
    }

    fn host(joint: &DesignParameterScope, created_together: bool) -> Host {
        Host::Joint {
            feature: neutral_feature_id(joint),
            created_together,
        }
    }

    fn host_of_created(created: &[(u32, Option<u64>)]) -> Option<Host> {
        let mut scopes = [joint("Design", 10, [20, 30]), origin(20)];
        let mut parameters = Vec::new();
        let mut owners = Vec::new();
        let mut companions = Vec::new();
        for (record, &(scope, time)) in (101..).step_by(10).zip(created) {
            let name = format!("d{record}");
            let kind = if scope == 20 {
                "OffsetX"
            } else {
                "alignOffsetX"
            };
            let owner_index = Some(record + 1);
            parameters.push(super::parameter_of_kind(
                kind,
                record,
                &name,
                "2",
                owner_index,
            ));
            owners.push(owner(record + 1, scope, 0));
            companions.extend(time.map(|time| {
                cadmpeg_f3d_native::records::parameters::DesignParameterCompanion::unbound(
                    format!("f3d:Design/BulkStream.dat:design-parameter-companion#{record}"),
                    0,
                    "303".to_owned().try_into().unwrap(),
                    record + 2,
                    record + 1,
                    std::num::NonZeroU64::new(time).unwrap(),
                    42,
                )
            }));
        }
        let listed = owners
            .iter()
            .filter(|owner| owner.scope_record_index() == 20)
            .map(DesignParameterOwner::record_index)
            .collect::<Vec<_>>();
        name_scope_references(&mut scopes[1], listed);
        let timelines = synthetic_feature_timelines(&scopes[..1]);
        let stated = read(
            &Inputs {
                parameters: &parameters,
                owners: &owners,
                companions: &companions,
                scopes: &scopes,
                ordinals: crate::design::features::ordinals(
                    &scopes,
                    crate::design::test_support::order_of(&timelines),
                ),
                ..Inputs::default()
            },
            &mut Vec::new(),
        );
        stated
            .into_iter()
            .find(|parameter| parameter.role.as_deref() == Some("OffsetX"))
            .unwrap()
            .host
    }

    #[test]
    fn the_creation_times_show_a_joint_that_is_created_with_its_joint_origin() {
        let joint = joint("Design", 10, [20, 30]);
        for (created, together) in [
            (&[(10, Some(5)), (20, Some(6))][..], true),
            (&[(20, Some(5)), (10, Some(6)), (20, Some(7))], true),
            (&[(10, Some(5)), (20, Some(5))], true),
            (
                &[(40, Some(4)), (10, Some(5)), (20, Some(6)), (40, Some(7))],
                true,
            ),
            (&[(10, Some(5)), (40, Some(6)), (20, Some(7))], false),
            (&[(10, Some(5)), (20, Some(6)), (40, Some(6))], false),
            (&[(10, Some(5)), (20, None)], false),
            (&[(10, None), (20, Some(5))], false),
            (&[(20, Some(5))], false),
        ] {
            assert_eq!(
                host_of_created(created),
                Some(host(&joint, together)),
                "{created:?}"
            );
        }
    }

    fn stated(
        scopes: &[DesignParameterScope],
        listed: &[DesignParameterScope],
        local_ordinal: u32,
        owned: &[(&str, &str, &str, u32)],
    ) -> Vec<Parameter> {
        let mut parameters = Vec::new();
        let mut owners = Vec::new();
        for (record, (kind, name, expression, scope)) in (101..).step_by(10).zip(owned) {
            let owner_record = Some(record + 1);
            parameters.push(super::parameter_of_kind(
                kind,
                record,
                name,
                expression,
                owner_record,
            ));
            owners.push(owner(record + 1, *scope, local_ordinal));
        }
        let mut scopes = scopes.to_vec();
        for scope in &mut scopes {
            if scope.assembly_alignment().is_none() {
                let listed = owners
                    .iter()
                    .filter(|owner| owner.scope_record_index() == scope.record_index)
                    .map(DesignParameterOwner::record_index)
                    .collect::<Vec<_>>();
                name_scope_references(scope, listed);
            }
        }
        read_records(&scopes, listed, &parameters, &owners)
    }

    fn read_records(
        scopes: &[DesignParameterScope],
        listed: &[DesignParameterScope],
        parameters: &[DesignParameter],
        owners: &[DesignParameterOwner],
    ) -> Vec<Parameter> {
        let timelines = synthetic_feature_timelines(listed);
        read(
            &Inputs {
                parameters,
                owners,
                scopes,
                ordinals: crate::design::features::ordinals(
                    scopes,
                    crate::design::test_support::order_of(&timelines),
                ),
                ..Inputs::default()
            },
            &mut Vec::new(),
        )
    }

    fn owned_by(
        scopes: &[DesignParameterScope],
        listed: &[DesignParameterScope],
    ) -> (Owner, Option<Host>) {
        let [parameter] = &stated(scopes, listed, 0, &[("AngleZ", "d1", "2", 20)])[..] else {
            panic!("one parameter")
        };
        (parameter.owner.clone(), parameter.host.clone())
    }

    #[test]
    fn a_parameter_of_an_unlisted_joint_origin_records_the_one_joint_that_names_it() {
        let joint_10 = joint("Design", 10, [20, 30]);
        let hosted = (
            Owner::Feature(neutral_feature_id(&origin(20))),
            Some(host(&joint_10, false)),
        );
        let unresolved = (Owner::Unresolved(102), None);
        for (scopes, expected) in [
            (vec![joint_10.clone(), origin(20)], &hosted),
            (vec![joint("Design", 10, [30, 20]), origin(20)], &hosted),
            (vec![joint("Design", 10, [20, 20]), origin(20)], &hosted),
            (vec![joint("Design", 10, [30, 40]), origin(20)], &unresolved),
            (
                vec![joint_10.clone(), joint("Design", 11, [20, 40]), origin(20)],
                &unresolved,
            ),
            (
                vec![joint_10.clone(), joint("Design2", 11, [20, 40]), origin(20)],
                &hosted,
            ),
            (
                vec![
                    joint_10.clone(),
                    DesignParameterScope::try_empty(
                        &id("Design", 20),
                        DesignFeatureKind::Extrude,
                        20,
                    )
                    .unwrap(),
                ],
                &unresolved,
            ),
        ] {
            assert_eq!(&owned_by(&scopes, &scopes[..1]), expected, "{scopes:?}");
        }
    }

    #[test]
    fn the_datum_envelope_of_another_joint_also_names_a_joint_origin() {
        let envelope = assemble(
            "Design",
            11,
            DesignAssemblyAlignmentForm::DatumEnvelope {
                joint_origin_scope_record_index: 20,
            },
        );
        let scopes = [envelope.clone(), origin(20)];
        assert_eq!(
            owned_by(&scopes, &scopes[..1]),
            (Owner::Feature(neutral_feature_id(&scopes[1])), None)
        );
        let scopes = [joint("Design", 10, [20, 30]), envelope, origin(20)];
        assert_eq!(
            owned_by(&scopes, &scopes[..1]),
            (Owner::Unresolved(102), None)
        );
    }

    #[test]
    fn an_as_built_scope_that_names_a_joint_origin_gives_no_host() {
        let named = joint("Design", 10, [20, 30]);
        let alignment = named.assembly_alignment().unwrap().clone();
        let as_built = DesignParameterScope::try_empty(
            &id("Design", 10),
            DesignScopePayload::AsBuilt(Some(alignment)),
            10,
        )
        .unwrap();
        let mut other = as_built.clone();
        other.id = id("Design", 11);
        other.record_index = 11;
        for scopes in [vec![as_built, origin(20)], vec![named, other, origin(20)]] {
            assert_eq!(
                owned_by(&scopes, &scopes[..1]),
                (Owner::Unresolved(102), None)
            );
        }
    }

    #[test]
    fn a_listed_joint_origin_and_an_unlisted_joint_give_no_host() {
        let scopes = [joint("Design", 10, [20, 30]), origin(20)];
        assert_eq!(
            owned_by(&scopes, &scopes),
            (Owner::Feature(neutral_feature_id(&scopes[1])), None)
        );
        let extrude =
            DesignParameterScope::try_empty(&id("Design", 40), DesignFeatureKind::Extrude, 40)
                .unwrap();
        let scopes = [extrude, joint("Design", 10, [20, 30]), origin(20)];
        assert_eq!(
            owned_by(&scopes, &scopes[..1]),
            (Owner::Unresolved(102), None)
        );
    }

    #[test]
    fn a_joint_scope_without_a_decoded_operand_names_no_joint_origin() {
        let alignment = DesignAssemblyAlignment::try_new(0.0, [0.0; 3], Vec::new(), None).unwrap();
        for undecoded in [None, Some(alignment)] {
            let payload = DesignScopePayload::Assemble(undecoded);
            let undecoded =
                DesignParameterScope::try_empty(&id("Design", 11), payload, 11).unwrap();
            let scopes = [joint("Design", 10, [20, 30]), undecoded, origin(20)];
            let host = host(&scopes[0], false);
            assert_eq!(owned_by(&scopes, &scopes[..2]).1, Some(host));
        }
    }

    #[test]
    fn a_joint_takes_only_the_placement_parameters_of_its_joint_origin() {
        let scopes = [joint("Design", 10, [20, 30]), origin(20)];
        let kinds = ["OffsetX", "OffsetY", "OffsetZ", "AngleZ", "ExtraOffset"];
        let owned = kinds.map(|kind| (kind, kind, "2", 20));
        let hosted = stated(&scopes, &scopes[..1], 0, &owned)
            .iter()
            .map(|parameter| (parameter.role.clone().unwrap(), parameter.host.is_some()))
            .collect::<std::collections::BTreeMap<_, _>>();
        for kind in kinds {
            assert_eq!(hosted[kind], kind != "ExtraOffset", "{kind}");
        }
    }

    #[test]
    fn an_owner_without_a_scope_gives_its_parameter_no_joint() {
        let scopes = [joint("Design", 10, [20, 30]), origin(20)];
        let owned = [("OffsetX", "d1", "2", 0), ("OffsetX", "d2", "2", 20)];
        let stated = stated(&scopes, &scopes[..1], 0, &owned);
        let owners = stated.iter().map(|parameter| parameter.owner.clone());
        assert_eq!(
            owners.collect::<Vec<_>>(),
            [
                Owner::Document,
                Owner::Feature(neutral_feature_id(&scopes[1])),
            ]
        );
    }

    #[test]
    fn a_local_ordinal_without_a_successor_does_not_reject_the_parameters_of_a_joint_origin() {
        let scopes = [joint("Design", 10, [20, 30]), origin(20)];
        let owned = ["OffsetY", "OffsetX"].map(|kind| (kind, kind, "2", 20));
        let mut stated = stated(&scopes, &scopes[..1], u32::MAX, &owned);
        stated.sort_by_key(|parameter| parameter.ordinal);
        let kinds = stated
            .iter()
            .filter_map(|parameter| parameter.role.as_deref());
        assert_eq!(kinds.collect::<Vec<_>>(), ["OffsetX", "OffsetY"]);
    }

    #[test]
    fn a_joint_takes_only_a_parameter_whose_name_no_other_parameter_of_the_stream_has() {
        let extrude = |record| {
            DesignParameterScope::try_empty(
                &id("Design", record),
                DesignFeatureKind::Extrude,
                record,
            )
            .unwrap()
        };
        let scopes = [
            extrude(40),
            joint("Design", 10, [20, 30]),
            extrude(50),
            origin(20),
        ];
        let operand = ("OffsetX", "d1", "3", 20);
        let user = ("AlongDistance", "d2", "d1 * 2", 50);
        for (scope, taken) in [(None, true), (Some(40), false), (Some(10), false)] {
            let mut owned = vec![operand, user];
            owned.extend(scope.map(|scope| ("AlongDistance", "d1", "2", scope)));
            let stated = stated(&scopes, &scopes[..3], 0, &owned);
            let by_role = |role: &str, name: &str| {
                stated
                    .iter()
                    .find(|found| found.role.as_deref() == Some(role) && found.name == name)
            };
            let operand = by_role("OffsetX", "d1").unwrap();
            assert_eq!(operand.host.is_some(), taken);
            assert_eq!(operand.owner.feature().is_some(), taken);
            let source = by_role("AlongDistance", "d1").unwrap_or(operand);
            let user = by_role("AlongDistance", "d2").unwrap();
            assert_eq!(user.dependencies, std::slice::from_ref(&source.id));
        }
    }

    #[test]
    fn a_rigid_group_member_after_the_second_also_names_a_joint_origin() {
        let member = |reference_record_index| DesignQualifiedAssemblyOperand {
            frame: frame(reference_record_index),
            qualifier: DesignAssemblyOperandQualifier::JointOrigin {
                scope_record_index: reference_record_index,
                class_tag: "307".to_owned().try_into().unwrap(),
                byte_offset: 0,
                paired_class_tag: "264".to_owned().try_into().unwrap(),
                paired_byte_offset: 366,
            },
        };
        let group = |third| {
            let form = DesignAssemblyAlignmentForm::Qualified([member(40), member(50)]);
            let alignment = DesignAssemblyAlignment::try_new(0.0, [0.0; 3], Vec::new(), Some(form))
                .unwrap()
                .with_additional_members(vec![member(third)])
                .unwrap();
            let payload = DesignScopePayload::AsBuilt(Some(alignment));
            DesignParameterScope::try_empty(&id("Design", 11), payload, 11).unwrap()
        };
        for (third, hosted) in [(20, false), (60, true)] {
            let scopes = [joint("Design", 10, [20, 30]), group(third), origin(20)];
            assert_eq!(owned_by(&scopes, &scopes[..2]).1.is_some(), hosted);
        }
    }

    #[test]
    fn a_detached_owner_gives_its_parameter_no_joint() {
        let mut scopes = [joint("Design", 10, [20, 30]), origin(20)];
        let parameters = [super::parameter_of_kind(
            "OffsetX",
            101,
            "d1",
            "2",
            Some(102),
        )];
        let owners = [owner(102, 20, 0)];
        for named in [false, true] {
            if named {
                name_scope_references(&mut scopes[1], [102]);
            }
            let stated = read_records(&scopes, &scopes[..1], &parameters, &owners);
            assert_eq!(stated[0].host.is_some(), named);
            assert_eq!(stated[0].owner == Owner::Unresolved(102), !named);
        }
    }

    #[test]
    fn a_user_parameter_with_the_name_keeps_a_parameter_from_the_joint_only_in_its_stream() {
        let mut scopes = [joint("Design", 10, [20, 30]), origin(20)];
        name_scope_references(&mut scopes[1], [102]);
        let operand = super::parameter_of_kind("OffsetX", 101, "d1", "2", Some(102));
        let user = super::parameter(1, "d1", "2", None);
        let mut other = user.clone();
        other.id = "f3d:Other/BulkStream.dat:design-parameter#1".into();
        for (user, taken) in [(user, false), (other, true)] {
            let parameters = [user, operand.clone()];
            let stated = read_records(&scopes, &scopes[..1], &parameters, &[owner(102, 20, 0)]);
            let operand = stated.iter().find(|found| found.role.is_some()).unwrap();
            assert_eq!(operand.host.is_some(), taken);
        }
    }

    #[test]
    fn the_document_parameters_keep_their_order_beside_the_parameters_of_a_joint_operand() {
        let mut scopes = [joint("Design", 10, [20, 30]), origin(20)];
        name_scope_references(&mut scopes[1], [102]);
        let parameters = [
            super::parameter(100, "Width", "Depth * 2", None),
            super::parameter_of_kind("OffsetX", 101, "d1", "Width", Some(102)),
            super::parameter(110, "Depth", "2", None),
            super::parameter(120, "Height", "2", None),
        ];
        let order = |listed: &[DesignParameterScope]| {
            let mut stated = read_records(&scopes, listed, &parameters, &[owner(102, 20, 0)]);
            let hosted = stated.iter().any(|parameter| parameter.host.is_some());
            stated.retain(|parameter| parameter.owner == Owner::Document);
            let ids = stated.iter().map(|parameter| parameter.id.clone());
            let ids = ids.collect::<Vec<_>>();
            stated.sort_by_key(|parameter| parameter.ordinal);
            let names = stated.into_iter().map(|parameter| parameter.name);
            (hosted, ids, names.collect::<Vec<_>>())
        };
        let (hosted, ids, names) = order(&scopes[..1]);
        assert!(hosted);
        assert_eq!(names, ["Width", "Depth", "Height"]);
        assert_eq!(order(&[]), (false, ids, names));
    }

    #[test]
    fn a_joint_origin_parameter_binds_names_at_the_position_of_its_joint() {
        let extrude = |record| {
            DesignParameterScope::try_empty(
                &id("Design", record),
                DesignFeatureKind::Extrude,
                record,
            )
            .unwrap()
        };
        let scopes = [
            extrude(40),
            joint("Design", 10, [20, 30]),
            extrude(50),
            origin(20),
        ];
        let stated = stated(
            &scopes,
            &scopes[..3],
            0,
            &[
                ("AlongDistance", "d1", "2", 40),
                ("AlongDistance", "d1", "3", 50),
                ("OffsetX", "d2", "d1 * 2", 20),
            ],
        );
        let of = |scope: &DesignParameterScope| {
            let feature = neutral_feature_id(scope);
            stated
                .iter()
                .find(|parameter| parameter.owner.feature() == Some(&feature))
                .unwrap()
        };
        assert_eq!(of(&scopes[3]).dependencies, [of(&scopes[0]).id.clone()]);
    }
}

#[test]
fn a_parameter_with_no_units_token_has_real_quantity() {
    use cadmpeg_ir::design::units::Quantity;
    use cadmpeg_ir::scalar::FiniteReal;

    let value = FiniteReal::new(4.0).unwrap();
    let parameter = super::Parameter {
        id: cadmpeg_ir::design::ids::ParameterId::mint("f3d:Design:param#1").unwrap(),
        record: "f3d:Design/BulkStream.dat:design-parameter#1".into(),
        owner: Owner::Document,
        ordinal: 1,
        name: "steps".into(),
        expression: "4".into(),
        value: super::Value::Number {
            value,
            unit: Some("No Units".into()),
        },
        display: None,
        dependencies: Vec::new(),
        role: None,
        host: None,
        comment: None,
        driven: None,
    };
    assert_eq!(parameter.quantity(), Some((Quantity::REAL, value)));
}

#[test]
fn breaking_a_parameter_dependency_cycle_emits_a_loss_note() {
    let records = [parameter(1, "A", "B", None), parameter(2, "B", "A", None)];
    let mut losses = Vec::new();
    let stated = read(
        &Inputs {
            parameters: &records,
            ..Inputs::default()
        },
        &mut losses,
    );
    assert!(
        stated
            .iter()
            .any(|parameter| parameter.dependencies.is_empty()),
        "expected cycle-closing edge to be dropped: {stated:?}"
    );
    assert!(
        losses.iter().any(|loss| {
            loss.code == crate::loss::F3dLossCode::ParameterDependencyCycleBroken.kind()
        }),
        "expected ParameterDependencyCycleBroken loss note when a cyclic parameter dependency is dropped: {losses:?}"
    );
}
