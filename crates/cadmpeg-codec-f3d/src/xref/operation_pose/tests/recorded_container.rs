// SPDX-License-Identifier: Apache-2.0
//! Operation tables of occurrences inside an occurrence that stands at its
//! component-path record.

use super::{assert_rows, entry_frame, frame_assumed, shifted, TURNED};
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use crate::records::xref::XrefCurrentPose;
use crate::xref::operation_pose::OperationPose;
use crate::xref_compose::operation_pose::project;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::transform::Transform;
use std::collections::{BTreeMap, BTreeSet};

type Rows = [[f64; 4]; 3];

const CONTAINER: u32 = 12;
const RECORD: Rows = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, -1.0, 20.0],
    [0.0, 1.0, 0.0, 50.0],
];

fn affine(rows: Rows) -> Transform {
    Transform::affine(rows).unwrap()
}

/// The product of the placements `chain`, outermost first.
fn product(chain: &[Rows]) -> Transform {
    chain.iter().fold(Transform::identity(), |world, local| {
        world.compose(affine(*local)).unwrap()
    })
}

fn centimetres(transform: Transform) -> [[f64; 4]; 4] {
    let mut rows = transform.rows();
    for row in &mut rows[..3] {
        row[3] /= 10.0;
    }
    rows
}

/// One occurrence of a chain: its record, its placement in the model, the
/// placement of its carrier, and the final entry of its table.
struct Link {
    record: u32,
    placed: Rows,
    stored: Rows,
    table: Option<Transform>,
    /// The placements that the path of the table names in front of `chain`.
    former: &'static [u64],
}

fn link(record: u32, stored: Rows, table: Option<Transform>) -> Link {
    Link {
        record,
        placed: stored,
        stored,
        table,
        former: &[],
    }
}

/// The container at its record, with the captured pose of its own table.
fn container(captured: Option<Rows>) -> Link {
    Link {
        placed: RECORD,
        ..link(CONTAINER, TURNED, captured.map(affine))
    }
}

/// Project the tables of `chain`, outermost first. The first occurrence has the
/// record `RECORD`, which takes precedence over its table where `overruled`.
fn projected(chain: &[Link], overruled: bool) -> (Vec<Transform>, usize) {
    projected_at(RECORD, chain, overruled)
}

/// [`projected`] with `record` in place of `RECORD`.
fn projected_at(record: Rows, chain: &[Link], overruled: bool) -> (Vec<Transform>, usize) {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut carriers = Vec::new();
    let mut poses = BTreeMap::new();
    let mut path = Vec::new();
    for (at, link) in chain.iter().enumerate() {
        let id = format!(
            "f3d:Design1/BulkStream.dat:design-component-occurrence#{}",
            link.record
        );
        let mut carrier = DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
            id: id.clone(),
            class_tag: "318".to_owned().try_into().unwrap(),
            record_index: link.record,
            byte_offset: 0,
            component_record_index: 3,
            component_guid: "2ad641b3-9ea3-4e5f-a4da-926c3faeccae"
                .to_owned()
                .try_into()
                .unwrap(),
            occurrence_guid: format!("22222222-2222-4222-8222-0000000000{}", link.record)
                .try_into()
                .unwrap(),
            placement: DesignComponentOccurrencePlacement::Explicit {
                ordinal: std::num::NonZeroU32::MIN,
                transform: centimetres(affine(link.stored)).try_into().unwrap(),
            },
            owner_entity: 4,
        })
        .unwrap();
        if at == 0 {
            carrier.current_pose = Some(XrefCurrentPose {
                carrier_record_index: 900,
                frame_bytes: Vec::new().into(),
                transform: Some(centimetres(affine(record)).try_into().unwrap()),
            });
        }
        carriers.push(carrier);
        path.push(u64::from(link.record));
        if let Some(world) = link.table {
            let matrix = centimetres(world);
            let named = [link.former, &path].concat();
            poses.insert(
                id.clone(),
                OperationPose {
                    matrix,
                    frame: entry_frame(1, &named, 2, [1, 0], matrix),
                    carrier: 20,
                    source_root_record_index: 3,
                    outer_record_index: (named.len() > 1).then(|| named[0]),
                    path_record_indices: named,
                    path_ordinal: None,
                    table_version: Some(1),
                    overruled: at == 0 && overruled,
                },
            );
        }
        let mut occurrence = Occurrence::new(
            format!("f3d:model:occurrence#{at}").try_into().unwrap(),
            "f3d:model:definition#test".to_owned().try_into().unwrap(),
            Transform::affine(link.placed),
        );
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(&id);
        ir.model.occurrences.push(occurrence);
    }
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "design_component_occurrences", &carriers)
        .unwrap();
    let parents = (0..chain.len())
        .map(|at| at.checked_sub(1))
        .collect::<Vec<_>>();
    ir.model.product_definitions = crate::tree::owned_by(&mut ir.model.occurrences, &parents);
    let mut losses = Vec::new();
    project(&ctx, &mut ir, &poses, &BTreeSet::new(), &mut losses).unwrap();
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::OperationPoseDisagrees.kind()));
    let native = ir
        .native
        .namespace_any("f3d")
        .unwrap()
        .arena_as::<DesignComponentOccurrence>("design_component_occurrences")
        .unwrap();
    let stored = native
        .iter()
        .find(|carrier| carrier.record_index == CONTAINER)
        .unwrap();
    assert_eq!(stored.current_pose, carriers[0].current_pose);
    assert_eq!(
        stored.operation_pose.is_some(),
        chain[0].table.is_some() && !overruled
    );
    let transforms = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.transform.unwrap())
        .collect();
    (transforms, frame_assumed(&losses))
}

const ORIGIN: Rows = shifted(0.0, 0.0, 0.0);
const STORED: Rows = shifted(0.0, 30.0, 0.0);
const MOVED: Rows = shifted(0.0, 5.0, 8.0);

#[test]
fn a_move_after_the_captured_position_carries_the_contained_occurrence() {
    // The two tables state one captured position, which gives the placement of the
    // contained occurrence. It is assumed where the carrier states another one.
    for (local, assumed) in [(STORED, 0), (MOVED, 1)] {
        let (placed, frames) = projected(
            &[
                container(Some(TURNED)),
                link(10, STORED, Some(product(&[TURNED, local]))),
            ],
            true,
        );
        assert_rows(placed[0], RECORD);
        assert_rows(placed[1], local);
        assert_eq!(frames, assumed);
    }
}

#[test]
fn a_captured_move_leaves_the_table_pose_in_the_root_component_frame() {
    for local in [STORED, MOVED] {
        let (placed, frames) = projected(
            &[
                container(Some(RECORD)),
                link(10, STORED, Some(product(&[RECORD, local]))),
            ],
            true,
        );
        assert_rows(placed[0], RECORD);
        assert_rows(placed[1], local);
        assert_eq!(frames, 0);
    }
}

#[test]
fn a_recorded_container_without_a_table_is_assumed_to_stand_at_its_captured_pose() {
    for (local, assumed) in [(STORED, 0), (MOVED, 1)] {
        let (placed, frames) = projected(
            &[
                container(None),
                link(10, STORED, Some(product(&[RECORD, local]))),
            ],
            true,
        );
        assert_rows(placed[0], RECORD);
        assert_rows(placed[1], local);
        assert_eq!(frames, assumed);
    }
}

#[test]
fn a_move_after_the_captured_position_carries_every_contained_level() {
    // The occurrence between the container and the last one has a table or none.
    for table in [None, Some(product(&[TURNED, STORED]))] {
        let (placed, frames) = projected(
            &[
                container(Some(TURNED)),
                link(11, STORED, table),
                link(10, MOVED, Some(product(&[TURNED, STORED, MOVED]))),
            ],
            true,
        );
        assert_rows(placed[0], RECORD);
        assert_rows(placed[1], STORED);
        assert_rows(placed[2], MOVED);
        assert_eq!(frames, 0);
    }
}

#[test]
fn a_container_that_its_table_places_gives_the_frame_of_the_table() {
    // The record of the container is superseded: its table places it.
    let mut outer = container(Some(TURNED));
    outer.placed = ORIGIN;
    let (placed, frames) = projected(
        &[outer, link(10, STORED, Some(product(&[TURNED, MOVED])))],
        false,
    );
    assert_rows(placed[0], TURNED);
    assert_rows(placed[1], MOVED);
    assert_eq!(frames, 0);
}

#[test]
fn a_container_table_that_names_a_former_container_states_no_captured_position() {
    for (local, assumed) in [(STORED, 0), (MOVED, 1)] {
        let mut outer = container(Some(TURNED));
        outer.former = &[13];
        let (placed, frames) = projected(
            &[outer, link(10, STORED, Some(product(&[RECORD, local])))],
            true,
        );
        assert_rows(placed[0], RECORD);
        assert_rows(placed[1], local);
        assert_eq!(frames, assumed);
    }
}

#[test]
fn a_container_that_returns_to_the_origin_carries_the_contained_occurrence() {
    for captured in [Some(TURNED), None] {
        for (local, assumed) in [(STORED, 0), (MOVED, 1)] {
            let mut outer = container(captured);
            outer.placed = ORIGIN;
            let world = product(&[captured.unwrap_or(ORIGIN), local]);
            let (placed, frames) =
                projected_at(ORIGIN, &[outer, link(10, STORED, Some(world))], true);
            assert_rows(placed[0], ORIGIN);
            assert_rows(placed[1], local);
            assert_eq!(frames, assumed);
        }
    }
}

#[test]
fn the_stored_placement_decides_where_it_confirms_the_table_pose_alone() {
    // The tables of the contained occurrences state the pose of the record. Each
    // occurrence takes the reading that its own stored placement confirms.
    for (stored, local, assumed) in [
        (STORED, product(&[STORED]), 0),
        (
            MOVED,
            affine(TURNED)
                .try_inverse_affine()
                .unwrap()
                .compose(product(&[RECORD, STORED]))
                .unwrap(),
            1,
        ),
    ] {
        let (placed, frames) = projected(
            &[
                container(Some(TURNED)),
                link(10, stored, Some(product(&[RECORD, STORED]))),
            ],
            true,
        );
        assert_rows(placed[0], RECORD);
        assert!(crate::xref::operation_pose::agree(placed[1], local));
        assert_eq!(frames, assumed);
    }
    let (placed, frames) = projected(
        &[
            container(Some(TURNED)),
            link(11, STORED, Some(product(&[RECORD, STORED]))),
            link(10, MOVED, Some(product(&[RECORD, STORED, MOVED]))),
        ],
        true,
    );
    assert_rows(placed[1], STORED);
    assert_rows(placed[2], MOVED);
    assert_eq!(frames, 0);
}

#[test]
fn a_container_with_a_superseded_record_at_its_placement_charges_no_captured_position() {
    // The superseded record equals the placement of the carrier; the table places it.
    let mut outer = container(Some(TURNED));
    outer.placed = RECORD;
    let (placed, frames) = projected(
        &[outer, link(10, STORED, Some(product(&[TURNED, MOVED])))],
        false,
    );
    assert_rows(placed[0], TURNED);
    assert_rows(placed[1], MOVED);
    assert_eq!(frames, 0);
}
