// SPDX-License-Identifier: Apache-2.0
//! The linked scope that states the operation of a timeline item whose own
//! scope stores no state.

use cadmpeg_ir::design::parameter::ParameterOwner;

use super::joint_origin_parameters::zero;
use super::linked_items::{item, records, stated};
use super::*;
use crate::design::test_support::order_of;
use crate::design_v11::records::Records;
use crate::design_v11::{Reads, Sources, StateTailsIndex};
use crate::test_support::configuration_table::{bool_cell, object_target, table_document};
use cadmpeg_f3d_native::records::configuration::{
    DesignConfiguration, DesignConfigurationActiveRow, DesignConfigurationKind,
};
use cadmpeg_f3d_native::records::feature::timeline_group::DesignTimelineGroup;

fn unstated_item(linked: &[u32]) -> DesignParameterScope {
    let mut item = item(None, linked);
    item.tail_flags = Some(tail_flags([false; 2], true, false));
    item
}

fn operation_scope(record: u32) -> DesignParameterScope {
    let mut scope = stated(DesignFeatureKind::Extrude, record, Some((3, 4)));
    scope.display_name = Some("Other".to_owned());
    scope
}

#[test]
fn the_one_linked_scope_with_a_state_takes_the_place_of_an_item_without_one() {
    let extrude = DesignFeatureKind::Extrude;
    let remove = DesignFeatureKind::RemoveBody;
    for (linked, expected) in [
        (vec![(&extrude, Some((3, 4)))], &[11, 20][..]),
        (vec![(&extrude, None), (&extrude, Some((3, 4)))], &[12, 20]),
        (vec![(&remove, None), (&extrude, Some((3, 4)))], &[12, 20]),
        (
            vec![(&extrude, Some((3, 4))), (&extrude, Some((7, 8)))],
            &[10, 20],
        ),
        (
            vec![(&remove, Some((4, 5))), (&extrude, Some((3, 4)))],
            &[10, 20],
        ),
        (vec![(&remove, Some((3, 4)))], &[10, 20]),
        (vec![(&extrude, Some((4, 4)))], &[10, 20]),
    ] {
        let run = (11..).zip(&linked).map(|(record, _)| record);
        let mut scopes = vec![unstated_item(&run.collect::<Vec<_>>())];
        for (record, (kind, states)) in (11..).zip(&linked) {
            scopes.push(stated((*kind).clone(), record, *states));
        }
        scopes.push(stated(DesignFeatureKind::Fillet, 20, Some((8, 9))));
        let (documents, _) = documents(&scopes, &[timeline(STREAM, 0, &[10, 20])], &[]);
        assert_eq!(
            records(&documents[""].features, &scopes),
            expected,
            "{linked:?}"
        );
    }
}

#[test]
fn a_linked_scope_that_does_not_state_the_operation_leaves_the_item_its_feature() {
    let features = |scopes: &[DesignParameterScope], items: &[u64]| {
        let (documents, _) = documents(scopes, &[timeline(STREAM, 0, items)], &[]);
        records(&documents[""].features, scopes)
    };
    let pair = [unstated_item(&[11]), operation_scope(11)];
    assert_eq!(features(&pair, &[10]), [11]);
    assert_eq!(features(&pair, &[10, 11]), [10, 11]);

    let mut without_result = pair.clone();
    without_result[1].tail_flags = Some(tail_flags([false; 2], true, false));
    assert_eq!(features(&without_result, &[10]), [10]);

    let mut unread_tail = pair.clone();
    unread_tail[0].tail_flags = None;
    assert_eq!(features(&unread_tail, &[10]), [10]);

    let mut after_a_state = pair.clone();
    after_a_state[0]
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(2);
            draft.layout_fixture_tail();
            draft.history_state_id = None;
        })
        .expect("the preceding state alone");
    after_a_state[0].tail_flags = pair[0].tail_flags;
    after_a_state[0].linked_scopes = pair[0].linked_scopes.clone();
    assert_eq!(features(&after_a_state, &[10]), [10]);

    let unread_link = [unstated_item(&[11, 12]), operation_scope(11)];
    assert_eq!(features(&unread_link, &[10]), [10]);
}

#[test]
fn the_operation_has_the_name_the_suppression_and_the_rolled_back_flag_of_its_item() {
    let mut item = unstated_item(&[11]);
    item.tail_flags = Some(tail_flags([true, false], true, true));
    let mut operation = operation_scope(11);
    operation.tail_flags = Some(tail_flags([false; 2], false, false));
    let scopes = [item, operation];
    let (documents, losses) = documents(&scopes, &[timeline(STREAM, 0, &[10])], &[]);
    let projected = &documents[""];
    let [feature] = projected.features.as_slice() else {
        panic!("one feature: {:?}", projected.features)
    };
    assert_eq!(feature.name.as_deref(), Some("Pocket"));
    assert_eq!(feature.suppressed, Some(Dimension::Literal(true)));
    assert_eq!(projected.items[&feature.id], (STREAM.to_owned(), 11));
    let Container::Ordered { rollback, .. } = &projected.containers[0] else {
        panic!("ordered container")
    };
    assert_eq!(
        *rollback,
        Some(Rollback::Before(Member::Feature(feature.id.clone())))
    );
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn an_operation_with_a_state_is_not_read_as_a_feature_without_a_result() {
    let scopes = [unstated_item(&[11]), operation_scope(11)];
    let mut losses = Vec::new();
    let stored = crate::design::features::read(
        &scopes,
        &crate::design::features::ordinals(&scopes, order_of(&[timeline(STREAM, 0, &[10])])),
        &[],
        &mut losses,
    );
    assert_eq!(stored.len(), 1);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn the_state_tail_of_the_operation_links_the_other_scopes_of_its_item() {
    let records = Records {
        design_parameter_scopes: vec![
            unstated_item(&[12, 11]),
            operation_scope(11),
            stated(DesignFeatureKind::RemoveBody, 12, None),
        ],
        design_feature_timelines: vec![timeline(STREAM, 0, &[10])],
        ..Records::default()
    };
    let index = StateTailsIndex::new(&records);
    let tails = index.tails(|_| None);
    let tail = &tails[&(STREAM, 11)];
    assert_eq!((tail.previous, tail.state), (Some(3), Some(4)));
    assert_eq!(tail.linked, [10, 12, 11]);
}

fn configurations() -> DesignConfiguration {
    let row = |id: &'static str, computed: bool| (id, id, vec![("F", bool_cell(computed))]);
    let table = table_document(
        "1",
        &[("F", object_target("10", "DcFeature"))],
        &[row("wide", true), row("narrow", false)],
        &["wide", "narrow"],
    );
    let mut table = DesignConfiguration::try_new(
        "FusionAssetName[Active]/DesignConfigurationTable.BlobParts/DesignConfigurationTable.t.dsgcfg"
            .into(),
        DesignConfigurationKind::Table,
        table.as_object().expect("a table object").clone(),
    )
    .expect("a table");
    table
        .set_active_row(DesignConfigurationActiveRow {
            record_index: 349,
            table_id: "1".into(),
            row_id: "wide".into(),
        })
        .expect("a row of the table");
    table
}

#[test]
fn a_configuration_column_of_the_item_names_its_operation() {
    let scopes = [
        unstated_item(&[11]),
        operation_scope(11),
        stated(DesignFeatureKind::Extrude, 20, Some((8, 9))),
    ];
    let timelines = [timeline(STREAM, 0, &[10, 20])];
    let targets = crate::design::configurations::ConfigurationTargets {
        parameters: &[],
        owners: &[],
        scopes: &scopes,
        operations: crate::design::features::operations(&scopes, order_of(&timelines)),
        document: None,
    };
    for (column, record) in [(10, 11), (20, 20)] {
        let scope = targets.scope(column).expect("the scope of the column");
        assert_eq!(scope.record_index, record);
        assert_eq!(targets.column_record(scope), column);
    }
}

#[test]
fn no_part_of_the_design_names_the_feature_of_the_scope_of_the_item() {
    let scopes = vec![
        unstated_item(&[11]),
        operation_scope(11),
        stated(DesignFeatureKind::Extrude, 20, Some((8, 9))),
    ];
    let [replaced, operation, later] =
        [0, 1, 2].map(|at: usize| crate::record_ids::neutral_feature_id(&scopes[at]));
    let (parameters, owners): (Vec<_>, Vec<_>) = [
        zero(100, "AlongDistance", "0.00 mm", 10, 0),
        zero(110, "AlongDistance", "0.00 mm", 11, 0),
        zero(120, "AlongDistance", "d100", 20, 0),
    ]
    .into_iter()
    .unzip();
    let group = DesignTimelineGroup::try_new(
        format!("{STREAM}:design-timeline-group#5"),
        5,
        40,
        1,
        vec![10, 20],
        "Cuts".to_owned(),
    )
    .expect("a group");
    let mut records = Records {
        design_parameter_scopes: scopes,
        design_feature_timelines: vec![timeline(STREAM, 0, &[10, 20])],
        design_timeline_groups: vec![group],
        design_parameters: parameters,
        design_parameter_owners: owners,
        design_configurations: vec![configurations()],
        ..Records::default()
    };
    let mut parameters = crate::design::parameters::read(
        &crate::design::parameters::Inputs {
            parameters: &records.design_parameters,
            owners: &records.design_parameter_owners,
            scopes: &records.design_parameter_scopes,
            ordinals: crate::design::features::ordinals(
                &records.design_parameter_scopes,
                records.order_records(),
            ),
            ..Default::default()
        },
        &mut Vec::new(),
    );
    let mut ir = cadmpeg_ir::CadIr::empty();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        crate::design_v11::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            cadmpeg_core::decode::DecodeDepth::Design,
            &HashMap::new(),
            Reads {
                document: Some(Sources {
                    records: &mut records,
                    sketches: &mut crate::design::sketches::Sketches::default(),
                    parameters: &mut parameters,
                    body_tails: Ok(Vec::new()),
                }),
                ..Reads::default()
            },
            &mut losses,
        )
        .map(|_| ())
    })
    .expect("a design");

    let [Container::Ordered {
        members, folders, ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("one timeline")
    };
    assert_eq!(
        *members,
        [
            Member::Feature(operation.clone()),
            Member::Feature(later.clone())
        ]
    );
    let [folder] = folders.as_slice() else {
        panic!("one folder: {folders:?}")
    };
    assert_eq!((folder.first, folder.last), (0, 1));

    let owned = ir
        .design
        .parameters
        .iter()
        .map(|parameter| {
            (
                parameter.name.as_ref().expect("a name").as_str(),
                parameter.owner.clone(),
                parameter.position,
            )
        })
        .collect::<Vec<_>>();
    let owner = Some(ParameterOwner::Feature(operation.clone()));
    assert_eq!(
        owned,
        [
            ("d100", owner.clone(), None),
            ("d110", owner, Some(0)),
            ("d120", Some(ParameterOwner::Feature(later)), Some(0)),
        ]
    );
    let expression = format!("{:?}", ir.design.parameters[2].definition);
    assert!(
        expression.contains(ir.design.parameters[0].id.as_str()),
        "{expression}"
    );

    let toggled = ir
        .design
        .configurations
        .iter()
        .flat_map(|row| row.overrides.features.keys())
        .collect::<Vec<_>>();
    assert_eq!(toggled, [&operation]);

    let design = format!("{:?}", ir.design);
    assert!(!design.contains(replaced.as_str()), "{design}");
    let losses = format!("{losses:?}");
    assert!(!losses.contains(replaced.as_str()), "{losses}");
}
