// SPDX-License-Identifier: Apache-2.0
//! Component paths against the operation tables of the same occurrences.

use cadmpeg_ir::report::loss::LossNote;

use super::*;
use crate::xref::operation_pose::{OperationPose, OperationTables};
use crate::xref_compose::operation_pose::{project_protected, select_tables};

const MODULE: u64 = 100;
const UNKNOWN: u64 = 999;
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
    world: [[f64; 4]; 4],
    losses: Vec<LossNote>,
    /// Whether the native occurrence retains the table as its applied pose.
    applied: bool,
}

impl Decided {
    fn count(&self, code: F3dLossCode) -> usize {
        self.losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    }
}

/// Place the occurrence at `chain` from `paths` and from a table with that path
/// and the pose `table`.
fn decide(
    carriers: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
    paths: &[DesignComponentPath],
    chain: &[u64],
    table: [[f64; 4]; 4],
) -> Decided {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = cadmpeg_ir::CadIr::empty();
    crate::tree::assemble(
        &mut ir.model,
        project(carriers, components, paths).into(),
        None,
    );
    let namespace = ir.native.namespace_mut(cadmpeg_ir::codec_id!("f3d"));
    namespace
        .set_arena(&ctx, "design_component_occurrences", carriers)
        .unwrap();
    namespace
        .set_arena(&ctx, "design_component_paths", paths)
        .unwrap();
    let tables = OperationTables {
        poses: BTreeMap::from([(
            (STREAM.to_owned(), chain.to_vec()),
            Some(OperationPose {
                matrix: table,
                frame: Vec::new(),
                carrier: 950,
                source_root_record_index: components[STREAM].root_component.unwrap(),
                outer_record_index: (chain.len() > 1).then(|| chain[0]),
                path_record_indices: chain.to_vec(),
                path_ordinal: None,
                table_version: Some(2),
            }),
        )]),
        native: 0,
    };
    let mut losses = Vec::new();
    let poses = select_tables(&ctx, tables, components, &ir, &mut losses).unwrap();
    let applied = !poses.is_empty();
    project_protected(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut losses).unwrap();
    let records = chain
        .iter()
        .map(|record| u32::try_from(*record).unwrap())
        .collect::<Vec<_>>();
    let parents = crate::tree::parent_ids(&ir.model.product_definitions, &ir.model.occurrences);
    let mut at = Some(instance(carriers, &records));
    let mut world = cadmpeg_ir::transform::Transform::identity();
    while let Some(id) = at {
        let occurrence = ir
            .model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id == id)
            .unwrap();
        world = occurrence.transform.unwrap().compose(world).unwrap();
        at = parents.get(&id).cloned();
    }
    Decided {
        world: world.rows(),
        losses,
        applied,
    }
}

#[test]
fn the_record_of_the_present_chain_decides_against_the_operation_table() {
    let (carriers, components) = fixture(1);
    let paths = [leaf_path(900, &LEAF_CHAIN, recorded())];
    let decided = decide(&carriers, &components, &paths, &LEAF_CHAIN, tabled());
    assert_close(decided.world, millimetres(recorded()));
    assert_eq!(decided.count(F3dLossCode::OperationPoseNative), 1);
    assert!(!decided.applied);

    let agreeing = decide(&carriers, &components, &paths, &LEAF_CHAIN, recorded());
    assert_close(agreeing.world, millimetres(recorded()));
    assert_eq!(agreeing.count(F3dLossCode::OperationPoseNative), 0);
    assert!(agreeing.applied);
}

#[test]
fn the_operation_table_decides_without_one_record_pose_of_the_present_chain() {
    let (carriers, components) = fixture(1);
    let older = leaf_path(900, &[LEAF], recorded());
    let unknown = leaf_path(900, &[UNKNOWN, LEAF], recorded());
    let present = leaf_path(900, &LEAF_CHAIN, recorded());
    let other = leaf_path(901, &LEAF_CHAIN, pose(EYE, [8.0, 8.0, 8.0]));
    for paths in [vec![], vec![older], vec![unknown], vec![present, other]] {
        let decided = decide(&carriers, &components, &paths, &LEAF_CHAIN, tabled());
        assert_close(decided.world, millimetres(tabled()));
        assert_eq!(decided.count(F3dLossCode::OperationPoseNative), 0);
        assert!(decided.applied);
    }
}

#[test]
fn a_two_element_record_decides_against_the_operation_table() {
    let (mut carriers, components) = fixture(1);
    let path = closing_frame(
        path(
            900,
            &[(MODULE, Kind::Component), (MODULE, Kind::Occurrence)],
            recorded(),
        ),
        &[MODULE],
    )
    .0;
    carriers[0].current_pose = Some(crate::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: path.frame_bytes.clone(),
        transform: Some(recorded().try_into().unwrap()),
    });
    let decided = decide(&carriers, &components, &[path], &[MODULE], tabled());
    assert_close(decided.world, millimetres(recorded()));
    assert_eq!(decided.count(F3dLossCode::OperationPoseNative), 1);
    assert!(!decided.applied);
}
