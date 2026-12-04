use super::*;
use cadmpeg_core::serde_erase::json;

fn partial() -> FormConstruction {
    let native = |key| NativeId::mint(format!("test:stream:record#{key}")).unwrap();
    FormConstruction::try_new(
        FormInputs {
            parameters: BTreeMap::from([(
                cadmpeg_core::nonblank_literal!("width"),
                "width / 2".into(),
            )]),
            references: vec![native(1), native(1)],
            lists: vec![FormNativeList {
                source: FormInputPath {
                    references: NonEmptyMembers::try_from(vec![native(1)]).unwrap(),
                },
                role: FormListRole::CageObjects,
                declared_count: 3,
                members: vec![FormNativeMember {
                    ordinal: 2,
                    reference: native(99),
                }],
            }],
            ..FormInputs::default()
        },
        vec![
            FormCageObservation {
                paths: vec![FormInputPath {
                    references: NonEmptyMembers::try_from(vec![native(1), native(99)]).unwrap(),
                }],
                binding: FormCageBinding::Decoded {
                    cage: SubdId::mint("test:model:subd#1").unwrap(),
                    resource: Some(FormResource {
                        source: native(99),
                        entry: cadmpeg_core::nonblank_literal!("asset/TSplines.BlobParts/cage.tsm"),
                    }),
                },
            },
            FormCageObservation {
                paths: Vec::new(),
                binding: FormCageBinding::Decoded {
                    cage: SubdId::mint("test:model:subd#candidate").unwrap(),
                    resource: None,
                },
            },
        ],
        FormMembership::Partial {
            cardinality: Some(3),
            order: FormOrder::Unknown,
            members: vec![FormMember {
                observation: FormObservationIndex(0),
                ordinal: Some(0),
            }],
        },
    )
    .unwrap()
}

fn no_inputs() -> serde_json::Value {
    json::to_value(FormInputs::default()).unwrap()
}

fn form_wire(kind: &str, cages: serde_json::Value, inputs: serde_json::Value) -> serde_json::Value {
    let mut form = cadmpeg_core::json!({"cages": {"kind": kind}});
    form["cages"]["value"] = cages;
    form["inputs"] = inputs;
    form
}

#[test]
fn complete_form_arrays_retain_their_v10_values() {
    for cages in [
        cadmpeg_core::json!([]),
        cadmpeg_core::json!(["test:model:subd#1", "test:model:subd#2"]),
    ] {
        let value = form_wire("complete", cages, no_inputs());
        let operation: FormConstruction = json::from_value(value.clone()).unwrap();
        assert_eq!(json::to_value(operation).unwrap(), value);
    }
    let unknown = json::to_value(FormConstruction::default()).unwrap();
    let cages = &unknown["cages"];
    assert_eq!(cages["kind"], "retained");
    assert_eq!(cages["value"]["membership"]["kind"], "partial");
    assert!(cages["value"]["membership"].get("cardinality").is_none());
}

#[test]
fn partial_and_complete_forms_retain_inputs_candidates_and_certainty() {
    let construction = partial();
    let value = json::to_value(construction.clone()).unwrap();
    assert_eq!(
        json::from_value::<FormConstruction>(value).unwrap(),
        construction.clone()
    );
    let complete = FormConstruction::try_new(
        construction.inputs.clone(),
        construction.observations.clone(),
        FormMembership::Complete {
            members: vec![FormObservationIndex(0)],
            order: FormKnownOrder::Assumed,
            certainty: FormKnownOrder::Assumed,
        },
    )
    .unwrap();
    let value = json::to_value(complete.clone()).unwrap();
    assert_eq!(
        value["cages"],
        cadmpeg_core::json!({"kind": "complete", "value": ["test:model:subd#1"]})
    );
    assert!(value["cage_inputs"].is_object());
    assert_eq!(
        json::from_value::<FormConstruction>(value.clone()).unwrap(),
        complete
    );
    let mut conflicting = value;
    conflicting["cages"]["value"] = cadmpeg_core::json!([]);
    assert!(json::from_value::<FormConstruction>(conflicting).is_err());
    assert_eq!(construction.referenced_cages().count(), 2);
    assert_eq!(construction.committed_cages().count(), 1);
}

#[test]
fn form_admission_rejects_invalid_members_and_native_positions() {
    let construction = partial();
    for members in [
        vec![FormMember {
            observation: FormObservationIndex(9),
            ordinal: Some(0),
        }],
        vec![FormMember {
            observation: FormObservationIndex(0),
            ordinal: Some(3),
        }],
        vec![
            FormMember {
                observation: FormObservationIndex(0),
                ordinal: Some(1),
            },
            FormMember {
                observation: FormObservationIndex(1),
                ordinal: Some(1),
            },
        ],
        vec![
            FormMember {
                observation: FormObservationIndex(0),
                ordinal: None
            };
            2
        ],
    ] {
        assert!(FormConstruction::try_new(
            construction.inputs.clone(),
            construction.observations.clone(),
            FormMembership::Partial {
                cardinality: Some(3),
                order: FormOrder::Source,
                members
            }
        )
        .is_err());
    }
    let mut inputs = construction.inputs.clone();
    let repeated = inputs.lists[0].members[0].clone();
    inputs.lists[0].members.push(repeated);
    assert!(FormConstruction::try_new(
        inputs,
        construction.observations.clone(),
        construction.membership.clone()
    )
    .is_err());
    let mut observations = construction.observations.clone();
    observations.push(observations[0].clone());
    assert!(FormConstruction::try_new(
        construction.inputs.clone(),
        observations,
        construction.membership.clone()
    )
    .is_err());
    let FormCageBinding::Decoded {
        resource: Some(resource),
        ..
    } = &construction.observations[0].binding
    else {
        panic!("resource");
    };
    let mut observations = construction.observations.clone();
    if let FormCageBinding::Decoded {
        resource: other, ..
    } = &mut observations[1].binding
    {
        *other = Some(resource.clone());
    }
    assert!(FormConstruction::try_new(
        construction.inputs.clone(),
        observations,
        construction.membership.clone()
    )
    .is_err());
    let mut observations = construction.observations.clone();
    observations.push(FormCageObservation {
        paths: Vec::new(),
        binding: FormCageBinding::Undecoded {
            resource: resource.clone(),
            availability: FormResourceAvailability::ActiveUndecoded,
        },
    });
    assert!(FormConstruction::try_new(
        construction.inputs.clone(),
        observations,
        construction.membership.clone()
    )
    .is_err());
    let mut unknown = form_wire("complete", cadmpeg_core::json!([]), no_inputs());
    unknown["unknown"] = 1.into();
    let mut null_inputs = form_wire("complete", cadmpeg_core::json!([]), no_inputs());
    null_inputs["cage_inputs"] = serde_json::Value::Null;
    let valid = form_wire("complete", cadmpeg_core::json!([]), no_inputs()).to_string();
    let duplicate_parameters = valid.replace(
        r#""parameters":{}"#,
        r#""parameters":{"width":"a","width":"b"}"#,
    );
    assert_ne!(duplicate_parameters, valid);
    for value in [
        unknown.to_string(),
        null_inputs.to_string(),
        duplicate_parameters,
    ] {
        assert!(serde_json::from_str::<FormConstruction>(&value).is_err());
    }
}

#[test]
fn known_bindings_can_have_unknown_membership_and_inactive_resources_cannot_be_members() {
    let construction = partial();
    let candidates = FormConstruction::try_new(
        construction.inputs.clone(),
        construction.observations.clone(),
        FormMembership::Partial {
            cardinality: None,
            order: FormOrder::Unknown,
            members: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(candidates.referenced_cages().count(), 2);
    assert_eq!(candidates.committed_cages().count(), 0);
    let resource = FormResource {
        source: NativeId::mint("test:stream:record#unavailable").unwrap(),
        entry: cadmpeg_core::nonblank_literal!("asset/cage.tsm"),
    };
    for complete in [false, true] {
        let membership = if complete {
            FormMembership::Complete {
                members: vec![FormObservationIndex(0)],
                order: FormKnownOrder::Source,
                certainty: FormKnownOrder::Source,
            }
        } else {
            FormMembership::Partial {
                cardinality: Some(1),
                order: FormOrder::Source,
                members: vec![FormMember {
                    observation: FormObservationIndex(0),
                    ordinal: Some(0),
                }],
            }
        };
        assert!(FormConstruction::try_new(
            FormInputs::default(),
            vec![FormCageObservation {
                paths: Vec::new(),
                binding: FormCageBinding::Undecoded {
                    resource: resource.clone(),
                    availability: FormResourceAvailability::Inactive
                }
            }],
            membership
        )
        .is_err());
    }
    for cages in [
        cadmpeg_core::json!(["invalid"]),
        cadmpeg_core::json!(["test:model:subd#1", "test:model:subd#1"]),
    ] {
        assert!(
            json::from_value::<FormConstruction>(form_wire("complete", cages, no_inputs()))
                .is_err()
        );
    }
}

#[test]
fn form_candidate_and_native_references_require_checked_identities() {
    let mut invalid_reference = no_inputs();
    invalid_reference["references"] = cadmpeg_core::json!(["invalid"]);
    for value in [
        form_wire(
            "retained",
            cadmpeg_core::json!({"observations":[{"paths":[],"binding":{"kind":"decoded","cage":"invalid"}}],"membership":{"kind":"partial","order":"unknown","members":[]}}),
            no_inputs(),
        ),
        form_wire("complete", cadmpeg_core::json!([]), invalid_reference),
    ] {
        assert!(json::from_value::<FormConstruction>(value).is_err());
    }
}

#[test]
fn complete_form_rejects_contradictory_supplemental_membership_claims() {
    let mut valid = json::to_value(
        FormConstruction::complete(vec![SubdId::mint("test:model:subd#1").unwrap()]).unwrap(),
    )
    .unwrap();
    valid["inputs"]["cardinality_evidence"] = cadmpeg_core::json!([1]);
    valid["inputs"]["position_evidence"] = cadmpeg_core::json!([{"observation": 0, "ordinal": 0}]);
    assert!(json::from_value::<FormConstruction>(valid.clone()).is_ok());
    let mut wrong_count = valid.clone();
    wrong_count["inputs"]["cardinality_evidence"] = cadmpeg_core::json!([2]);
    assert!(json::from_value::<FormConstruction>(wrong_count).is_err());
    let mut wrong_position = valid;
    wrong_position["inputs"]["position_evidence"][0]["ordinal"] = cadmpeg_core::json!(1);
    assert!(json::from_value::<FormConstruction>(wrong_position).is_err());

    let construction = partial();
    let mut inputs = construction.inputs().clone();
    inputs.cardinality_evidence = vec![2, 3];
    inputs.position_evidence = vec![
        FormPositionEvidence {
            source: None,
            observation: FormObservationIndex(0),
            ordinal: 0,
        },
        FormPositionEvidence {
            source: None,
            observation: FormObservationIndex(0),
            ordinal: 1,
        },
    ];
    assert!(FormConstruction::try_new(
        inputs.clone(),
        construction.observations().to_vec(),
        construction.membership().clone()
    )
    .is_err());
    assert!(FormConstruction::try_new(
        inputs,
        construction.observations().to_vec(),
        FormMembership::Partial {
            cardinality: None,
            order: FormOrder::Unknown,
            members: vec![FormMember {
                observation: FormObservationIndex(0),
                ordinal: None
            }]
        }
    )
    .is_ok());
}

#[test]
fn form_wire_rejects_duplicate_evidence_and_invalid_type_claims() {
    let bad = [
        cadmpeg_core::json!({"cages":[],"inputs":{"cardinality_evidence":[0,0]}}),
        cadmpeg_core::json!({"cages":[],"inputs":{"resource_evidence":[{"source":"test:stream:record#1","entry":"literal"},{"source":"test:stream:record#1","entry":"literal"}]}}),
        cadmpeg_core::json!({"cages":["test:model:subd#1"],"inputs":{"position_evidence":[{"observation":0,"ordinal":0},{"observation":0,"ordinal":0}]}}),
        cadmpeg_core::json!({"cages":[],"inputs":{"reference_evidence":[{"source":"test:stream:record#1","role":"body","ordinal":0,"inline_type_guid":"not-a-guid","target":{"kind":"local","target":"test:stream:record#2"}}]}}),
        cadmpeg_core::json!({"cages":[],"inputs":{"reference_runs":[["test:stream:record#1"],["test:stream:record#1","test:stream:record#2"]]}}),
        cadmpeg_core::json!({"cages":[],"inputs":{"reference_evidence":[{"source":"test:stream:record#1","role":"body","ordinal":0,"inline_type_guid":"11111111-1111-4111-8111-111111111111","target":{"kind":"null"}}]}}),
    ];
    let wire = |mut value: serde_json::Value| {
        let cages = value["cages"].take();
        let mut inputs = no_inputs();
        inputs
            .as_object_mut()
            .unwrap()
            .extend(value["inputs"].as_object().unwrap().clone());
        cadmpeg_core::json!({"cages":{"kind":"complete","value":cages},"inputs":inputs})
    };
    for value in bad.into_iter().map(wire) {
        assert!(json::from_value::<FormConstruction>(value).is_err());
    }
    for namespace in ["null", "unreadable", "unvisited"] {
        let value = wire(
            cadmpeg_core::json!({"cages":[],"inputs":{"reference_evidence":[{"source":"test:stream:record#1","role":"body","ordinal":0,"target":{"kind":namespace}}]}}),
        );
        let parsed: FormConstruction = json::from_value(value.clone()).unwrap();
        assert_eq!(json::to_value(parsed).unwrap(), value);
        let mut unexpected = value;
        unexpected["inputs"]["reference_evidence"][0]["target"]["unexpected"] =
            cadmpeg_core::json!(true);
        assert!(json::from_value::<FormConstruction>(unexpected).is_err());
    }
}

#[test]
fn form_reference_group_wire_rejects_null_old_names_and_out_of_range_values() {
    let plain = cadmpeg_core::json!({
        "source": "test:stream:record#1", "role": "body", "ordinal": 0,
        "target": {"kind": "unreadable"}
    });
    let absent: FormNativeReference = json::from_value(plain.clone()).unwrap();
    assert_eq!(absent.group, None);
    assert_eq!(json::to_value(absent.clone()).unwrap(), plain);
    for value in [
        serde_json::Value::Null,
        cadmpeg_core::json!(-1),
        cadmpeg_core::json!(1.5),
    ] {
        let mut bad = plain.clone();
        bad["group"] = value;
        assert!(json::from_value::<FormNativeReference>(bad).is_err());
    }
    let too_large = r#"{"source":"test:stream:record#1","role":"body","ordinal":0,"group":18446744073709551616,"target":{"kind":"unreadable"}}"#;
    assert!(serde_json::from_str::<FormNativeReference>(too_large).is_err());
    let mut old = plain.clone();
    old["run"] = cadmpeg_core::json!(12);
    assert!(json::from_value::<FormNativeReference>(old).is_err());
    let mut maximum = plain;
    maximum["group"] = cadmpeg_core::json!(u64::MAX);
    let maximum: FormNativeReference = json::from_value(maximum).unwrap();
    assert_eq!(
        maximum.group,
        Some(FormReferenceGroup::from_label(u64::MAX))
    );

    let mut inputs = FormInputs {
        reference_evidence: vec![absent.clone(), absent.clone()],
        ..FormInputs::default()
    };
    assert!(FormConstruction::try_new(
        inputs.clone(),
        vec![],
        FormConstruction::default().membership().clone()
    )
    .is_err());
    inputs.reference_evidence[0] = absent.clone().with_group(FormReferenceGroup::from_label(1));
    inputs.reference_evidence[1] = absent.with_group(FormReferenceGroup::from_label(2));
    assert!(FormConstruction::try_new(
        inputs,
        vec![],
        FormConstruction::default().membership().clone()
    )
    .is_ok());
}
#[test]
fn complete_form_rejects_ambiguous_resource_state_evidence() {
    let resource = FormResource {
        source: NativeId::mint("test:stream:record#1").unwrap(),
        entry: cadmpeg_core::nonblank_literal!("literal/cage.tsm"),
    };
    let inputs = FormInputs {
        resource_state_evidence: vec![FormResourceStateEvidence {
            resource: resource.clone(),
            availability: FormResourceAvailability::Ambiguous,
        }],
        ..FormInputs::default()
    };
    let observations = vec![FormCageObservation {
        paths: Vec::new(),
        binding: FormCageBinding::Decoded {
            cage: SubdId::mint("test:model:subd#1").unwrap(),
            resource: Some(resource),
        },
    }];
    assert!(FormConstruction::try_new(
        inputs.clone(),
        observations.clone(),
        FormMembership::Complete {
            members: vec![FormObservationIndex(0)],
            order: FormKnownOrder::Source,
            certainty: FormKnownOrder::Source
        }
    )
    .is_err());
    assert!(FormConstruction::try_new(
        inputs,
        observations,
        FormMembership::Partial {
            cardinality: Some(1),
            order: FormOrder::Source,
            members: vec![FormMember {
                observation: FormObservationIndex(0),
                ordinal: Some(0)
            }]
        }
    )
    .is_ok());
}

#[test]
fn partial_form_rejects_contradictory_current_resource_states() {
    let resource = FormResource {
        source: NativeId::mint("test:stream:record#1").unwrap(),
        entry: cadmpeg_core::nonblank_literal!("literal/cage.tsm"),
    };
    let inputs = FormInputs {
        resource_state_evidence: vec![FormResourceStateEvidence {
            resource: resource.clone(),
            availability: FormResourceAvailability::Inactive,
        }],
        ..FormInputs::default()
    };
    let observation = |availability| FormCageObservation {
        paths: Vec::new(),
        binding: FormCageBinding::Undecoded {
            resource: resource.clone(),
            availability,
        },
    };
    let membership = FormMembership::Partial {
        cardinality: None,
        order: FormOrder::Unknown,
        members: vec![FormMember {
            observation: FormObservationIndex(0),
            ordinal: None,
        }],
    };
    for availability in [
        FormResourceAvailability::Unknown,
        FormResourceAvailability::ActiveUndecoded,
    ] {
        assert!(FormConstruction::try_new(
            inputs.clone(),
            vec![observation(availability)],
            membership.clone()
        )
        .is_err());
    }
    assert!(FormConstruction::try_new(
        inputs,
        vec![observation(FormResourceAvailability::Ambiguous)],
        membership
    )
    .is_ok());
    assert!(FormConstruction::try_new(
        FormInputs::default(),
        vec![
            observation(FormResourceAvailability::Unknown),
            observation(FormResourceAvailability::ActiveUndecoded)
        ],
        FormMembership::Partial {
            cardinality: None,
            order: FormOrder::Unknown,
            members: Vec::new()
        }
    )
    .is_err());
}

#[test]
fn membership_checks_order_and_complete_closure_evidence() {
    let complete = FormConstruction::complete(vec![
        SubdId::mint("test:model:subd#1").unwrap(),
        SubdId::mint("test:model:subd#2").unwrap(),
    ])
    .unwrap();
    let observations = complete.observations().to_vec();
    let partial = |order| FormMembership::Partial {
        cardinality: Some(2),
        order,
        members: vec![
            FormMember {
                observation: FormObservationIndex(0),
                ordinal: Some(1),
            },
            FormMember {
                observation: FormObservationIndex(1),
                ordinal: Some(0),
            },
        ],
    };
    assert!(FormConstruction::try_new(
        FormInputs::default(),
        observations.clone(),
        partial(FormOrder::Source)
    )
    .is_err());
    assert!(FormConstruction::try_new(
        FormInputs::default(),
        observations.clone(),
        partial(FormOrder::Assumed)
    )
    .is_err());
    assert!(FormConstruction::try_new(
        FormInputs::default(),
        observations.clone(),
        partial(FormOrder::Unknown)
    )
    .is_ok());
    let conflicting_positions = FormInputs {
        position_evidence: vec![
            FormPositionEvidence {
                source: None,
                observation: FormObservationIndex(0),
                ordinal: 1,
            },
            FormPositionEvidence {
                source: None,
                observation: FormObservationIndex(1),
                ordinal: 0,
            },
        ],
        ..FormInputs::default()
    };
    let no_current_positions = |order| FormMembership::Partial {
        cardinality: Some(2),
        order,
        members: vec![
            FormMember {
                observation: FormObservationIndex(0),
                ordinal: None,
            },
            FormMember {
                observation: FormObservationIndex(1),
                ordinal: None,
            },
        ],
    };
    assert!(FormConstruction::try_new(
        conflicting_positions.clone(),
        observations.clone(),
        no_current_positions(FormOrder::Source)
    )
    .is_err());
    assert!(FormConstruction::try_new(
        conflicting_positions.clone(),
        observations.clone(),
        no_current_positions(FormOrder::Unknown)
    )
    .is_ok());
    let asserted_position = FormMembership::Partial {
        cardinality: Some(2),
        order: FormOrder::Unknown,
        members: vec![FormMember {
            observation: FormObservationIndex(0),
            ordinal: Some(0),
        }],
    };
    assert!(FormConstruction::try_new(
        conflicting_positions,
        observations.clone(),
        asserted_position
    )
    .is_err());
    for (members, certainty, selected_certainty, accepted) in [
        (
            vec![0, 1],
            FormKnownOrder::Source,
            FormKnownOrder::Source,
            true,
        ),
        (
            vec![0, 1],
            FormKnownOrder::Assumed,
            FormKnownOrder::Source,
            true,
        ),
        (
            vec![0, 1],
            FormKnownOrder::Source,
            FormKnownOrder::Assumed,
            false,
        ),
        (
            vec![0, 1],
            FormKnownOrder::Assumed,
            FormKnownOrder::Assumed,
            true,
        ),
        (
            vec![0],
            FormKnownOrder::Source,
            FormKnownOrder::Source,
            false,
        ),
        (
            vec![1, 0],
            FormKnownOrder::Source,
            FormKnownOrder::Source,
            false,
        ),
    ] {
        let inputs = FormInputs {
            closure_evidence: vec![FormClosureEvidence {
                members: members.into_iter().map(FormObservationIndex).collect(),
                order: FormKnownOrder::Source,
                certainty,
            }],
            ..FormInputs::default()
        };
        let membership = FormMembership::Complete {
            members: vec![FormObservationIndex(0), FormObservationIndex(1)],
            order: FormKnownOrder::Source,
            certainty: selected_certainty,
        };
        assert_eq!(
            FormConstruction::try_new(inputs, observations.clone(), membership).is_ok(),
            accepted
        );
    }
}

#[test]
fn resource_associations_are_checked_and_round_trip() {
    let empty = FormConstruction::complete(Vec::new()).unwrap();
    let explicit_empty = json::to_value(&empty).unwrap();
    assert_eq!(
        explicit_empty["inputs"]["resource_associations"],
        cadmpeg_core::json!([])
    );
    assert_eq!(
        json::from_value::<FormConstruction>(explicit_empty.clone()).unwrap(),
        empty
    );
    let mut omitted = explicit_empty.clone();
    omitted["inputs"]
        .as_object_mut()
        .unwrap()
        .remove("resource_associations");
    assert!(json::from_value::<FormConstruction>(omitted).is_err());
    let mut null = explicit_empty;
    null["inputs"]["resource_associations"] = serde_json::Value::Null;
    assert!(json::from_value::<FormConstruction>(null).is_err());
    let cage = SubdId::mint("test:model:subd#a").unwrap();
    let other = SubdId::mint("test:model:subd#b").unwrap();
    let primary = FormResource {
        source: NativeId::mint("test:stream:record#r").unwrap(),
        entry: cadmpeg_core::nonblank_literal!("asset/r.tsm"),
    };
    let alias = FormResource {
        source: NativeId::mint("test:stream:record#t").unwrap(),
        entry: cadmpeg_core::nonblank_literal!("asset/t.tsm"),
    };
    let association = FormResourceAssociation {
        cage: cage.clone(),
        resource: alias.clone(),
    };
    let inputs = FormInputs {
        resource_associations: vec![association.clone()],
        ..FormInputs::default()
    };
    let observations = vec![FormCageObservation {
        paths: Vec::new(),
        binding: FormCageBinding::Decoded {
            cage: cage.clone(),
            resource: Some(primary.clone()),
        },
    }];
    let complete = FormMembership::Complete {
        members: vec![FormObservationIndex(0)],
        order: FormKnownOrder::Source,
        certainty: FormKnownOrder::Source,
    };
    let valid =
        FormConstruction::try_new(inputs.clone(), observations.clone(), complete.clone()).unwrap();
    let wire = json::to_value(&valid).unwrap();
    assert_eq!(
        json::from_value::<FormConstruction>(wire.clone()).unwrap(),
        valid
    );
    let mut duplicate = wire.clone();
    duplicate["inputs"]["resource_associations"]
        .as_array_mut()
        .unwrap()
        .push(json::to_value(&association).unwrap());
    assert!(json::from_value::<FormConstruction>(duplicate).is_err());
    let mut unknown_cage = wire.clone();
    unknown_cage["inputs"]["resource_associations"][0]["cage"] =
        cadmpeg_core::json!(other.as_str());
    assert!(json::from_value::<FormConstruction>(unknown_cage).is_err());
    let mut duplicate_binding_wire = wire.clone();
    duplicate_binding_wire["inputs"]["resource_associations"][0]["resource"] =
        json::to_value(&primary).unwrap();
    assert!(json::from_value::<FormConstruction>(duplicate_binding_wire).is_err());
    let mut conflicting_wire = wire;
    conflicting_wire["inputs"]["resource_state_evidence"] = cadmpeg_core::json!([{
        "resource": {"source": "test:stream:record#t", "entry": "asset/t.tsm"},
        "availability": "inactive"
    }]);
    assert!(json::from_value::<FormConstruction>(conflicting_wire).is_err());
    let mut duplicate_binding = inputs.clone();
    duplicate_binding.resource_associations[0].resource = primary;
    assert!(
        FormConstruction::try_new(duplicate_binding, observations.clone(), complete.clone())
            .is_err()
    );
    let mut conflict = inputs.clone();
    conflict
        .resource_state_evidence
        .push(FormResourceStateEvidence {
            resource: alias.clone(),
            availability: FormResourceAvailability::Inactive,
        });
    assert!(
        FormConstruction::try_new(conflict.clone(), observations.clone(), complete.clone())
            .is_err()
    );
    let partial = FormMembership::Partial {
        cardinality: Some(1),
        order: FormOrder::Source,
        members: vec![FormMember {
            observation: FormObservationIndex(0),
            ordinal: Some(0),
        }],
    };
    assert!(FormConstruction::try_new(conflict, observations.clone(), partial).is_ok());
    let mut unrelated = inputs.clone();
    unrelated
        .resource_state_evidence
        .push(FormResourceStateEvidence {
            resource: FormResource {
                source: NativeId::mint("test:stream:record#x").unwrap(),
                entry: cadmpeg_core::nonblank_literal!("asset/x.tsm"),
            },
            availability: FormResourceAvailability::Ambiguous,
        });
    assert!(FormConstruction::try_new(unrelated, observations.clone(), complete.clone()).is_ok());
    let mut shared = inputs;
    shared.resource_associations.push(FormResourceAssociation {
        cage: other.clone(),
        resource: alias,
    });
    let mut both = observations;
    both.push(FormCageObservation {
        paths: Vec::new(),
        binding: FormCageBinding::Decoded {
            cage: other,
            resource: None,
        },
    });
    assert!(FormConstruction::try_new(shared, both, complete).is_err());
}
