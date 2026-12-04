// SPDX-License-Identifier: Apache-2.0

use super::{read, Inputs};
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
    let width = crate::ids::neutral_parameter_id(&parameters[0]);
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
        super::Owner::Feature(crate::ids::neutral_feature_id(&scopes[1]))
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
