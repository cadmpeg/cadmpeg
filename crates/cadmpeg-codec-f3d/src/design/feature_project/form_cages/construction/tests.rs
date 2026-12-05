use super::*;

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
}

#[test]
fn complete_form_rejects_contradictory_supplemental_membership_claims() {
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
fn form_reference_groups_distinguish_alternatives() {
    let absent = FormNativeReference::new(
        NativeId::mint("test:stream:record#1").unwrap(),
        FormReferenceRole::Body,
        0,
        FormNativeReferenceTarget::Unreadable {},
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
fn resource_associations_are_checked() {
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
    assert!(
        FormConstruction::try_new(inputs.clone(), observations.clone(), complete.clone()).is_ok()
    );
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
