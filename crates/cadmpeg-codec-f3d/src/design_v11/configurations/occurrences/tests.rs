// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::configuration::DesignConfiguration;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::feature::FeatureDefinition;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::ops::assembly::{MirrorComponents, MirrorResult, PlaceSet};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};

use super::*;

fn occurrence(key: &str, suppressed: Option<bool>) -> Occurrence {
    let mut occurrence = Occurrence::new(
        OccurrenceId::mint(format!("f3d:model:occurrence#{key}")).unwrap(),
        cadmpeg_f3d_native::ids::archive_product_definition_id(),
        None,
    );
    occurrence.suppressed = suppressed;
    occurrence
}

fn feature(key: &str, suppressed: bool, operation: FeatureOperation) -> Feature {
    Feature {
        unstated: None,
        id: FeatureId::mint(format!("f3d:model:feature#{key}")).unwrap(),
        name: None,
        suppressed: Some(Dimension::Literal(suppressed)),
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    }
}

/// The source settings of an item of kind `kind`.
fn item(kind: &str) -> NativeOptions {
    NativeOptions::from([(
        cadmpeg_ir::codec_name!("f3d:item_kind"),
        NativeOption::Text(Dimension::Literal(
            cadmpeg_core::text::NonBlankString::new(kind).unwrap(),
        )),
    )])
}

/// The operation of an item of kind `kind` that places `occurrence`.
fn places(kind: &str, occurrence: &Occurrence) -> FeatureOperation {
    FeatureOperation::PlaceSet(Box::new(PlaceSet {
        occurrences: vec![occurrence.id.clone()],
        native_options: NativeOptions::new(),
        source_settings: item(kind),
    }))
}

fn configuration(key: &str, features: &[(&Feature, bool)]) -> DesignConfiguration {
    DesignConfiguration {
        id: ConfigurationId::mint(format!("f3d:configuration:variant#{key}")).unwrap(),
        scope: crate::tree::file_root_id(),
        name: None,
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides {
            features: features
                .iter()
                .map(|(feature, suppressed)| {
                    (
                        feature.id.clone(),
                        FeatureStateOverride {
                            suppressed: Some(*suppressed),
                            definition: None,
                        },
                    )
                })
                .collect(),
            ..Overrides::default()
        },
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
        unstated: None,
    }
}

/// The occurrence states of the configuration `other` beside an active one
/// without overrides, and the number of losses.
fn stated(
    features: Vec<Feature>,
    occurrences: &[Occurrence],
    cells: &[(&Feature, bool)],
) -> (Vec<(OccurrenceId, Option<bool>)>, usize) {
    stated_beside(&[], &[], features, occurrences, cells)
}

/// [`stated`] beside the parameter scopes `scopes` and the container
/// references `references`.
fn stated_beside(
    scopes: &[DesignParameterScope],
    references: &[XrefReference],
    features: Vec<Feature>,
    occurrences: &[Occurrence],
    cells: &[(&Feature, bool)],
) -> (Vec<(OccurrenceId, Option<bool>)>, usize) {
    let active = configuration("active", &[]);
    let mut design = Design {
        scopes: vec![DesignScope {
            definition: active.scope.clone(),
            active_configuration: Some(active.id.clone()),
            roots: Vec::new(),
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        }],
        configurations: vec![active, configuration("other", cells)],
        features,
        ..Design::default()
    };
    let mut losses = Vec::new();
    state(
        &mut design,
        occurrences,
        scopes,
        &[],
        references,
        &mut losses,
    );
    let code = F3dLossCode::FeatureOccurrenceSuppressionAssumed.kind();
    assert!(losses.iter().all(|loss| loss.code == code), "{losses:?}");
    assert_eq!(design.configurations[0].overrides, Overrides::default());
    let other = &design.configurations[1].overrides;
    let placements = Placements::new(&design.features, occurrences);
    assert!(placements.follow(other));
    let mut changed = other.clone();
    for state in changed.occurrences.values_mut() {
        state.suppressed = state.suppressed.map(|suppressed| !suppressed);
    }
    assert_eq!(placements.follow(&changed), other.occurrences.is_empty());
    (
        other
            .occurrences
            .iter()
            .map(|(id, state)| (id.clone(), state.suppressed))
            .collect(),
        losses.len(),
    )
}

#[test]
fn a_row_states_an_occurrence_whose_state_its_cells_change() {
    for active in [true, false] {
        let copy = occurrence("copy", active.then_some(true));
        let paste = feature("paste", active, places("CopyPaste", &copy));
        let occurrences = [copy];
        for cell in [true, false] {
            let expected = if cell == active {
                Vec::new()
            } else {
                vec![(occurrences[0].id.clone(), Some(cell))]
            };
            assert_eq!(
                stated(vec![paste.clone()], &occurrences, &[(&paste, cell)]),
                (expected, 0)
            );
        }
        assert_eq!(
            stated(vec![paste], &occurrences, &[]),
            (Vec::new(), 0),
            "a row without a cell"
        );
    }
}

#[test]
fn a_row_states_the_copy_of_a_component_mirror_that_it_suppresses() {
    let copy = occurrence("copy", None);
    let mirror = feature(
        "mirror",
        false,
        FeatureOperation::MirrorComponents(Box::new(MirrorComponents {
            seeds: Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            },
            plane: Construction::new(Vec::new(), None),
            results: vec![MirrorResult {
                occurrence: copy.id.clone(),
                orientation: None,
            }],
            native_options: NativeOptions::new(),
            source_settings: item("DerivedInstance"),
        })),
    );
    let occurrences = [copy];
    assert_eq!(
        stated(vec![mirror.clone()], &occurrences, &[(&mirror, true)]),
        (vec![(occurrences[0].id.clone(), Some(true))], 0)
    );
}

#[test]
fn a_move_creates_no_occurrence_and_every_creating_feature_must_be_suppressed() {
    let copy = occurrence("copy", None);
    let first = feature("first", false, places("CopyPaste", &copy));
    let second = feature("second", false, places("DerivedInstance", &copy));
    let moved = feature("moved", false, places("CutPaste", &copy));
    let features = vec![first.clone(), second.clone(), moved.clone()];
    let occurrences = [copy];
    let both = [(&first, true), (&second, true)];
    let read = |cells: &[(&Feature, bool)]| stated(features.clone(), &occurrences, cells);
    assert_eq!(
        read(&both),
        (vec![(occurrences[0].id.clone(), Some(true))], 0)
    );
    assert_eq!(read(&both[..1]), (Vec::new(), 0));
    assert_eq!(read(&[(&moved, true)]), (Vec::new(), 0));
}

#[test]
fn a_state_that_follows_a_component_insert_is_an_assumed_one() {
    let part = occurrence("part", None);
    let insert = feature("insert", false, places("Component Insert", &part));
    let occurrences = [part];
    assert_eq!(
        stated(vec![insert.clone()], &occurrences, &[(&insert, true)]),
        (vec![(occurrences[0].id.clone(), Some(true))], 1)
    );
}

/// The container reference `ordinal`, bound to the carrier `carrier`.
fn reference(ordinal: u32, carrier: Option<u32>) -> XrefReference {
    XrefReference {
        current_pose: None,
        operation_pose: None,
        contained_poses: Vec::new(),
        owned_poses: Vec::new(),
        hidden_contained: Vec::new(),
        id: format!("f3d:xref:reference#{ordinal}-occurrence-0"),
        ordinal,
        occurrence_ordinal: 0,
        placement_source: carrier.map(|carrier| {
            cadmpeg_f3d_native::records::xref::XrefPlacementSource {
                frame_bytes: Vec::new().into(),
                occurrence_guid: None,
                stream: "f3d:Design/BulkStream.dat".into(),
                carrier_record_index: u64::from(carrier),
                owner: None,
            }
        }),
        from: "root.f3d".to_owned().try_into().unwrap(),
        relative_path: "part.f3d".to_owned().try_into().unwrap(),
        neutron_role: "role".to_owned().try_into().unwrap(),
        neutron_data: "data".into(),
        transform: None,
    }
}

/// The feature of an insert names one occurrence. The loss names a cell that
/// changes an insert which can create another one.
#[test]
fn a_cell_of_an_insert_with_an_unnamed_occurrence_is_charged() {
    use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertPlacement;
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
    let bound = [reference(0, Some(52)), reference(1, Some(52))];
    let unbound = [reference(0, None)];
    for (carrier_record_index, references, losses) in [
        (None, &[][..], 2),
        (Some(52), &[][..], 1),
        (Some(52), &bound[..1], 1),
        (Some(52), &bound[..], 2),
        (Some(52), &unbound[..], 2),
    ] {
        let mut scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#30",
            DesignFeatureKind::ComponentInsert,
            30,
        )
        .unwrap();
        if let DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
            slot.unresolved_placement = Some(DesignComponentInsertPlacement {
                occurrence_identity: 17,
                matrix: None,
                carrier_record_index,
            });
        }
        let part = occurrence("part", None);
        let mut insert = feature("insert", false, places("Component Insert", &part));
        insert.id = crate::record_ids::neutral_feature_id(&scope);
        let mut occurrences = vec![part];
        for reference in references {
            let mut placed = occurrence(&reference.ordinal.to_string(), None);
            placed.native_ref = cadmpeg_ir::native::native_record_id(reference.id.clone());
            occurrences.push(placed);
        }
        assert_eq!(
            stated_beside(
                &[scope],
                references,
                vec![insert.clone()],
                &occurrences,
                &[(&insert, true)]
            ),
            (vec![(occurrences[0].id.clone(), Some(true))], losses)
        );
    }
}

#[test]
fn a_state_that_the_features_leave_open_is_charged() {
    let copy = occurrence("copy", Some(true));
    let unnamed = feature(
        "unnamed",
        true,
        FeatureOperation::unresolved(OperationFamily::Place),
    );
    // The cell changes a feature that names no occurrence, and no feature
    // names the suppressed occurrence.
    assert_eq!(
        stated(
            vec![unnamed.clone()],
            std::slice::from_ref(&copy),
            &[(&unnamed, false)]
        ),
        (Vec::new(), 2)
    );
    // The active row suppresses the paste, and the occurrence states no
    // suppression.
    let copy = occurrence("copy", None);
    let paste = feature("paste", true, places("CopyPaste", &copy));
    assert_eq!(
        stated(vec![paste.clone()], &[copy], &[(&paste, false)]),
        (Vec::new(), 1)
    );
}

/// The paste follows the insert in the active row, and the row has a cell for
/// the insert alone.
#[test]
fn a_copy_without_a_cell_stays_present_with_a_loss_where_its_source_changes() {
    for active in [true, false] {
        let part = occurrence("part", active.then_some(true));
        let copy = occurrence("copy", active.then_some(true));
        let insert = feature("insert", active, places("DerivedInstance", &part));
        let paste = feature("paste", active, places("CopyPaste", &copy));
        let occurrences = [part, copy];
        let [part, copy] = [&occurrences[0].id, &occurrences[1].id];
        let mut expected = vec![(part.clone(), Some(!active))];
        if active {
            expected.insert(0, (copy.clone(), Some(false)));
        }
        let features = vec![insert.clone(), paste.clone()];
        assert_eq!(
            stated(features.clone(), &occurrences, &[(&insert, !active)]),
            (expected, 1)
        );
        // The earlier item does not depend on the paste.
        assert_eq!(
            stated(features.clone(), &occurrences, &[(&paste, !active)]),
            (vec![(copy.clone(), Some(!active))], 0)
        );
        let both = [(&insert, !active), (&paste, active)];
        assert_eq!(
            stated(features, &occurrences, &both),
            (vec![(part.clone(), Some(!active))], 0)
        );
    }
}

/// A mirror whose source is removed stores no placement, and its copy is out
/// of the product while its feature is active.
#[test]
fn a_copy_that_stores_no_placement_is_not_charged() {
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignDerivedInstancePlacement, DesignDerivedInstanceReference,
    };
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#30",
        DesignFeatureKind::DerivedInstance,
        30,
    )
    .unwrap();
    if let DesignScopePayloadMut::DerivedInstance(slot) = scope.payload_mut() {
        *slot = Some(DesignDerivedInstanceConstruction {
            reference: DesignDerivedInstanceReference::plain(1),
            placements: Vec::new(),
            auxiliary_pairs: Vec::new(),
            repeated_references: Vec::new(),
            primary_reference: DesignDerivedInstanceReference::plain(2),
            context_placement: DesignDerivedInstancePlacement::Identity { flag_offset: 233 },
            trailer_guid: "12345678-1234-4234-8234-123456789abc"
                .to_owned()
                .try_into()
                .unwrap(),
            sources: Vec::new(),
            component_mirror: None,
        });
    }
    let copy = occurrence("copy", Some(true));
    let mut mirror = feature("mirror", false, places("DerivedInstance", &copy));
    mirror.id = crate::record_ids::neutral_feature_id(&scope);
    let occurrences = [copy];
    assert_eq!(
        stated_beside(&[scope], &[], vec![mirror.clone()], &occurrences, &[]),
        (Vec::new(), 0)
    );
    assert_eq!(stated(vec![mirror], &occurrences, &[]), (Vec::new(), 1));
}
