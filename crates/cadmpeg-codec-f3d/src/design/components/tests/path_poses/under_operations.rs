// SPDX-License-Identifier: Apache-2.0
//! Component paths of occurrences that a component operation places first.

use super::super::derived_construction;
use super::*;
use crate::records::feature::assembly_features::DesignCopyPasteComponentOperation;
use crate::records::feature::patterns::{
    DesignPatternComponentInstance, DesignPatternInstance, DesignRectangularPatternConstruction,
    DesignRectangularPatternConstructionWire, DesignRectangularPatternInstances,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::identity::Located;

const FIRST: u32 = 100;
const SECOND: u32 = 400;
const PLACED_BY_OPERATIONS: &str = "component operations state for 1 of them";

/// The placement that the operation states for the source or the seed.
fn first_placement() -> [[f64; 4]; 4] {
    pose(EYE, [7.0, 0.0, 0.0])
}

/// The placement that the operation states for the copy or the instance.
fn second_placement() -> [[f64; 4]; 4] {
    pose(EYE, [0.0, 8.0, 0.0])
}

/// The pose of a move after the operation.
fn moved() -> [[f64; 4]; 4] {
    pose(
        [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        [5.0, 4.0, 1.0],
    )
}

fn scope(kind: DesignFeatureKind) -> DesignParameterScope {
    DesignParameterScope::empty(&format!("{STREAM}:design-parameter-scope#700"), kind, 700)
}

/// A paste of the occurrence `FIRST` that creates the occurrence `SECOND`.
fn paste(carriers: &[DesignComponentOccurrence]) -> DesignParameterScope {
    let (source, copy) = (by_record(carriers, FIRST), by_record(carriers, SECOND));
    let mut scope = scope(DesignFeatureKind::CopyPaste);
    if let DesignScopePayloadMut::CopyPaste(slot) = scope.payload_mut() {
        *slot = Some(DesignCopyPasteComponentOperation {
            relation_record_index: 701,
            source_occurrence_record_index: FIRST,
            copied_occurrence_record_index: SECOND,
            component_guid: source.component_guid.clone(),
            source_occurrence_guid: source.occurrence_guid.clone(),
            copied_occurrence_guid: copy.occurrence_guid.clone(),
            source_transform: first_placement().try_into().unwrap(),
            source_transform_offset: 0,
            copied_transform: second_placement().try_into().unwrap(),
            copied_transform_offset: 0,
        });
    }
    scope
}

/// A component pattern with the seed `FIRST` and the instance `SECOND`.
fn pattern(carriers: &[DesignComponentOccurrence]) -> DesignParameterScope {
    let member = |record: u32, rows: [[f64; 4]; 4]| DesignPatternComponentInstance {
        instance: DesignPatternInstance {
            record_index: record,
            transform: Located {
                value: rows.try_into().unwrap(),
                offset: u64::from(record),
            },
        },
        occurrence_guid: by_record(carriers, record).occurrence_guid.clone(),
    };
    let construction =
        DesignRectangularPatternConstruction::try_from(DesignRectangularPatternConstructionWire {
            u_count: 2,
            v_count: 1,
            u_extent: 1.0,
            v_extent: 0.0,
            owner_record_indices: [1, 2, 3, 4],
            value_offsets: [10, 20, 30, 40],
            instances: Some(DesignRectangularPatternInstances::Components {
                component_guid: by_record(carriers, FIRST).component_guid.clone(),
                seed: member(FIRST, first_placement()),
                generated: vec![member(SECOND, second_placement())],
            }),
            instance_search_cap: None,
            directions: Vec::new(),
            secondary_direction: None,
            distribution: None,
        })
        .unwrap();
    let mut scope = scope(DesignFeatureKind::RectangularPattern);
    if let DesignScopePayloadMut::RectangularPattern(slot) = scope.payload_mut() {
        *slot = Some(construction);
    }
    scope
}

/// A derive that inserts the occurrence `FIRST`.
fn derive(carriers: &[DesignComponentOccurrence]) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::DerivedInstance);
    if let DesignScopePayloadMut::DerivedInstance(slot) = scope.payload_mut() {
        *slot = Some(derived_construction(
            by_record(carriers, FIRST),
            701,
            700,
            first_placement(),
        ));
    }
    scope
}

/// Bind a component-path record of the occurrence `target` that closes with
/// `chain` and states `rows`.
fn record(
    carriers: &mut [DesignComponentOccurrence],
    target: u32,
    chain: &[u64],
    rows: [[f64; 4]; 4],
) -> DesignComponentPath {
    let carrier = carriers
        .iter_mut()
        .find(|carrier| carrier.record_index == target)
        .unwrap();
    let (path, _) = closing_frame(
        path(
            900,
            &[
                (carrier.component_record_index, Kind::Component),
                (u64::from(target), Kind::Occurrence),
            ],
            rows,
        ),
        chain,
    );
    carrier.current_pose = Some(crate::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: path.frame_bytes.clone(),
        transform: Some(rows.try_into().unwrap()),
        superseded: false,
    });
    path
}

#[test]
fn a_moved_occurrence_of_a_paste_or_a_pattern_stands_at_its_component_path() {
    for operation in [paste, pattern] {
        let (original, components) = fixture(2);
        let scopes = [operation(&original)];
        let unmoved = project_with_scopes(&original, &components, &[], &scopes);
        let ids = [FIRST, SECOND].map(|record| instance(&original, &[record]));
        assert_close(world(&unmoved, &ids[0]), millimetres(first_placement()));
        assert_close(world(&unmoved, &ids[1]), millimetres(second_placement()));
        assert!(!has(&unmoved, F3dLossCode::LocalOccurrenceCurrentPose));
        for (target, id, other) in [(FIRST, &ids[0], &ids[1]), (SECOND, &ids[1], &ids[0])] {
            let mut carriers = original.clone();
            let path = record(&mut carriers, target, &[u64::from(target)], moved());
            let projection = project_with_scopes(&carriers, &components, &[path], &scopes);
            assert_close(world(&projection, id), millimetres(moved()));
            assert_close(world(&projection, other), world(&unmoved, other));
            assert_eq!(projection.occurrences.len(), unmoved.occurrences.len());
            let sub = instance(&carriers, &[target, 500]);
            assert_close(local(&projection, &sub), local(&unmoved, &sub));
            assert!(
                message(&projection, F3dLossCode::LocalOccurrenceCurrentPose)
                    .contains(PLACED_BY_OPERATIONS)
            );
            assert!(!has(
                &projection,
                F3dLossCode::LocalOccurrenceCurrentPoseNative
            ));
        }
    }
}

#[test]
fn a_moved_derived_occurrence_stands_at_its_component_path_without_a_derive_assumption() {
    let (mut carriers, components) = fixture(1);
    let scopes = [derive(&carriers)];
    let id = instance(&carriers, &[FIRST]);
    let unmoved = project_with_scopes(&carriers, &components, &[], &scopes);
    assert_close(world(&unmoved, &id), millimetres(first_placement()));
    assert!(has(
        &unmoved,
        F3dLossCode::FeatureDerivedInstanceScopePlacementAssumed
    ));
    let path = record(&mut carriers, FIRST, &[u64::from(FIRST)], moved());
    let projection = project_with_scopes(&carriers, &components, &[path], &scopes);
    assert_close(world(&projection, &id), millimetres(moved()));
    assert!(
        message(&projection, F3dLossCode::LocalOccurrenceCurrentPose)
            .contains(PLACED_BY_OPERATIONS)
    );
    for code in [
        F3dLossCode::FeatureDerivedInstanceScopePlacementAssumed,
        F3dLossCode::LocalOccurrenceCurrentPoseNative,
    ] {
        assert!(!has(&projection, code));
    }
}

#[test]
fn an_occurrence_that_a_derive_does_not_place_stays_suppressed_at_its_component_path() {
    let (mut carriers, components) = fixture(1);
    let mut scope = scope(DesignFeatureKind::DerivedInstance);
    if let DesignScopePayloadMut::DerivedInstance(slot) = scope.payload_mut() {
        let mut construction =
            derived_construction(by_record(&carriers, FIRST), 701, 700, first_placement());
        construction.placements.clear();
        *slot = Some(construction);
    }
    let path = record(&mut carriers, FIRST, &[u64::from(FIRST)], moved());
    let projection = project_with_scopes(&carriers, &components, &[path], &[scope]);
    let id = instance(&carriers, &[FIRST]);
    assert_close(world(&projection, &id), millimetres(moved()));
    let suppressed = projection
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id == id)
        .and_then(|occurrence| occurrence.suppressed);
    assert_eq!(suppressed, Some(true));
    assert!(has(
        &projection,
        F3dLossCode::FeatureDerivedInstanceUnplacedSuppressed
    ));
}

#[test]
fn a_superseded_component_path_leaves_the_placement_of_the_operation() {
    for operation in [paste, pattern] {
        let (mut carriers, components) = fixture(2);
        let scopes = [operation(&carriers)];
        let chain = [SUB_MODULE, u64::from(SECOND)];
        let path = record(&mut carriers, SECOND, &chain, moved());
        let projection = project_with_scopes(&carriers, &components, &[path], &scopes);
        assert_close(
            world(&projection, &instance(&carriers, &[SECOND])),
            millimetres(second_placement()),
        );
        assert!(has(
            &projection,
            F3dLossCode::LocalOccurrencePathPoseSuperseded
        ));
        assert!(!has(&projection, F3dLossCode::LocalOccurrenceCurrentPose));
    }
}

#[test]
fn an_occurrence_of_an_operation_and_a_joint_operand_takes_its_component_path_once() {
    let (mut carriers, components) = fixture(2);
    let path = record(&mut carriers, FIRST, &[u64::from(FIRST)], moved());
    let paths = [path];
    let joint = qualifier_scope(MODULE_GUID);
    let copy = paste(&carriers);
    let assert_placed_once = |scopes: &[DesignParameterScope]| {
        let projection = project_with_scopes(&carriers, &components, &paths, scopes);
        assert_close(
            world(&projection, &instance(&carriers, &[FIRST])),
            millimetres(moved()),
        );
        assert!(
            message(&projection, F3dLossCode::LocalOccurrenceCurrentPose)
                .starts_with("1 local occurrence(s)")
        );
        assert!(!has(
            &projection,
            F3dLossCode::LocalOccurrenceCurrentPoseNative
        ));
    };
    assert_placed_once(&[joint.clone(), copy.clone()]);
    assert_placed_once(&[copy.clone(), joint]);
    assert_placed_once(&[copy.clone(), copy]);
}

#[test]
fn an_operation_below_another_component_keeps_its_placement_against_an_unresolved_path() {
    let (mut carriers, components) = fixture(1);
    let sub = u32::try_from(SUB_MODULE).unwrap();
    let mut scope = scope(DesignFeatureKind::DerivedInstance);
    if let DesignScopePayloadMut::DerivedInstance(slot) = scope.payload_mut() {
        *slot = Some(derived_construction(
            by_record(&carriers, sub),
            701,
            700,
            first_placement(),
        ));
    }
    record(&mut carriers, sub, &[SUB_MODULE], moved());
    let projection = project_with_scopes(&carriers, &components, &[], &[scope]);
    assert_close(
        local(&projection, &instance(&carriers, &[FIRST, sub])),
        millimetres(first_placement()),
    );
    for code in [
        F3dLossCode::LocalOccurrenceCurrentPoseNative,
        F3dLossCode::FeatureDerivedInstanceScopePlacementAssumed,
    ] {
        assert!(has(&projection, code));
    }
    assert!(!has(&projection, F3dLossCode::LocalOccurrenceCurrentPose));
}

#[test]
fn a_moved_object_snapshot_of_a_paste_is_placed() {
    let (mut carriers, components) = fixture(2);
    let scopes = [paste(&carriers)];
    let path = record(&mut carriers, SECOND, &[u64::from(SECOND)], moved());
    object_snapshot(
        carriers
            .iter_mut()
            .find(|carrier| carrier.record_index == SECOND)
            .unwrap(),
    );
    let projection = project_with_scopes(&carriers, &components, &[path], &scopes);
    assert_close(
        world(&projection, &instance(&carriers, &[SECOND])),
        millimetres(moved()),
    );
    assert!(!has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
}

#[test]
fn a_record_of_the_any_length_form_places_an_occurrence_of_an_operation() {
    let target = u64::from(SECOND);
    let listed = [(100, Kind::Component), (target, Kind::Occurrence)];
    let mirrored = pose(
        [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [5.0, 4.0, 1.0],
    );
    let stated = |record, elements: &[(u64, Kind)], chain: &[u64], rows| {
        closing_frame(path(record, elements, rows), chain).0
    };
    let present = |record, rows| stated(record, &listed, &[target], rows);
    let carrier_first = [listed[1], listed[0]];
    for operation in [paste, pattern] {
        let (carriers, components) = fixture(2);
        let scopes = [operation(&carriers)];
        for (paths, rows) in [
            (
                vec![stated(900, &carrier_first, &[target], moved())],
                moved(),
            ),
            (vec![present(900, moved()), present(901, moved())], moved()),
            (
                vec![
                    stated(900, &listed, &[SUB_MODULE, target], first_placement()),
                    present(901, moved()),
                ],
                moved(),
            ),
            (vec![present(900, mirrored)], mirrored),
        ] {
            let projection = project_with_scopes(&carriers, &components, &paths, &scopes);
            assert_close(
                world(&projection, &instance(&carriers, &[SECOND])),
                millimetres(rows),
            );
            assert_close(
                world(&projection, &instance(&carriers, &[FIRST])),
                millimetres(first_placement()),
            );
            assert!(has(&projection, F3dLossCode::LocalOccurrencePathPose));
            assert!(!has(&projection, F3dLossCode::LocalOccurrenceCurrentPose));
        }
    }
}

#[test]
fn a_component_path_places_the_occurrence_of_its_own_stream_alone() {
    let other = "f3d:Other/BulkStream.dat";
    let (mut carriers, mut components) = fixture(2);
    let mut others = carriers.clone();
    for carrier in &mut others {
        carrier.id = carrier.id.replace(STREAM, other);
    }
    components.insert(other.to_owned(), components[STREAM].clone());
    let here = paste(&carriers);
    let mut there = here.clone();
    there.id = there.id.replace(STREAM, other);
    let path = record(&mut carriers, SECOND, &[u64::from(SECOND)], moved());
    let guid = by_record(&carriers, SECOND).occurrence_guid.clone();
    carriers.extend(others);
    let projection = project_with_scopes(&carriers, &components, &[path], &[here, there]);
    for (stream, rows) in [(STREAM, moved()), (other, second_placement())] {
        let id = crate::record_ids::stream_component_occurrence_id(stream, &guid);
        assert_close(world(&projection, &id), millimetres(rows));
    }
    assert!(
        message(&projection, F3dLossCode::LocalOccurrenceCurrentPose)
            .starts_with("1 local occurrence(s)")
    );
}

/// Project `carriers` and then their operation tables, each the version-one
/// table of the occurrence chain `path` with the final entry `rows`.
fn project_with_tables(
    carriers: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
    paths: &[DesignComponentPath],
    scopes: &[DesignParameterScope],
    tables: &[(&[u64], [[f64; 4]; 4])],
) -> (cadmpeg_ir::CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    use crate::xref::operation_pose::{OperationPose, OperationTables};
    use crate::xref_compose::operation_pose;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let local = project_with_scopes(carriers, components, paths, scopes);
    let mut ir = cadmpeg_ir::CadIr::empty();
    crate::tree::assemble(
        &mut ir.model,
        crate::tree::Projected {
            definitions: local.definitions,
            occurrences: local.occurrences,
            placements: local.placements,
        },
        None,
    );
    let mut marked = carriers.to_vec();
    crate::design::components::paths::mark_superseded(&mut marked, paths, components);
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "design_component_occurrences", &marked)
        .unwrap();
    let poses = (20..)
        .zip(tables)
        .map(|(carrier, (path, rows))| {
            let pose = OperationPose {
                matrix: *rows,
                frame: Vec::new(),
                carrier,
                source_root_record_index: 276,
                outer_record_index: (path.len() > 1).then(|| path[0]),
                path_record_indices: path.to_vec(),
                path_ordinal: None,
                table_version: Some(1),
                record: None,
                overruled: false,
                container_unconfirmed: false,
            };
            ((STREAM.to_owned(), path.to_vec()), Some(pose))
        })
        .collect();
    let mut losses = Vec::new();
    let selected = operation_pose::select_tables(
        &ctx,
        token,
        OperationTables { poses, native: 0 },
        components,
        &ir,
        paths,
        &mut losses,
    )
    .unwrap();
    operation_pose::project(
        &ctx,
        &mut ir,
        &selected,
        &std::collections::BTreeSet::new(),
        &mut losses,
    )
    .unwrap();
    (ir, losses)
}

fn placement(ir: &cadmpeg_ir::CadIr, id: &OccurrenceId) -> [[f64; 4]; 4] {
    ir.model
        .occurrences
        .iter()
        .find(|occurrence| &occurrence.id == id)
        .unwrap()
        .transform
        .unwrap()
        .rows()
}

fn charged(losses: &[cadmpeg_ir::report::loss::LossNote], code: F3dLossCode) -> bool {
    losses.iter().any(|loss| loss.code == code.kind())
}

#[test]
fn the_record_the_table_and_the_operation_place_an_occurrence_in_this_order() {
    let captured = pose(EYE, [0.0, 0.0, 6.0]);
    let target = [u64::from(SECOND)];
    let tables = [(&target[..], captured)];
    let superseded = [SUB_MODULE, u64::from(SECOND)];
    for (chain, tables, expected, table_is_reported) in [
        (Some(&target[..]), &tables[..], moved(), true),
        (Some(&superseded[..]), &tables[..], captured, false),
        (None, &tables[..], captured, false),
        (
            Some(&superseded[..]),
            &tables[..0],
            second_placement(),
            false,
        ),
        (None, &tables[..0], second_placement(), false),
    ] {
        let (mut carriers, components) = fixture(2);
        let scopes = [paste(&carriers)];
        let paths = chain
            .map(|chain| record(&mut carriers, SECOND, chain, moved()))
            .into_iter()
            .collect::<Vec<_>>();
        let (ir, losses) = project_with_tables(&carriers, &components, &paths, &scopes, tables);
        let id = instance(&carriers, &[SECOND]);
        assert_close(placement(&ir, &id), millimetres(expected));
        assert_eq!(
            charged(&losses, F3dLossCode::OperationPoseNative),
            table_is_reported
        );
    }
}

#[test]
fn a_pending_move_of_a_derived_occurrence_carries_an_occurrence_with_a_table() {
    let (mut carriers, components) = fixture(1);
    let scopes = [derive(&carriers)];
    let (module, sub) = (u64::from(FIRST), SUB_MODULE);
    let path = record(&mut carriers, FIRST, &[module], moved());
    let id = instance(&carriers, &[FIRST, u32::try_from(sub).unwrap()]);
    let stored = pose(EYE, [9.0, 9.0, 9.0]);
    // Both tables state the captured position: the sub-module at its stored
    // placement inside the placement of the derive.
    let captured = pose(EYE, [16.0, 9.0, 9.0]);
    let tables = [
        (&[module][..], first_placement()),
        (&[module, sub][..], captured),
    ];
    let (ir, losses) = project_with_tables(&carriers, &components, &[path], &scopes, &tables);
    assert_close(
        placement(&ir, &instance(&carriers, &[FIRST])),
        millimetres(moved()),
    );
    assert_close(placement(&ir, &id), millimetres(stored));
    assert!(!charged(&losses, F3dLossCode::OperationPoseFrameAssumed));
}
