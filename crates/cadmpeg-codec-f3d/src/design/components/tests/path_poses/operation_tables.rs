// SPDX-License-Identifier: Apache-2.0
//! Component paths against the operation tables of the same occurrences.

use cadmpeg_ir::report::loss::LossNote;

use super::*;
use crate::xref::operation_pose::{OperationPose, OperationTables};
use crate::xref_compose::operation_pose::{project_protected, select_tables};

const MODULE: u64 = 100;
const UNKNOWN: u64 = 999;
const ROOT_INSTANCE: u64 = 30;
const LEAF_CHAIN: [u64; 3] = [MODULE, SUB_MODULE, LEAF];

fn recorded() -> [[f64; 4]; 4] {
    pose(
        [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        [5.0, 6.0, 7.0],
    )
}

fn tabled() -> [[f64; 4]; 4] {
    pose(EYE, [2.0, 3.0, 4.0])
}

/// A three-element path of the leaf that closes with `chain`.
fn leaf_path(record: u64, chain: &[u64], rows: [[f64; 4]; 4]) -> DesignComponentPath {
    closing_frame(
        path(
            record,
            &[
                (159, Kind::Component),
                (SUB_MODULE, Kind::Occurrence),
                (LEAF, Kind::Occurrence),
            ],
            rows,
        ),
        chain,
    )
    .0
}

struct Decided {
    ir: cadmpeg_ir::CadIr,
    losses: Vec<LossNote>,
    /// The number of tables that give their own pose.
    applied: usize,
    /// The occurrences that a later step must not move.
    protected: BTreeSet<OccurrenceId>,
}

impl Decided {
    fn notes(&self, code: F3dLossCode) -> Vec<&str> {
        self.losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .map(|loss| loss.message.as_str())
            .collect()
    }

    fn world(&self, id: &OccurrenceId) -> [[f64; 4]; 4] {
        let model = &self.ir.model;
        let parents = crate::tree::parent_ids(&model.product_definitions, &model.occurrences);
        let mut at = Some(id);
        let mut world = cadmpeg_ir::transform::Transform::identity();
        while let Some(id) = at {
            let occurrence = model
                .occurrences
                .iter()
                .find(|occurrence| &occurrence.id == id)
                .unwrap();
            world = occurrence.transform.unwrap().compose(world).unwrap();
            at = parents.get(id);
        }
        world.rows()
    }
}

/// Place the occurrences from `paths` and from one operation table for each of
/// `tables`, a path with its final pose.
fn decide(
    carriers: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
    paths: &[DesignComponentPath],
    tables: &[(&[u64], [[f64; 4]; 4])],
) -> Decided {
    decide_beside_unread(carriers, components, paths, tables, &[])
}

/// [`decide`] beside one operation table without a pose for each path of `unread`.
fn decide_beside_unread(
    carriers: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
    paths: &[DesignComponentPath],
    tables: &[(&[u64], [[f64; 4]; 4])],
    unread: &[&[u64]],
) -> Decided {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = cadmpeg_ir::CadIr::empty();
    crate::tree::assemble(
        &mut ir.model,
        project(carriers, components, paths).into(),
        None,
    );
    let mut marked = carriers.to_vec();
    crate::design::components::paths::mark_superseded(&mut marked, paths, components);
    let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
    namespace
        .set_arena(&ctx, "design_component_occurrences", &marked)
        .unwrap();
    let poses = tables
        .iter()
        .zip(950..)
        .map(|((chain, matrix), carrier)| {
            (
                (STREAM.to_owned(), chain.to_vec()),
                Some(OperationPose {
                    matrix: *matrix,
                    frame: Vec::new(),
                    carrier,
                    source_root_record_index: components[STREAM].root_component.unwrap(),
                    outer_record_index: (chain.len() > 1).then(|| chain[0]),
                    path_record_indices: chain.to_vec(),
                    path_ordinal: None,
                    table_version: Some(2),
                    record: None,
                    overruled: false,
                    container_unconfirmed: false,
                }),
            )
        })
        .chain(
            unread
                .iter()
                .map(|chain| ((STREAM.to_owned(), chain.to_vec()), None)),
        )
        .collect();
    let tables = OperationTables { poses, native: 0 };
    let mut losses = Vec::new();
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    let poses = select_tables(&ctx, token, tables, components, &ir, paths, &mut losses).unwrap();
    let applied = poses
        .values()
        .filter(|pose| !pose.overruled && pose.overruling_record().is_none())
        .count();
    let projection =
        project_protected(&ctx, token, &mut ir, &poses, &BTreeSet::new(), &mut losses).unwrap();
    Decided {
        ir,
        losses,
        applied,
        protected: projection.occurrences,
    }
}

#[test]
fn the_record_of_the_present_chain_decides_against_the_operation_table() {
    let (carriers, components) = fixture(1);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let paths = [leaf_path(900, &LEAF_CHAIN, recorded())];
    let decided = decide(&carriers, &components, &paths, &[(&LEAF_CHAIN, tabled())]);
    assert_close(decided.world(&leaf), millimetres(recorded()));
    assert_eq!(decided.notes(F3dLossCode::OperationPoseNative).len(), 1);
    assert!(decided.notes(F3dLossCode::OperationPoseApplied).is_empty());
    assert_eq!(decided.applied, 0);
    assert_eq!(decided.protected, BTreeSet::from([leaf.clone()]));

    let mut rooted = components.clone();
    rooted.get_mut(STREAM).unwrap().root_instances = [ROOT_INSTANCE].into();
    let behind_root = [leaf_path(
        900,
        &[ROOT_INSTANCE, MODULE, SUB_MODULE, LEAF],
        recorded(),
    )];
    let decided = decide(&carriers, &rooted, &behind_root, &[(&LEAF_CHAIN, tabled())]);
    assert_close(decided.world(&leaf), millimetres(recorded()));
    assert_eq!(decided.notes(F3dLossCode::OperationPoseNative).len(), 1);

    let agreeing = decide(&carriers, &components, &paths, &[(&LEAF_CHAIN, recorded())]);
    assert_close(agreeing.world(&leaf), millimetres(recorded()));
    assert!(agreeing.notes(F3dLossCode::OperationPoseNative).is_empty());
    assert_eq!(agreeing.applied, 1);
}

#[test]
fn a_record_with_the_numbers_of_the_present_chain_decides_against_the_operation_table() {
    let (carriers, components) = super::numbered::numbered_fixture();
    let leaf = instance(&carriers, &[100, 500, 600]);
    let elements = [
        (159, Kind::Component),
        (SUB_MODULE, Kind::Occurrence),
        (LEAF, Kind::Occurrence),
    ];
    let record = super::numbered::numbered_frame(path(900, &elements, recorded()), &[1, 2, 3]);
    let decided = decide(
        &carriers,
        &components,
        &[record],
        &[(&LEAF_CHAIN, tabled())],
    );
    assert_close(decided.world(&leaf), millimetres(recorded()));
    assert_eq!(decided.notes(F3dLossCode::OperationPoseNative).len(), 1);
    assert_eq!(decided.applied, 0);
}

#[test]
fn a_table_that_moves_the_container_leaves_the_occurrence_at_its_record() {
    let (carriers, components) = fixture(1);
    let paths = [leaf_path(900, &LEAF_CHAIN, recorded())];
    let moved = pose(EYE, [-1.0, 0.5, 9.0]);
    let decided = decide(
        &carriers,
        &components,
        &paths,
        &[(&LEAF_CHAIN[..2], moved), (&LEAF_CHAIN, tabled())],
    );
    assert_close(
        decided.world(&instance(&carriers, &[100, 500])),
        millimetres(moved),
    );
    assert_close(
        decided.world(&instance(&carriers, &[100, 500, 600])),
        millimetres(recorded()),
    );
}

#[test]
fn a_record_without_a_table_below_a_moved_container_is_reported() {
    let (carriers, components) = fixture(1);
    let paths = [leaf_path(900, &LEAF_CHAIN, recorded())];
    let container = &LEAF_CHAIN[..2];
    let moved = pose(EYE, [-1.0, 0.5, 9.0]);
    let decided = decide(&carriers, &components, &paths, &[(container, moved)]);
    let notes = decided.notes(F3dLossCode::OperationPoseNative);
    assert!(matches!(notes[..], [note] if note.contains("away from its record")));

    let unmoved = decide(&carriers, &components, &paths, &[]);
    let mut stored_cm = unmoved.world(&instance(&carriers, &[100, 500]));
    for row in &mut stored_cm[..3] {
        row[3] /= 10.0;
    }
    for (paths, table) in [(&paths[..], stored_cm), (&paths[..0], moved)] {
        let decided = decide(&carriers, &components, paths, &[(container, table)]);
        assert!(decided.notes(F3dLossCode::OperationPoseNative).is_empty());
    }
}

#[test]
fn a_container_that_keeps_its_place_shields_the_record_from_an_outer_move() {
    let (carriers, components) = fixture(1);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let sub = instance(&carriers, &[100, 500]);
    let moved = pose(EYE, [-1.0, 0.5, 9.0]);
    let placed = pose(EYE, [3.0, 1.0, 2.0]);
    let sub_record = closing_frame(
        path(
            901,
            &[
                (SUB_COMPONENT, Kind::Component),
                (MODULE, Kind::Occurrence),
                (SUB_MODULE, Kind::Occurrence),
            ],
            placed,
        ),
        &LEAF_CHAIN[..2],
    )
    .0;
    let paths = [leaf_path(900, &LEAF_CHAIN, recorded()), sub_record];
    for table in [placed, tabled()] {
        let decided = decide(
            &carriers,
            &components,
            &paths,
            &[(&LEAF_CHAIN[..1], moved), (&LEAF_CHAIN[..2], table)],
        );
        assert_close(
            decided.world(&instance(&carriers, &[100])),
            millimetres(moved),
        );
        assert_close(decided.world(&sub), millimetres(placed));
        assert_close(decided.world(&leaf), millimetres(recorded()));
        assert!(decided
            .notes(F3dLossCode::OperationPoseNative)
            .iter()
            .all(|note| !note.contains("away from its record")));
    }
}

#[test]
fn a_record_whose_own_table_is_unread_below_a_moved_container_is_reported() {
    let (carriers, components) = fixture(1);
    let paths = [leaf_path(900, &LEAF_CHAIN, recorded())];
    let container = &LEAF_CHAIN[..2];
    let decided = decide_beside_unread(
        &carriers,
        &components,
        &paths,
        &[(container, pose(EYE, [-1.0, 0.5, 9.0]))],
        &[&LEAF_CHAIN],
    );
    let notes = decided.notes(F3dLossCode::OperationPoseNative);
    assert!(matches!(notes[..], [note] if note.contains("away from its record")));
}

#[test]
fn an_instance_without_a_record_keeps_its_placement_with_a_loss() {
    let (carriers, components) = fixture(2);
    let paths = [leaf_path(900, &LEAF_CHAIN, recorded())];
    let other = instance(&carriers, &[400, 500, 600]);
    let before = decide(&carriers, &components, &paths, &[]);
    let decided = decide(&carriers, &components, &paths, &[(&LEAF_CHAIN, tabled())]);
    assert_close(
        decided.world(&instance(&carriers, &[100, 500, 600])),
        millimetres(recorded()),
    );
    assert_close(decided.world(&other), before.world(&other));
    let notes = decided.notes(F3dLossCode::OperationPoseNative);
    assert!(matches!(notes[..], [note] if note.contains("1 of 2 instance(s)")));
}

#[test]
fn a_record_among_several_instances_reports_that_a_moved_container_moves_the_instance() {
    let (carriers, components) = fixture(2);
    let paths = [leaf_path(900, &LEAF_CHAIN, recorded())];
    let moved = pose(EYE, [-1.0, 0.5, 9.0]);
    let local = |decided: &Decided| {
        let leaf = instance(&carriers, &[100, 500, 600]);
        let occurrences = &decided.ir.model.occurrences;
        let occurrence = occurrences.iter().find(|occurrence| occurrence.id == leaf);
        occurrence.unwrap().transform.unwrap().rows()
    };
    let before = decide(&carriers, &components, &paths, &[]);
    let decided = decide(
        &carriers,
        &components,
        &paths,
        &[(&LEAF_CHAIN[..1], moved), (&LEAF_CHAIN, tabled())],
    );
    assert_close(
        decided.world(&instance(&carriers, &[100])),
        millimetres(moved),
    );
    assert_close(local(&decided), local(&before));
    let notes = decided.notes(F3dLossCode::OperationPoseNative);
    assert!(matches!(notes[..], [note] if note.contains("moves the instance away")));
}

#[test]
fn the_operation_table_decides_without_one_record_pose_of_the_present_chain() {
    let (carriers, components) = fixture(1);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let older = leaf_path(900, &[LEAF], recorded());
    let unknown = leaf_path(900, &[UNKNOWN, LEAF], recorded());
    let present = leaf_path(900, &LEAF_CHAIN, recorded());
    let other = leaf_path(901, &LEAF_CHAIN, pose(EYE, [8.0, 8.0, 8.0]));
    for paths in [vec![], vec![older], vec![unknown], vec![present, other]] {
        let decided = decide(&carriers, &components, &paths, &[(&LEAF_CHAIN, tabled())]);
        assert_close(decided.world(&leaf), millimetres(tabled()));
        assert!(decided.notes(F3dLossCode::OperationPoseNative).is_empty());
        assert_eq!(decided.applied, 1);
    }
}

#[test]
fn a_table_without_the_present_outer_container_gives_no_pose() {
    let (carriers, components) = fixture(1);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let stored = decide(&carriers, &components, &[], &[]).world(&leaf);
    let superseded_record = || leaf_path(900, &LEAF_CHAIN[1..], recorded());
    for path in [&LEAF_CHAIN[1..], &LEAF_CHAIN[2..]] {
        for paths in [vec![], vec![superseded_record()]] {
            let decided = decide(&carriers, &components, &paths, &[(path, tabled())]);
            assert_close(decided.world(&leaf), stored);
            assert_eq!(decided.applied, 0);
            assert!(!decided.protected.contains(&leaf));
            let notes = decided.notes(F3dLossCode::OperationPoseSuperseded);
            assert!(matches!(notes[..], [note] if note.contains("assumed")));
            assert!(decided.notes(F3dLossCode::OperationPoseApplied).is_empty());
        }
    }
}

#[test]
fn the_table_of_the_present_chain_decides_beside_a_superseded_table() {
    let (carriers, components) = fixture(1);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let older = pose(EYE, [8.0, 8.0, 8.0]);
    let decided = decide(
        &carriers,
        &components,
        &[],
        &[(&LEAF_CHAIN[1..], older), (&LEAF_CHAIN, tabled())],
    );
    assert_close(decided.world(&leaf), millimetres(tabled()));
    assert_eq!(decided.applied, 1);
    assert!(decided
        .notes(F3dLossCode::OperationPoseSuperseded)
        .is_empty());
}

#[test]
fn two_tables_of_the_present_chain_beside_a_superseded_table_give_no_pose() {
    let (carriers, components) = fixture(1);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let stored = decide(&carriers, &components, &[], &[]).world(&leaf);
    let older = [(&LEAF_CHAIN[1..], tabled())];
    // Tables that share one path are one entry without a pose.
    for (shared, native, superseded) in [(&LEAF_CHAIN[..], 1, 0), (&LEAF_CHAIN[2..], 0, 1)] {
        let decided = decide_beside_unread(&carriers, &components, &[], &older, &[shared]);
        assert_close(decided.world(&leaf), stored);
        assert_eq!(decided.applied, 0);
        let count = |code| decided.notes(code).len();
        assert_eq!(count(F3dLossCode::OperationPoseNative), native);
        assert_eq!(count(F3dLossCode::OperationPoseSuperseded), superseded);
    }
}

#[test]
fn a_record_of_the_present_chain_decides_beside_a_superseded_table() {
    let (carriers, components) = fixture(1);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let paths = [leaf_path(900, &LEAF_CHAIN, recorded())];
    let table = (&LEAF_CHAIN[1..], tabled());
    let decided = decide(&carriers, &components, &paths, &[table]);
    assert_close(decided.world(&leaf), millimetres(recorded()));
    assert_eq!(decided.applied, 0);
    let notes = decided.notes(F3dLossCode::OperationPoseSuperseded);
    assert_eq!(notes.len(), 1);
}

#[test]
fn a_superseded_table_of_a_component_placed_twice_moves_no_instance() {
    let (carriers, components) = fixture(2);
    let before = decide(&carriers, &components, &[], &[]);
    let table = (&LEAF_CHAIN[1..], tabled());
    let decided = decide(&carriers, &components, &[], &[table]);
    for module in [100, 400] {
        let leaf = instance(&carriers, &[module, 500, 600]);
        assert_close(decided.world(&leaf), before.world(&leaf));
    }
    let notes = decided.notes(F3dLossCode::OperationPoseSuperseded);
    assert_eq!(notes.len(), 1);
}

/// Give the module the two-element record 900 with the pose `rows`.
fn module_record(
    carriers: &mut [DesignComponentOccurrence],
    rows: [[f64; 4]; 4],
) -> DesignComponentPath {
    let elements = [(MODULE, Kind::Component), (MODULE, Kind::Occurrence)];
    let path = closing_frame(path(900, &elements, rows), &[MODULE]).0;
    carriers[0].current_pose = Some(crate::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: path.frame_bytes.clone(),
        transform: Some(rows.try_into().unwrap()),
        superseded: false,
    });
    path
}

#[test]
fn a_two_element_record_decides_against_the_operation_table() {
    let (mut carriers, components) = fixture(1);
    let path = module_record(&mut carriers, recorded());
    let decided = decide(&carriers, &components, &[path], &[(&[MODULE], tabled())]);
    assert_close(
        decided.world(&instance(&carriers, &[100])),
        millimetres(recorded()),
    );
    assert_eq!(decided.notes(F3dLossCode::OperationPoseNative).len(), 1);
    assert_eq!(decided.applied, 0);
}

/// The module moved from its captured pose, that of `tabled`, to its record.
fn moved_module() -> [[f64; 4]; 4] {
    pose(EYE, [5.0, 6.0, 7.0])
}

#[test]
fn a_container_at_its_record_moves_no_occurrence_away_from_a_record() {
    let (mut carriers, components) = fixture(1);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let paths = [
        module_record(&mut carriers, moved_module()),
        leaf_path(901, &LEAF_CHAIN, recorded()),
    ];
    // The sub-module stands at (9, 9, 9) in the module. Its table states that
    // placement in the captured module, another one, or is absent.
    for (sub, moves) in [
        (None, false),
        (Some(pose(EYE, [11.0, 12.0, 13.0])), false),
        (Some(pose(EYE, [12.0, 12.0, 13.0])), true),
    ] {
        let mut tables = vec![(&LEAF_CHAIN[..1], tabled())];
        tables.extend(sub.map(|rows| (&LEAF_CHAIN[..2], rows)));
        let decided = decide(&carriers, &components, &paths, &tables);
        let away = decided
            .notes(F3dLossCode::OperationPoseNative)
            .iter()
            .filter(|note| note.contains("away from its record"))
            .count();
        assert_eq!(away, usize::from(moves));
        assert_close(
            decided.world(&instance(&carriers, &[100])),
            millimetres(moved_module()),
        );
        let mut expected = recorded();
        expected[0][3] += f64::from(u8::from(moves));
        assert_close(decided.world(&leaf), millimetres(expected));
    }
}

#[test]
fn a_record_that_agrees_with_the_table_holds_against_a_later_move_of_the_container() {
    let (mut carriers, components) = fixture(1);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let module = module_record(&mut carriers, moved_module());
    let tables = [(&LEAF_CHAIN[..1], tabled()), (&LEAF_CHAIN[..], recorded())];
    let paths = [module.clone(), leaf_path(901, &LEAF_CHAIN, recorded())];
    let decided = decide(&carriers, &components, &paths, &tables);
    assert_close(decided.world(&leaf), millimetres(recorded()));
    let carried = |decided: &Decided| {
        decided
            .notes(F3dLossCode::OperationPoseFrameAssumed)
            .iter()
            .any(|note| note.contains("stands at its component-path record"))
    };
    assert!(!carried(&decided));
    // Without the record, the later move of the module carries the leaf.
    let decided = decide(&carriers, &components, &[module], &tables);
    let mut expected = recorded();
    for row in &mut expected[..3] {
        row[3] += 3.0;
    }
    assert_close(decided.world(&leaf), millimetres(expected));
    assert!(carried(&decided));
}

/// Give the sub-module the two-element record 900 with the pose of `moved_module`.
fn sub_module_record(carriers: &mut [DesignComponentOccurrence]) -> DesignComponentPath {
    let elements = [
        (SUB_COMPONENT, Kind::Component),
        (SUB_MODULE, Kind::Occurrence),
    ];
    let record = closing_frame(path(900, &elements, moved_module()), &LEAF_CHAIN[..2]).0;
    let sub = carriers
        .iter_mut()
        .find(|carrier| u64::from(carrier.record_index) == SUB_MODULE)
        .unwrap();
    sub.current_pose = Some(crate::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: record.frame_bytes.clone(),
        transform: Some(moved_module().try_into().unwrap()),
        superseded: false,
    });
    record
}

#[test]
fn a_superseded_table_of_a_container_states_no_captured_position() {
    let (mut carriers, components) = fixture(1);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let record = sub_module_record(&mut carriers);
    let mut carried = recorded();
    for row in &mut carried[..3] {
        row[3] += 3.0;
    }
    for (chain, expected, superseded) in [
        (&LEAF_CHAIN[..2], carried, false),
        (&LEAF_CHAIN[1..2], recorded(), true),
    ] {
        let tables = [(chain, tabled()), (&LEAF_CHAIN[..], recorded())];
        let decided = decide(
            &carriers,
            &components,
            std::slice::from_ref(&record),
            &tables,
        );
        assert_close(
            decided.world(&instance(&carriers, &[100, 500])),
            millimetres(moved_module()),
        );
        assert_close(decided.world(&leaf), millimetres(expected));
        assert!(decided
            .notes(F3dLossCode::OperationPoseFrameAssumed)
            .iter()
            .any(|note| note.contains("stands at its component-path record")));
        let [native, older] = [
            F3dLossCode::OperationPoseNative,
            F3dLossCode::OperationPoseSuperseded,
        ]
        .map(|code| decided.notes(code).len());
        assert_eq!((native, older), if superseded { (0, 1) } else { (1, 0) });
    }
}

#[test]
fn a_nested_two_element_record_below_a_moved_container_is_reported() {
    let (mut carriers, components) = fixture(1);
    let record = sub_module_record(&mut carriers);
    let tables = [(&LEAF_CHAIN[..1], tabled()), (&LEAF_CHAIN[..2], recorded())];
    let decided = decide(&carriers, &components, &[record], &tables);
    let away = decided
        .notes(F3dLossCode::OperationPoseNative)
        .iter()
        .filter(|note| note.contains("away from its record"))
        .count();
    assert_eq!(away, 1);
}

/// The three-element record 902 of the sub-module in the module.
fn longer_sub_module_record(rows: [[f64; 4]; 4]) -> DesignComponentPath {
    let elements = [
        (MODULE, Kind::Occurrence),
        (SUB_COMPONENT, Kind::Component),
        (SUB_MODULE, Kind::Occurrence),
    ];
    closing_frame(path(902, &elements, rows), &LEAF_CHAIN[..2]).0
}

/// The notes on an occurrence inside a container that stands at its record.
fn container_notes(decided: &Decided) -> usize {
    decided
        .notes(F3dLossCode::OperationPoseFrameAssumed)
        .iter()
        .filter(|note| note.contains("stands at its component-path record"))
        .count()
}

#[test]
fn a_container_at_a_longer_record_without_a_table_leaves_the_table_pose_assumed() {
    let sub_pose = pose(EYE, [1.0, 2.0, 8.0]);
    // The leaf is stored at the origin of the sub-module.
    for (rows, assumed) in [(sub_pose, 0), (recorded(), 1)] {
        // The module has no record, or a record that its table confirms.
        for module_at_record in [false, true] {
            let (mut carriers, components) = fixture(1);
            let mut paths = vec![longer_sub_module_record(sub_pose)];
            let mut tables = vec![(&LEAF_CHAIN[..], rows)];
            if module_at_record {
                paths.push(module_record(&mut carriers, tabled()));
                tables.push((&LEAF_CHAIN[..1], tabled()));
            }
            let decided = decide(&carriers, &components, &paths, &tables);
            assert_close(
                decided.world(&instance(&carriers, &[100, 500])),
                millimetres(sub_pose),
            );
            assert_close(
                decided.world(&instance(&carriers, &[100, 500, 600])),
                millimetres(rows),
            );
            assert_eq!(container_notes(&decided), assumed);
        }
    }
}

#[test]
fn the_usable_table_of_a_container_at_a_longer_record_confirms_its_captured_pose() {
    let (carriers, components) = fixture(1);
    let sub_pose = pose(EYE, [1.0, 2.0, 8.0]);
    let tables = [(&LEAF_CHAIN[..2], sub_pose), (&LEAF_CHAIN[..], recorded())];
    let paths = [longer_sub_module_record(sub_pose)];
    let decided = decide(&carriers, &components, &paths, &tables);
    assert_close(
        decided.world(&instance(&carriers, &[100, 500, 600])),
        millimetres(recorded()),
    );
    assert_eq!(container_notes(&decided), 0);
}

#[test]
fn a_superseded_table_of_a_container_at_a_longer_record_confirms_no_captured_pose() {
    let (carriers, components) = fixture(1);
    let sub_pose = pose(EYE, [1.0, 2.0, 8.0]);
    let paths = [longer_sub_module_record(sub_pose)];
    for (rows, assumed) in [(sub_pose, 0), (recorded(), 1)] {
        let tables = [(&LEAF_CHAIN[1..2], tabled()), (&LEAF_CHAIN[..], rows)];
        let decided = decide(&carriers, &components, &paths, &tables);
        assert_close(
            decided.world(&instance(&carriers, &[100, 500])),
            millimetres(sub_pose),
        );
        assert_close(
            decided.world(&instance(&carriers, &[100, 500, 600])),
            millimetres(rows),
        );
        assert_eq!(container_notes(&decided), assumed);
        let superseded = decided.notes(F3dLossCode::OperationPoseSuperseded);
        assert_eq!(superseded.len(), 1);
    }
}
