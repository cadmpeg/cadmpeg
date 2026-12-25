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
