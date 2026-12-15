// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use cadmpeg_ir::design::ids::FeatureId;

use super::{bind_names, read, Inputs, Owner};
use crate::records::parameters::{DesignParameter, DesignParameterDraft, DesignParameterSource};

fn parameter(
    record_index: u32,
    name: &str,
    expression: &str,
    owner: Option<u32>,
) -> DesignParameter {
    let kind = owner.map_or("User Parameter", |_| "AlongDistance");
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
    )
    .unwrap();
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
    let stated = read(&inputs, &mut Vec::new()).unwrap();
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
    use crate::records::feature::assembly::{DesignAssemblyAlignment, DesignAssemblyAlignmentForm};
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    use crate::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};
    use crate::records::sketch_placement::SketchPlacementMatrix;

    let mut envelope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:assembly#10",
        DesignFeatureKind::Assemble,
        10,
    );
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
    let mut origin = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:joint-origin#20",
        DesignFeatureKind::JointOrigin,
        20,
    );
    origin.with_joint_origin_transform(SketchPlacementMatrix::IDENTITY);
    let timelines =
        crate::design::test_support::synthetic_feature_timelines(std::slice::from_ref(&envelope));
    let scopes = [envelope, origin];
    let parameters = [parameter(29, "Offset", "2", Some(30))];
    let owners = [DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: "f3d:Design/BulkStream.dat:design-parameter-owner#30".into(),
        byte_offset: 0,
        frame_length: 99,
        class_tag: "302".to_owned().try_into().unwrap(),
        record_index: 30,
        scope_record_index: 10,
        local_ordinal: 0,
        evaluated_value: 2.0,
        evaluated_value_offset: 40,
        parameter_record_index: 29,
        owned_ordinal: 0,
        variant: None,
        companion_record_index: 31,
    })
    .unwrap()];
    let inputs = Inputs {
        parameters: &parameters,
        owners: &owners,
        scopes: &scopes,
        ordinals: crate::design::features::ordinals(&scopes, &timelines),
        ..Inputs::default()
    };
    assert_eq!(
        read(&inputs, &mut vec![]).unwrap()[0].owner,
        super::Owner::Feature(crate::record_ids::neutral_feature_id(&scopes[1]))
    );

    let unlisted = Inputs {
        ordinals: crate::design::features::ordinals(&scopes, &[]),
        ..inputs
    };
    assert_eq!(
        read(&unlisted, &mut vec![]).unwrap()[0].owner,
        super::Owner::Unresolved(30)
    );
}

#[test]
fn a_parameter_of_the_thread_of_a_hole_records_the_hole() {
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayload,
    };
    use crate::records::feature::thread::{DesignThreadConstruction, DesignThreadForm};
    use crate::records::identity::Located;
    use crate::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};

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
        DesignParameterScope::empty(
            &format!("f3d:Design/BulkStream.dat:thread#{record}"),
            DesignScopePayload::Thread(Some(construction)),
            record,
        )
    };
    let hole = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:hole#10",
        DesignFeatureKind::Hole,
        10,
    );
    let extrude = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:extrude#20",
        DesignFeatureKind::Extrude,
        20,
    );
    let owner = |record: u32, scope: u32| {
        DesignParameterOwner::try_from(DesignParameterOwnerWire {
            id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{record}"),
            byte_offset: 0,
            frame_length: 99,
            class_tag: "302".to_owned().try_into().unwrap(),
            record_index: record,
            scope_record_index: scope,
            local_ordinal: 0,
            evaluated_value: 0.4,
            evaluated_value_offset: 40,
            parameter_record_index: record - 1,
            owned_ordinal: 0,
            variant: None,
            companion_record_index: record + 1,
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
            ordinals: crate::design::features::ordinals(scopes, &timelines),
            ..Inputs::default()
        };
        let stated = read(&inputs, &mut vec![]).unwrap();
        ["d5", "d6", "d7"].map(|name| {
            let parameter = stated.iter().find(|parameter| parameter.name == name);
            parameter.and_then(|parameter| parameter.hole.clone())
        })
    };
    let hole_feature = Some(crate::record_ids::neutral_feature_id(&hole));
    let one = [
        hole.clone(),
        extrude.clone(),
        thread(40, 10),
        thread(50, 20),
    ];
    assert_eq!(holes(&one), [hole_feature.clone(), None, None]);
    let two = [
        hole.clone(),
        extrude.clone(),
        thread(40, 10),
        thread(50, 20),
        thread(60, 10),
    ];
    assert_eq!(holes(&two), [None, None, None]);
    let undecoded = |stream: &str| {
        [
            hole.clone(),
            extrude.clone(),
            thread(40, 10),
            thread(50, 20),
            DesignParameterScope::empty(
                &format!("f3d:{stream}/BulkStream.dat:thread#60"),
                DesignScopePayload::Thread(None),
                60,
            ),
        ]
    };
    assert_eq!(holes(&undecoded("Design")), [None, None, None]);
    assert_eq!(holes(&undecoded("Design2")), [hole_feature, None, None]);
    let unlisted = [extrude, thread(40, 10), hole, thread(50, 20)];
    assert_eq!(holes(&unlisted), [None, None, None]);
}
