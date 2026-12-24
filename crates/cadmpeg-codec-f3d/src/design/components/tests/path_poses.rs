// SPDX-License-Identifier: Apache-2.0
//! Component-path world poses applied to expanded nested occurrences.

mod superseded;
mod under_operations;

use cadmpeg_core::serde_erase::json;
use std::collections::{BTreeMap, BTreeSet};
use std::mem::size_of;

use cadmpeg_ir::ids::OccurrenceId;

use super::{
    carrier, guid, nested_fixture, placed, ComponentDefinition, DesignComponentOccurrence,
    StreamComponents, STREAM,
};
use crate::loss::F3dLossCode;
use crate::records::component_path::{
    ComponentPathTransform, DesignComponentPath, DesignComponentPathElement,
    DesignComponentPathElementKind as Kind,
};
use crate::records::feature::assembly_features::DesignComponentOccurrencePlacement;

const TOLERANCE: f64 = 1e-9;
const SUB_MODULE: u64 = 500;
const LEAF: u64 = 600;
const SUB_COMPONENT: u64 = 150;
const SUB_ENTITY: u64 = 151;

fn pose(rows: [[f64; 3]; 3], translation: [f64; 3]) -> [[f64; 4]; 4] {
    [
        [rows[0][0], rows[0][1], rows[0][2], translation[0]],
        [rows[1][0], rows[1][1], rows[1][2], translation[1]],
        [rows[2][0], rows[2][1], rows[2][2], translation[2]],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

const EYE: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn path(carrier: u64, elements: &[(u64, Kind)], rows: [[f64; 4]; 4]) -> DesignComponentPath {
    let discriminator = u32::try_from(carrier).unwrap();
    DesignComponentPath {
        id: format!("{STREAM}:design-component-path#{carrier}"),
        carrier_record_index: carrier,
        elements: elements
            .iter()
            .map(|(record_index, kind)| DesignComponentPathElement {
                record_index: *record_index,
                kind: *kind,
                discriminator,
            })
            .collect(),
        transform: Some(ComponentPathTransform::try_from(rows).unwrap()),
        frame_bytes: Vec::new().into(),
    }
}

/// The nested fixture plus a sub-module (record 500, definition 150) of the
/// module (record 100) that holds a leaf (record 600) of definition 159.
/// `modules` is the number of root-contained instances of the module.
fn fixture(
    modules: usize,
) -> (
    Vec<DesignComponentOccurrence>,
    BTreeMap<String, StreamComponents>,
) {
    let (mut carriers, mut components) = nested_fixture();
    components.get_mut(STREAM).unwrap().roots.insert(
        SUB_COMPONENT,
        ComponentDefinition {
            root_entity: SUB_ENTITY,
            context_uuid: guid("00000000-0000-4000-8000-000000000150"),
            name: Some("Sub".to_owned()),
        },
    );
    let mut sub = carrier(
        SUB_MODULE,
        "00000000-0000-4000-8000-000000000005",
        placed(3, pose(EYE, [9.0, 9.0, 9.0])),
        101,
    );
    sub.component_record_index = SUB_COMPONENT;
    let leaf = carrier(
        LEAF,
        "00000000-0000-4000-8000-000000000006",
        DesignComponentOccurrencePlacement::Base,
        SUB_ENTITY,
    );
    carriers.extend([sub, leaf]);
    if modules == 2 {
        let mut second = carrier(
            400,
            "00000000-0000-4000-8000-000000000004",
            placed(1, pose(EYE, [1.0, 1.0, 1.0])),
            super::DOCUMENT_ROOT,
        );
        second.component_record_index = 100;
        carriers.push(second);
    }
    (carriers, components)
}

fn project(
    carriers: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
    paths: &[DesignComponentPath],
) -> super::super::LocalComponentProjection {
    project_with_scopes(carriers, components, paths, &[])
}

fn by_record(carriers: &[DesignComponentOccurrence], record: u32) -> &DesignComponentOccurrence {
    carriers
        .iter()
        .find(|carrier| carrier.record_index == record)
        .unwrap()
}

/// The instance of `record` below the chain of records `outer`, outermost first.
fn instance(carriers: &[DesignComponentOccurrence], chain: &[u32]) -> OccurrenceId {
    let (first, rest) = chain.split_first().unwrap();
    let mut id = crate::record_ids::neutral_component_occurrence_id(
        &by_record(carriers, *first).occurrence_guid,
    );
    for record in rest {
        id = crate::ids::nested_occurrence_id(
            &id,
            &crate::record_ids::neutral_component_occurrence_id(
                &by_record(carriers, *record).occurrence_guid,
            ),
        );
    }
    id
}

/// Two modules hold one leaf. A frame with a source reference that places one of
/// them leaves the leaf of the other one what a path, a copy and a native
/// record name; two frames of one form leave none.
#[test]
fn a_sourced_frame_takes_no_instance_from_another_frame_form() {
    use super::super::paths::LocalOccurrencePaths;
    use crate::xref::unique_instance;
    let (mut carriers, components) = fixture(2);
    let rows = pose(EYE, [2.0, 3.0, 4.0]);
    let path = path(
        900,
        &[(159, Kind::Component), (600, Kind::Occurrence)],
        rows,
    );
    let read = |carriers: &[DesignComponentOccurrence]| {
        let projection = project(carriers, &components, std::slice::from_ref(&path));
        let id = instance(carriers, &[100, 500, 600]);
        let posed = world(&projection, &id);
        let assumed = has(&projection, F3dLossCode::LocalOccurrenceCarrierAssumed);
        let mut expanded = cadmpeg_ir::CadIr::empty().model;
        crate::tree::assemble(&mut expanded, projection.into(), None);
        let paths = LocalOccurrencePaths::new(
            carriers,
            &[],
            &expanded.product_definitions,
            &expanded.occurrences,
            &[],
        );
        let leaf = by_record(carriers, 600);
        let named = crate::record_ids::neutral_component_occurrence_id(&leaf.occurrence_guid);
        let copied = paths.expanded(STREAM, &named);
        let native = unique_instance(
            expanded.occurrences.iter().filter(|occurrence| {
                occurrence
                    .native_ref
                    .as_ref()
                    .is_some_and(|native| native.as_str() == leaf.id)
            }),
            paths.sourced(),
        )
        .map(|occurrence| occurrence.id.clone());
        (posed, assumed, copied, native, id)
    };
    let (_, assumed, copied, native, _) = read(&carriers);
    assert!(!assumed);
    assert_eq!((copied, native), (None, None));

    let source = std::num::NonZeroU64::new(90).unwrap();
    let second = carriers.pop().unwrap();
    assert_eq!(second.record_index, 400);
    carriers.push(second.with_source_record(source).unwrap());
    let (posed, assumed, copied, native, id) = read(&carriers);
    assert_close(posed, millimetres(rows));
    assert!(assumed);
    assert_eq!((copied, native), (Some(id.clone()), Some(id)));
}

/// The world placement of the projected instance `id`: its placement under
/// each instance it sits in, outermost first.
fn world(projection: &super::super::LocalComponentProjection, id: &OccurrenceId) -> [[f64; 4]; 4] {
    let transform = |id: &OccurrenceId| {
        projection
            .occurrences
            .iter()
            .find(|occurrence| &occurrence.id == id)
            .unwrap()
            .transform
            .unwrap()
    };
    let parent = |id: &OccurrenceId| {
        projection
            .placements
            .iter()
            .find(|(child, _)| child == id)
            .and_then(|(_, parent)| parent.clone())
    };
    let mut world = transform(id);
    let mut current = id.clone();
    while let Some(above) = parent(&current) {
        world = transform(&above).compose(world).unwrap();
        current = above;
    }
    world.rows()
}

fn local(projection: &super::super::LocalComponentProjection, id: &OccurrenceId) -> [[f64; 4]; 4] {
    projection
        .occurrences
        .iter()
        .find(|occurrence| &occurrence.id == id)
        .unwrap()
        .transform
        .unwrap()
        .rows()
}

/// A centimetre pose as the millimetre world matrix it states.
fn millimetres(mut rows: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    for row in &mut rows[..3] {
        row[3] *= 10.0;
    }
    rows
}

fn assert_close(actual: [[f64; 4]; 4], expected: [[f64; 4]; 4]) {
    for (left, right) in actual.iter().flatten().zip(expected.iter().flatten()) {
        assert!(
            (left - right).abs() < TOLERANCE,
            "{actual:?} != {expected:?}"
        );
    }
}

fn codes(projection: &super::super::LocalComponentProjection) -> Vec<String> {
    projection
        .losses
        .iter()
        .map(|loss| format!("{:?}", loss.code))
        .collect()
}

fn has(projection: &super::super::LocalComponentProjection, code: F3dLossCode) -> bool {
    projection
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

#[test]
fn paths_of_two_and_more_elements_place_nested_instances_outermost_inward() {
    let (carriers, components) = fixture(1);
    let leaf_pose = pose(
        [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        [0.5, 0.25, 2.0],
    );
    // A mirrored placement is valid.
    let sub_pose = pose(
        [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [2.0, 0.0, 1.0],
    );
    let two = pose(EYE, [1.0, 2.0, 3.0]);
    let paths = [
        path(900, &[(159, Kind::Component), (200, Kind::Occurrence)], two),
        path(
            901,
            &[
                (SUB_COMPONENT, Kind::Component),
                (SUB_MODULE, Kind::Occurrence),
                (100, Kind::Occurrence),
            ],
            sub_pose,
        ),
        // Elements in record order, as stored: the component first here, the
        // leaf last, the containing records between.
        path(
            902,
            &[
                (159, Kind::Component),
                (100, Kind::Occurrence),
                (SUB_MODULE, Kind::Occurrence),
                (LEAF, Kind::Occurrence),
            ],
            leaf_pose,
        ),
    ];
    let projection = project(&carriers, &components, &paths);
    let leaf = instance(&carriers, &[100, 500, 600]);
    let sub = instance(&carriers, &[100, 500]);
    let direct = instance(&carriers, &[100, 200]);
    assert_close(world(&projection, &direct), millimetres(two));
    assert_close(world(&projection, &sub), millimetres(sub_pose));
    // The sub-module's stored placement was stale; the leaf still lands on its
    // own pose because its parent was corrected first.
    assert_close(world(&projection, &leaf), millimetres(leaf_pose));
    let determinant = {
        let rows = world(&projection, &sub);
        rows[0][0] * rows[1][1] * rows[2][2]
    };
    assert!(determinant < 0.0);
    assert!(has(&projection, F3dLossCode::LocalOccurrencePathPose));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseDisagrees
    ));
    // The sibling that no path names keeps its stored placement.
    let stored = local(
        &project(&carriers, &components, &[]),
        &instance(&carriers, &[100, 300]),
    );
    assert_close(
        local(&projection, &instance(&carriers, &[100, 300])),
        stored,
    );
}

#[test]
fn contained_records_decide_between_instances_of_one_definition() {
    let (carriers, components) = fixture(2);
    let bare = path(
        900,
        &[(159, Kind::Component), (200, Kind::Occurrence)],
        pose(EYE, [1.0, 2.0, 3.0]),
    );
    let projection = project(&carriers, &components, std::slice::from_ref(&bare));
    // Two instances of record 200 match, so the carrier applies to neither.
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
    assert!(!has(&projection, F3dLossCode::LocalOccurrencePathPose));
    let unplaced = project(&carriers, &components, &[]);
    for module in [100, 400] {
        let id = instance(&carriers, &[module, 200]);
        assert_close(local(&projection, &id), local(&unplaced, &id));
    }

    let named = path(
        901,
        &[
            (159, Kind::Component),
            (200, Kind::Occurrence),
            (400, Kind::Occurrence),
        ],
        pose(EYE, [4.0, 0.0, 0.0]),
    );
    let projection = project(&carriers, &components, &[bare, named.clone()]);
    let placed = instance(&carriers, &[400, 200]);
    assert_close(
        world(&projection, &placed),
        millimetres(pose(EYE, [4.0, 0.0, 0.0])),
    );
    let other = instance(&carriers, &[100, 200]);
    assert_close(
        world(&projection, &other),
        millimetres(pose(EYE, [1.0, 2.0, 3.0])),
    );
    assert!(has(&projection, F3dLossCode::LocalOccurrencePathPose));
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
}

#[test]
fn unmatched_paths_are_refused_with_a_loss() {
    let (carriers, components) = fixture(1);
    let unplaced = project(&carriers, &components, &[]);
    let rows = pose(EYE, [8.0, 8.0, 8.0]);
    let refused = [
        // A leaf below a record that does not contain it.
        path(
            900,
            &[
                (159, Kind::Component),
                (200, Kind::Occurrence),
                (SUB_MODULE, Kind::Occurrence),
            ],
            rows,
        ),
        // No component element.
        path(
            901,
            &[(200, Kind::Occurrence), (300, Kind::Occurrence)],
            rows,
        ),
        // An element that no carrier names.
        path(
            902,
            &[
                (159, Kind::Component),
                (200, Kind::Occurrence),
                (777, Kind::Other),
            ],
            rows,
        ),
        // A component that is not the leaf's definition.
        path(
            903,
            &[(150, Kind::Component), (200, Kind::Occurrence)],
            rows,
        ),
    ];
    let projection = project(&carriers, &components, &refused);
    assert!(!has(&projection, F3dLossCode::LocalOccurrencePathPose));
    let message = projection
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::LocalOccurrencePathPoseUnresolved.kind())
        .map(|loss| loss.message.clone())
        .expect("unresolved loss");
    assert!(
        message.starts_with("4 component-path carrier(s)"),
        "{message}"
    );
    for chain in [&[100_u32, 200][..], &[100, 300], &[100, 500, 600]] {
        let id = instance(&carriers, chain);
        assert_close(local(&projection, &id), local(&unplaced, &id));
    }
}

#[test]
fn carriers_that_pose_one_instance_differently_keep_the_stored_placement() {
    let (carriers, components) = fixture(1);
    let unplaced = project(&carriers, &components, &[]);
    let elements = [(159, Kind::Component), (200, Kind::Occurrence)];
    let id = instance(&carriers, &[100, 200]);

    let agreeing = [
        path(900, &elements, pose(EYE, [1.0, 0.0, 0.0])),
        path(901, &elements, pose(EYE, [1.0, 0.0, 0.0])),
    ];
    let projection = project(&carriers, &components, &agreeing);
    assert_close(
        world(&projection, &id),
        millimetres(pose(EYE, [1.0, 0.0, 0.0])),
    );
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseDisagrees
    ));

    let disagreeing = [
        path(900, &elements, pose(EYE, [1.0, 0.0, 0.0])),
        path(901, &elements, pose(EYE, [2.0, 0.0, 0.0])),
    ];
    let projection = project(&carriers, &components, &disagreeing);
    assert_close(local(&projection, &id), local(&unplaced, &id));
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseDisagrees
    ));
    assert!(
        !has(&projection, F3dLossCode::LocalOccurrencePathPose),
        "{:?}",
        codes(&projection)
    );
}

#[test]
fn a_pose_equal_to_the_stored_placement_reports_no_loss() {
    let (carriers, components) = fixture(1);
    let unplaced = project(&carriers, &components, &[]);
    let id = instance(&carriers, &[100, 200]);
    let rows = world(&unplaced, &id);
    let mut centimetres = rows;
    for row in &mut centimetres[..3] {
        row[3] /= 10.0;
    }
    let same = path(
        900,
        &[(159, Kind::Component), (200, Kind::Occurrence)],
        centimetres,
    );
    let projection = project(&carriers, &components, &[same]);
    assert_close(world(&projection, &id), rows);
    assert!(!has(&projection, F3dLossCode::LocalOccurrencePathPose));
}

fn multiply(left: [[f64; 4]; 4], right: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut product = [[0.0; 4]; 4];
    for (row, out) in product.iter_mut().enumerate() {
        for (column, cell) in out.iter_mut().enumerate() {
            *cell = (0..4).map(|k| left[row][k] * right[k][column]).sum();
        }
    }
    product
}

/// A millimetre world matrix as the centimetre pose a carrier stores.
fn centimetres(mut rows: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    for row in &mut rows[..3] {
        row[3] /= 10.0;
    }
    rows
}

/// The pose of a leaf with definition-local pose `local` inside `holder`.
fn pose_in(
    projection: &super::super::LocalComponentProjection,
    carriers: &[DesignComponentOccurrence],
    holder: &[u32],
    local: [[f64; 4]; 4],
) -> [[f64; 4]; 4] {
    centimetres(multiply(
        world(projection, &instance(carriers, holder)),
        millimetres(local),
    ))
}

/// A root-contained instance of the module at the placement of record 100.
fn module_at_first(record: u64, guid_suffix: u32) -> DesignComponentOccurrence {
    let mut module = carrier(
        record,
        &format!("00000000-0000-4000-8000-000000000{guid_suffix:03}"),
        placed(
            1,
            pose(
                [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
                [3.0, 4.0, 0.0],
            ),
        ),
        super::DOCUMENT_ROOT,
    );
    module.component_record_index = 100;
    module
}

fn leaf_local() -> [[f64; 4]; 4] {
    pose(
        [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
        [0.5, 0.25, 2.0],
    )
}

fn bare(carrier: u64, record: u64, rows: [[f64; 4]; 4]) -> DesignComponentPath {
    path(
        carrier,
        &[(159, Kind::Component), (record, Kind::Occurrence)],
        rows,
    )
}

fn message(projection: &super::super::LocalComponentProjection, code: F3dLossCode) -> String {
    projection
        .losses
        .iter()
        .find(|loss| loss.code == code.kind())
        .map(|loss| loss.message.clone())
        .unwrap_or_default()
}

#[test]
fn a_unique_consistent_assignment_places_carriers_with_the_inferred_loss() {
    let (carriers, components) = fixture(2);
    let unplaced = project(&carriers, &components, &[]);
    let first = pose_in(&unplaced, &carriers, &[100], leaf_local());
    let second = pose_in(&unplaced, &carriers, &[400], leaf_local());
    // The carriers are stored in the reverse of the module order.
    let paths = [bare(900, 200, second), bare(901, 200, first)];
    let projection = project(&carriers, &components, &paths);
    assert_close(
        world(&projection, &instance(&carriers, &[100, 200])),
        millimetres(first),
    );
    assert_close(
        world(&projection, &instance(&carriers, &[400, 200])),
        millimetres(second),
    );
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
    let inferred = message(&projection, F3dLossCode::LocalOccurrencePathPoseInferred);
    assert!(
        inferred.starts_with("2 component-path carrier(s)"),
        "{inferred}"
    );
    assert!(
        inferred.contains("2 occurrence(s) in 1 target(s)"),
        "{inferred}"
    );
}

fn symmetric_fixture() -> (
    Vec<DesignComponentOccurrence>,
    BTreeMap<String, StreamComponents>,
) {
    let (mut carriers, components) = fixture(1);
    let mut second_module = carrier(
        400,
        "00000000-0000-4000-8000-000000000004",
        placed(
            1,
            pose(
                [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
                [3.0, 5.0, 0.0],
            ),
        ),
        super::DOCUMENT_ROOT,
    );
    second_module.component_record_index = 100;
    carriers.push(second_module);
    (carriers, components)
}

#[test]
fn two_consistent_assignments_are_refused() {
    let (carriers, components) = symmetric_fixture();
    let unplaced = project(&carriers, &components, &[]);
    let first = pose_in(&unplaced, &carriers, &[100], leaf_local());
    let second = pose_in(&unplaced, &carriers, &[400], leaf_local());
    let mut paths = [bare(900, 200, first), bare(901, 200, second)];
    for (path, discriminator) in paths.iter_mut().zip([7, 2]) {
        path.elements[1].discriminator = discriminator;
    }
    let projection = project(&carriers, &components, &paths);
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
    assert!(!has(&projection, F3dLossCode::LocalOccurrencePathPose));
    assert!(
        message(&projection, F3dLossCode::LocalOccurrencePathPoseUnresolved)
            .starts_with("2 component-path carrier(s)")
    );
    for module in [100, 400] {
        let id = instance(&carriers, &[module, 200]);
        assert_close(local(&projection, &id), local(&unplaced, &id));
    }
    paths[1].elements.push(DesignComponentPathElement {
        record_index: 400,
        kind: Kind::Occurrence,
        discriminator: 0,
    });
    let projection = project(&carriers, &components, &paths);
    for (module, expected) in [(100, first), (400, second)] {
        assert_close(
            world(&projection, &instance(&carriers, &[module, 200])),
            millimetres(expected),
        );
    }
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
}

#[test]
fn owner_qualified_carriers_leave_one_instance_for_a_short_path() {
    for qualified_count in [1_u32, 3] {
        let (mut carriers, components) = fixture(1);
        for ordinal in 0..qualified_count {
            carriers.push(module_at_first(700 + u64::from(ordinal), 900 + ordinal));
        }
        let unplaced = project(&carriers, &components, &[]);
        let rows = pose_in(&unplaced, &carriers, &[100], leaf_local());
        let mut paths = vec![bare(900, 200, rows)];
        for ordinal in 0..qualified_count {
            paths.push(path(
                901 + u64::from(ordinal),
                &[
                    (159, Kind::Component),
                    (200, Kind::Occurrence),
                    (700 + u64::from(ordinal), Kind::Occurrence),
                ],
                rows,
            ));
        }
        for _ in 0..paths.len() {
            paths.rotate_left(1);
            let projection = project(&carriers, &components, &paths);
            for module in std::iter::once(100).chain(700..700 + qualified_count) {
                assert_close(
                    world(&projection, &instance(&carriers, &[module, 200])),
                    millimetres(rows),
                );
            }
            assert!(
                message(&projection, F3dLossCode::LocalOccurrencePathPoseInferred)
                    .starts_with("1 component-path carrier(s)")
            );
            assert!(!has(
                &projection,
                F3dLossCode::LocalOccurrencePathPoseUnresolved
            ));
        }
    }
}

#[test]
fn short_paths_with_every_instance_claimed_keep_the_qualified_poses() {
    let (carriers, components) = fixture(2);
    let rows = pose(EYE, [2.0, 3.0, 4.0]);
    let mut paths = vec![bare(900, 200, rows)];
    for (record, module) in [(901, 100), (902, 400)] {
        paths.push(path(
            record,
            &[
                (159, Kind::Component),
                (200, Kind::Occurrence),
                (module, Kind::Occurrence),
            ],
            rows,
        ));
    }
    let projection = project(&carriers, &components, &paths);
    for module in [100, 400] {
        assert_close(
            world(&projection, &instance(&carriers, &[module, 200])),
            millimetres(rows),
        );
    }
    assert!(
        message(&projection, F3dLossCode::LocalOccurrencePathPoseUnresolved)
            .starts_with("1 component-path carrier(s)")
    );
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
}

#[test]
fn two_short_paths_cannot_share_the_remaining_instance() {
    let (carriers, components) = fixture(2);
    let unplaced = project(&carriers, &components, &[]);
    let rows = pose_in(&unplaced, &carriers, &[100], leaf_local());
    let paths = [
        bare(900, 200, rows),
        bare(901, 200, rows),
        path(
            902,
            &[
                (159, Kind::Component),
                (200, Kind::Occurrence),
                (400, Kind::Occurrence),
            ],
            rows,
        ),
    ];
    let projection = project(&carriers, &components, &paths);
    let id = instance(&carriers, &[100, 200]);
    assert_close(local(&projection, &id), local(&unplaced, &id));
    assert!(
        message(&projection, F3dLossCode::LocalOccurrencePathPoseUnresolved)
            .starts_with("2 component-path carrier(s)")
    );
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
}

#[test]
fn no_consistent_assignment_is_refused() {
    let (carriers, components) = fixture(2);
    let unplaced = project(&carriers, &components, &[]);
    let first = pose_in(&unplaced, &carriers, &[100], leaf_local());
    let mut second = pose_in(&unplaced, &carriers, &[400], leaf_local());
    second[0][3] += 0.5;
    let paths = [bare(900, 200, first), bare(901, 200, second)];
    let projection = project(&carriers, &components, &paths);
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
    assert!(
        message(&projection, F3dLossCode::LocalOccurrencePathPoseUnresolved)
            .starts_with("2 component-path carrier(s)")
    );
    for module in [100, 400] {
        let id = instance(&carriers, &[module, 200]);
        assert_close(local(&projection, &id), local(&unplaced, &id));
    }
}

#[test]
fn an_enumeration_past_the_search_limit_is_refused() {
    let (mut carriers, components) = fixture(1);
    // Ten modules at one placement and ten carriers; the last disagrees, so
    // no full assignment exists but the prefixes number 10!/1.
    for ordinal in 0..9_u32 {
        carriers.push(module_at_first(700 + u64::from(ordinal), 900 + ordinal));
    }
    let unplaced = project(&carriers, &components, &[]);
    let rows = pose_in(&unplaced, &carriers, &[100], leaf_local());
    let mut odd = rows;
    odd[1][3] += 1.0;
    let mut paths = (0..9).map(|n| bare(900 + n, 200, rows)).collect::<Vec<_>>();
    paths.push(bare(950, 200, odd));
    let projection = project(&carriers, &components, &paths);
    assert!(
        message(&projection, F3dLossCode::LocalOccurrencePathPoseUnresolved)
            .starts_with("10 component-path carrier(s)")
    );
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
}

#[test]
fn a_stale_holder_is_corrected_before_its_leaf_carriers_are_matched() {
    let (carriers, components) = fixture(2);
    let sub_pose = pose(EYE, [2.0, 3.0, 4.0]);
    let sub = path(
        900,
        &[
            (SUB_COMPONENT, Kind::Component),
            (SUB_MODULE, Kind::Occurrence),
            (100, Kind::Occurrence),
        ],
        sub_pose,
    );
    let holders = project(&carriers, &components, std::slice::from_ref(&sub));
    let first = pose_in(&holders, &carriers, &[100, 500], leaf_local());
    let second = pose_in(&holders, &carriers, &[400, 500], leaf_local());
    let leaf = |carrier, rows| {
        path(
            carrier,
            &[(159, Kind::Component), (LEAF, Kind::Occurrence)],
            rows,
        )
    };
    let paths = [sub, leaf(901, first), leaf(902, second)];
    let projection = project(&carriers, &components, &paths);
    assert_close(
        world(&projection, &instance(&carriers, &[100, 500, 600])),
        millimetres(first),
    );
    assert_close(
        world(&projection, &instance(&carriers, &[400, 500, 600])),
        millimetres(second),
    );
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
}

fn closing_frame(mut path: DesignComponentPath, owners: &[u64]) -> (DesignComponentPath, usize) {
    let mut frame = Vec::new();
    frame.extend_from_slice(&3_u32.to_le_bytes());
    frame.extend_from_slice(b"900");
    frame.extend_from_slice(&path.carrier_record_index.to_le_bytes());
    frame.extend_from_slice(&0_u32.to_le_bytes());
    frame.push(1);
    frame.extend_from_slice(&u32::try_from(path.elements.len()).unwrap().to_le_bytes());
    let reference = |frame: &mut Vec<u8>, record: u64| {
        frame.push(1);
        frame.extend_from_slice(&record.to_le_bytes());
        frame.extend_from_slice(&[0, 0]);
    };
    for element in &path.elements {
        reference(&mut frame, element.record_index);
        frame.extend_from_slice(&element.discriminator.to_le_bytes());
    }
    frame.push(0);
    if let Some(transform) = path.transform {
        frame.push(0);
        for value in transform.rows().iter().flatten() {
            frame.extend_from_slice(&value.to_le_bytes());
        }
    } else {
        frame.push(1);
    }
    let count_at = frame.len();
    frame.extend_from_slice(&u32::try_from(owners.len()).unwrap().to_le_bytes());
    for owner in owners {
        reference(&mut frame, *owner);
    }
    reference(&mut frame, 276);
    reference(&mut frame, 1);
    assert!(crate::xref::component_path_carrier(&frame, None).is_some());
    path.frame_bytes = frame.into();
    (path, count_at)
}

#[test]
fn closing_paths_select_symmetric_instances_with_distinct_discriminators() {
    let (carriers, components) = symmetric_fixture();
    let unplaced = project(&carriers, &components, &[]);
    let first = pose_in(&unplaced, &carriers, &[100], leaf_local());
    let second = pose_in(&unplaced, &carriers, &[400], leaf_local());
    let mut paths = [bare(900, 200, first), bare(901, 200, second)];
    for (path, discriminator) in paths.iter_mut().zip([7, 2]) {
        path.elements[1].discriminator = discriminator;
    }
    let paths = [
        closing_frame(paths[0].clone(), &[100, 200]).0,
        closing_frame(paths[1].clone(), &[400, 200]).0,
    ];
    let projection = project(&carriers, &components, &paths);
    for (module, expected) in [(100, first), (400, second)] {
        assert_close(
            world(&projection, &instance(&carriers, &[module, 200])),
            millimetres(expected),
        );
    }
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
}

#[test]
fn closing_paths_select_the_outer_instance_of_a_shared_holder() {
    let (carriers, components) = fixture(2);
    let first = pose(EYE, [2.0, 3.0, 4.0]);
    let second = pose(
        [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        [5.0, 6.0, 7.0],
    );
    let make = |record, module, rows| {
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
            &[module, SUB_MODULE, LEAF],
        )
        .0
    };
    let projection = project(
        &carriers,
        &components,
        &[make(900, 100, first), make(901, 400, second)],
    );
    for (module, expected) in [(100, first), (400, second)] {
        assert_close(
            world(&projection, &instance(&carriers, &[module, 500, 600])),
            millimetres(expected),
        );
    }
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
}

#[test]
fn closing_paths_must_agree_with_the_listed_owner() {
    let (carriers, components) = fixture(2);
    let unplaced = project(&carriers, &components, &[]);
    let path = closing_frame(
        path(
            900,
            &[
                (100, Kind::Occurrence),
                (159, Kind::Component),
                (200, Kind::Occurrence),
            ],
            pose(EYE, [2.0, 3.0, 4.0]),
        ),
        &[400, 200],
    )
    .0;
    let projection = project(&carriers, &components, &[path]);
    for module in [100, 400] {
        let id = instance(&carriers, &[module, 200]);
        assert_close(local(&projection, &id), local(&unplaced, &id));
    }
    assert!(
        message(&projection, F3dLossCode::LocalOccurrencePathPoseUnresolved)
            .starts_with("1 component-path carrier(s)")
    );
}

#[test]
fn closing_paths_support_the_identity_placement() {
    let (carriers, components) = fixture(2);
    let unplaced = project(&carriers, &components, &[]);
    let mut path = bare(900, 200, pose(EYE, [0.0, 0.0, 0.0]));
    path.transform = None;
    let projection = project(
        &carriers,
        &components,
        &[closing_frame(path, &[400, 200]).0],
    );
    assert_close(
        world(&projection, &instance(&carriers, &[400, 200])),
        super::super::IDENTITY,
    );
    let first = instance(&carriers, &[100, 200]);
    assert_close(local(&projection, &first), local(&unplaced, &first));
}

#[test]
fn closing_paths_bound_counts_and_require_local_references() {
    let (path, count_at) = closing_frame(bare(900, 200, pose(EYE, [2.0, 3.0, 4.0])), &[100, 200]);
    assert!(super::super::closing_references(&path).is_some());
    let mut excessive = path.clone();
    let mut bytes = excessive.frame_bytes.as_ref().to_vec();
    bytes[count_at..count_at + size_of::<u32>()].copy_from_slice(&u32::MAX.to_le_bytes());
    excessive.frame_bytes = bytes.into();
    assert!(super::super::closing_references(&excessive).is_none());
    let mut foreign = path;
    let mut bytes = foreign.frame_bytes.as_ref().to_vec();
    let flags = count_at + size_of::<u32>() + size_of::<u8>() + size_of::<u64>();
    bytes[flags] = 1;
    foreign.frame_bytes = bytes.into();
    assert!(super::super::closing_references(&foreign).is_none());
}

#[test]
fn closing_paths_read_typed_local_references_of_known_types_only() {
    let (path, count_at) = closing_frame(bare(900, 200, pose(EYE, [2.0, 3.0, 4.0])), &[100, 200]);
    let first_reference = count_at + size_of::<u32>();
    let after_target = first_reference + size_of::<u8>() + size_of::<u64>();
    let retyped = |type_guid: &str| {
        let mut bytes = path.frame_bytes.as_ref().to_vec();
        let mut inline = 36_u32.to_le_bytes().to_vec();
        inline.extend_from_slice(type_guid.as_bytes());
        bytes.splice(after_target..after_target, inline);
        let mut changed = path.clone();
        changed.frame_bytes = bytes.into();
        changed
    };
    let typed = retyped("CE2913AA-CFE0-4F04-9102-24424ED3BCFA");
    for path in [&typed, &path] {
        assert_eq!(super::super::closing_references(path), Some(vec![100, 200]));
    }
    assert!(
        super::super::closing_references(&retyped("2ad641b3-9ea3-4e5f-a4da-926c3faeccae"))
            .is_none()
    );
}

#[test]
fn versioned_joint_relations_preserve_saved_occurrence_poses() {
    use crate::records::feature::assembly::{
        DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
        DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, DesignAssemblyOperandQualifier,
        DesignJointFrameSense,
    };
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    use crate::records::identity::Located;
    let (mut carriers, components) = nested_fixture();
    let mut saved = super::super::IDENTITY;
    saved[0][3] = 0.5;
    carriers[0].current_pose = Some(crate::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: Vec::new().into(),
        transform: Some(saved.try_into().unwrap()),
        superseded: false,
    });
    let operand = |ordinal: u32| {
        let path = DesignAssemblyOperandPath::try_new(
            DesignAssemblyOperandPathLink {
                locator_reference_offset: 100,
                locator_record_index: 40 + ordinal * 3,
                locator_class_tag: "304".to_owned().try_into().unwrap(),
                locator_byte_offset: 200,
                locator_scope_reference_offset: 220,
                wrapper_record_index: 42 + ordinal * 3,
                wrapper_reference_offset: 230,
                wrapper_class_tag: "382".to_owned().try_into().unwrap(),
                wrapper_byte_offset: 500,
                path_reference_offset: 527,
            },
            41 + ordinal * 3,
            "329".to_owned().try_into().unwrap(),
            300,
            vec![Located {
                value: carriers[0].occurrence_guid.clone(),
                offset: 325,
            }],
            Vec::new(),
        )
        .unwrap();
        DesignAssemblyOperandQualifier::OccurrencePath { path }
    };
    let frames = [10, 20].map(|reference_record_index| DesignAssemblyOperandFrame {
        reference_record_index,
        reference_offset: 25,
        transform: crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
        transform_offset: 36,
    });
    for (version, facing, legacy_five) in [
        (1, None, false),
        (3, Some(DesignJointFrameSense::Opposed), false),
        (3, None, false),
        (4, Some(DesignJointFrameSense::Opposed), false),
        (5, Some(DesignJointFrameSense::Opposed), false),
        (5, Some(DesignJointFrameSense::Opposed), true),
    ] {
        let mut scope = DesignParameterScope::empty(
            &format!("{STREAM}:design-parameter-scope#0"),
            if version == 1 {
                DesignFeatureKind::AsBuilt
            } else {
                DesignFeatureKind::Assemble
            },
            30,
        );
        if version == 1 {
            scope
                .try_edit(|draft| {
                    draft.reference_members =
                        crate::records::identity::ReferenceRun::unlocated(vec![10, 20]);
                    draft.layout_fixture_references();
                    draft.layout_fixture_tail();
                })
                .unwrap();
            assert!(!crate::design::assembly::rigid_as_built_scope(&scope));
        }
        let mut frames = frames.clone();
        if legacy_five {
            use crate::layout::assembly_version_five_scope as five;
            scope
                .try_edit(|draft| {
                    let span = cadmpeg_core::decode::u64_from_index(five::LEN);
                    draft.feature_ordinal_offset += span - draft.frame_length;
                    draft.frame_length = span;
                    draft.paired_byte_offset = span;
                })
                .unwrap();
            for (frame, (reference, matrix)) in frames.iter_mut().zip([
                (five::FIRST_REFERENCE, five::FIRST_MATRIX),
                (five::SECOND_REFERENCE, five::SECOND_MATRIX),
            ]) {
                frame.reference_offset = cadmpeg_core::decode::u64_from_index(reference + 1);
                frame.transform_offset = cadmpeg_core::decode::u64_from_index(matrix);
            }
        }
        let alignment = DesignAssemblyAlignment::try_new(
            0.0,
            [0.0; 3],
            Vec::new(),
            Some(DesignAssemblyAlignmentForm::qualified(
                frames,
                [operand(0), operand(1)],
            )),
        )
        .unwrap()
        .with_frame_sense(facing);
        if let DesignScopePayloadMut::Assemble(slot) | DesignScopePayloadMut::AsBuilt(slot) =
            scope.payload_mut()
        {
            *slot = Some(alignment);
        }
        let registration = crate::records::entity_header::SegmentType::try_new(
            "f3d:Design/MetaStream.dat:design-type#0".to_owned(),
            crate::design::test_support::design_type(
                crate::design::decode::scopes::assembly_v3::TYPE_GUID,
                None,
                version,
                "Fusion",
                vec![30],
            ),
        )
        .unwrap();
        let empty = BTreeSet::new();
        let scopes = [scope];
        let projection = super::super::project_local_components_with_types(
            &super::super::LocalComponentSources {
                hidden_bodies: None,
                scopes: &scopes,
                occurrences: &carriers,
                paths: &[],
                components: &components,
                body_bindings: &[],
                bodies: Some(&empty),
                limits: cadmpeg_core::decode::ResourceLimits::default(),
            },
            &[registration],
        )
        .unwrap();
        let parent = instance(&carriers, &[100]);
        let expected = millimetres(saved);
        assert_close(world(&projection, &parent), expected);
    }
}

#[test]
fn a_proven_root_instance_element_selects_the_saved_world_pose() {
    let mut components = super::two_component_stream(Some(276));
    components
        .get_mut(STREAM)
        .unwrap()
        .root_instances
        .insert(900);
    let carriers = [carrier(
        100,
        "00000000-0000-4000-8000-000000000001",
        placed(1, pose(EYE, [9.0, 9.0, 9.0])),
        super::DOCUMENT_ROOT,
    )];
    let saved = pose(EYE, [2.0, 3.0, 4.0]);
    let mut path = path(
        901,
        &[
            (900, Kind::Other),
            (159, Kind::Component),
            (100, Kind::Occurrence),
        ],
        saved,
    );
    path.elements[0].discriminator = 0;
    let projection = project(&carriers, &components, &[path.clone()]);
    assert_close(
        world(&projection, &instance(&carriers, &[100])),
        millimetres(saved),
    );
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
    let direct = self::path(
        903,
        &[(100, Kind::Occurrence), (159, Kind::Component)],
        saved,
    );
    let projection = project(&carriers, &components, &[direct]);
    assert_close(
        world(&projection, &instance(&carriers, &[100])),
        millimetres(saved),
    );
    for discriminator in [0, 1, 2, u32::MAX] {
        for position in 0..path.elements.len() {
            let mut qualified = path.clone();
            qualified.elements[0].discriminator = discriminator;
            qualified.elements.swap(0, position);
            let projection = project(&carriers, &components, &[qualified.clone()]);
            assert_close(
                world(&projection, &instance(&carriers, &[100])),
                millimetres(saved),
            );
            qualified.elements[position].record_index = 902;
            let projection = project(&carriers, &components, &[qualified]);
            assert_close(
                world(&projection, &instance(&carriers, &[100])),
                millimetres(pose(EYE, [9.0, 9.0, 9.0])),
            );
            assert!(has(
                &projection,
                F3dLossCode::LocalOccurrencePathPoseUnresolved
            ));
        }
    }
    let mut unproven = path;
    unproven.elements[0].record_index = 902;
    let projection = project(&carriers, &components, &[unproven]);
    assert_close(
        world(&projection, &instance(&carriers, &[100])),
        millimetres(pose(EYE, [9.0, 9.0, 9.0])),
    );
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseUnresolved
    ));
}

fn object_snapshot(carrier: &mut DesignComponentOccurrence) {
    object_snapshot_with_prefix(carrier, 0);
}

/// An object-prelude carrier whose one-byte ordinal prefix is `prefix`.
fn object_snapshot_with_prefix(carrier: &mut DesignComponentOccurrence, prefix: u8) {
    let mut wire = json::to_value(&*carrier).unwrap();
    wire["attributed"] = cadmpeg_core::json!({
        "attributes": [], "property_names": ["Transform"],
        "persistent_key": "0_100", "ordinal_prefix": prefix, "ordinal_prefix_bytes": 1,
        "path_discriminator": 0, "key_record_index": 0, "key_segment_index": 0
    });
    *carrier = json::from_value(wire).unwrap();
}

#[test]
fn an_object_snapshot_in_a_stream_without_paths_keeps_its_closing_matrix_with_the_assumption() {
    let (original, components) = fixture(1);
    let expected = project(&original, &components, &[]);
    let mut carriers = original.clone();
    snapshot_of_the_module(&mut carriers);
    let projection = project(&carriers, &components, &[]);
    for chain in [
        &[100][..],
        &[100, u32::try_from(SUB_MODULE).unwrap()],
        &[
            100,
            u32::try_from(SUB_MODULE).unwrap(),
            u32::try_from(LEAF).unwrap(),
        ],
    ] {
        let id = instance(&carriers, chain);
        assert_close(world(&projection, &id), world(&expected, &id));
    }
    assert!(!has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrenceObjectPreludeAssumed
    ));
    let code = F3dLossCode::LocalOccurrencePathlessPreludeAssumed;
    assert!(message(&projection, code).starts_with("1 local occurrence(s)"));
}

fn leaf_path() -> DesignComponentPath {
    path(
        902,
        &[
            (159, Kind::Component),
            (100, Kind::Occurrence),
            (SUB_MODULE, Kind::Occurrence),
            (LEAF, Kind::Occurrence),
        ],
        pose(EYE, [0.5, 0.25, 2.0]),
    )
}

fn snapshot_of_the_module(carriers: &mut [DesignComponentOccurrence]) {
    object_snapshot(
        carriers
            .iter_mut()
            .find(|carrier| carrier.record_index == 100)
            .unwrap(),
    );
}

#[test]
fn an_object_snapshot_that_no_path_names_keeps_its_closing_matrix_in_a_stream_whose_paths_resolve()
{
    let (original, components) = fixture(1);
    let paths = [leaf_path()];
    let expected = project(&original, &components, &paths);
    let mut carriers = original.clone();
    snapshot_of_the_module(&mut carriers);
    let projection = project(&carriers, &components, &paths);
    for chain in [&[100][..], &[100, u32::try_from(SUB_MODULE).unwrap()]] {
        let id = instance(&carriers, chain);
        assert_close(world(&projection, &id), world(&expected, &id));
    }
    let leaf = instance(
        &carriers,
        &[
            100,
            u32::try_from(SUB_MODULE).unwrap(),
            u32::try_from(LEAF).unwrap(),
        ],
    );
    assert_close(
        world(&projection, &leaf),
        millimetres(pose(EYE, [0.5, 0.25, 2.0])),
    );
    assert!(!has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrenceObjectPreludeAssumed
    ));
}

#[test]
fn an_object_snapshot_stays_native_when_a_path_of_its_stream_is_not_read_or_not_applied() {
    let (original, mut components) = fixture(1);
    let mut carriers = original.clone();
    snapshot_of_the_module(&mut carriers);
    let module = instance(&carriers, &[100]);
    let unplaced = |projection: &super::super::LocalComponentProjection| {
        projection
            .occurrences
            .iter()
            .all(|occurrence| occurrence.id != module)
            && has(projection, F3dLossCode::LocalOccurrenceUnplaced)
            && !has(projection, F3dLossCode::LocalOccurrenceObjectPreludeAssumed)
    };
    // A path record of the stream that no admitted form reads.
    components.get_mut(STREAM).unwrap().unadmitted_paths = 1;
    assert!(unplaced(&project(&carriers, &components, &[leaf_path()])));
    components.get_mut(STREAM).unwrap().unadmitted_paths = 0;
    // A path that names no expanded occurrence.
    let mut stray = leaf_path();
    stray.elements[0].record_index = 902;
    assert!(unplaced(&project(&carriers, &components, &[stray])));
    // A path record of the stream that no path form keeps.
    components.get_mut(STREAM).unwrap().stored_paths = 1;
    assert!(unplaced(&project(&carriers, &components, &[])));
}

fn module_is_unplaced(
    projection: &super::super::LocalComponentProjection,
    carriers: &[DesignComponentOccurrence],
) -> bool {
    let module = instance(carriers, &[100]);
    projection
        .occurrences
        .iter()
        .all(|occurrence| occurrence.id != module)
        && has(projection, F3dLossCode::LocalOccurrenceUnplaced)
        && !has(projection, F3dLossCode::LocalOccurrenceObjectPreludeAssumed)
}

#[test]
fn an_unposed_ancestor_keeps_its_nested_object_snapshot_native() {
    let (mut carriers, components) = fixture(2);
    for record in [SUB_MODULE, LEAF] {
        object_snapshot(
            carriers
                .iter_mut()
                .find(|carrier| u64::from(carrier.record_index) == record)
                .unwrap(),
        );
    }
    let sub_pose = pose(EYE, [2.0, 0.0, 1.0]);
    let projection = project(
        &carriers,
        &components,
        &[path(
            901,
            &[
                (SUB_COMPONENT, Kind::Component),
                (SUB_MODULE, Kind::Occurrence),
                (100, Kind::Occurrence),
            ],
            sub_pose,
        )],
    );
    let sub = u32::try_from(SUB_MODULE).unwrap();
    let leaf = u32::try_from(LEAF).unwrap();
    assert_close(
        world(&projection, &instance(&carriers, &[100, sub])),
        millimetres(sub_pose),
    );
    let present = |chain: &[u32]| {
        let id = instance(&carriers, chain);
        projection
            .occurrences
            .iter()
            .any(|occurrence| occurrence.id == id)
    };
    // The posed instance keeps its snapshot leaf, placed from its matrix.
    assert!(present(&[100, sub, leaf]));
    // The path names the carrier as its target but not this instance, so the
    // instance and the leaf below it have no proof.
    assert!(!present(&[400, sub]));
    assert!(!present(&[400, sub, leaf]));
    assert!(has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
}

#[test]
fn a_disagreeing_path_leaves_the_stream_without_an_assumption() {
    let (original, components) = fixture(1);
    let mut carriers = original.clone();
    snapshot_of_the_module(&mut carriers);
    let mut other = leaf_path();
    other.id = format!("{STREAM}:design-component-path#903");
    other.carrier_record_index = 903;
    other.transform = Some(ComponentPathTransform::try_from(pose(EYE, [9.0, 9.0, 9.0])).unwrap());
    let projection = project(&carriers, &components, &[leaf_path(), other]);
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseDisagrees
    ));
    assert!(module_is_unplaced(&projection, &carriers));
}

#[test]
fn a_pose_inferred_among_several_instances_gives_no_assumption() {
    let (mut carriers, components) = fixture(2);
    object_snapshot(
        carriers
            .iter_mut()
            .find(|carrier| carrier.record_index == 300)
            .unwrap(),
    );
    let unplaced = project(&carriers, &components, &[]);
    let first = pose_in(&unplaced, &carriers, &[100], leaf_local());
    let second = pose_in(&unplaced, &carriers, &[400], leaf_local());
    let projection = project(
        &carriers,
        &components,
        &[bare(900, 200, second), bare(901, 200, first)],
    );
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseInferred
    ));
    assert!(has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrenceObjectPreludeAssumed
    ));
}

#[test]
fn another_stream_does_not_decide_the_assumption_and_is_not_decided_by_it() {
    let other = "f3d:Other/BulkStream.dat";
    let (original, mut components) = fixture(1);
    let mut carriers = original.clone();
    snapshot_of_the_module(&mut carriers);
    let paths = [leaf_path()];
    // A second stream with a path record that no form reads, and a path that
    // names nothing, leaves this stream's assumption in place.
    components.insert(
        other.to_owned(),
        StreamComponents {
            unadmitted_paths: 1,
            ..StreamComponents::default()
        },
    );
    let mut stray = leaf_path();
    stray.id = format!("{other}:design-component-path#904");
    stray.elements[0].record_index = 902;
    let projection = project(&carriers, &components, &[leaf_path(), stray]);
    assert!(!has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrenceObjectPreludeAssumed
    ));
    // The same stray path in this stream removes the assumption.
    let mut inside = leaf_path();
    inside.id = format!("{STREAM}:design-component-path#905");
    inside.elements[0].record_index = 902;
    assert!(module_is_unplaced(
        &project(&carriers, &components, &[paths[0].clone(), inside]),
        &carriers
    ));
}

#[test]
fn a_current_pose_path_naming_an_unplaced_carrier_removes_the_assumption() {
    let (mut carriers, components) = fixture(2);
    snapshot_of_the_module(&mut carriers);
    // The second root-contained module has no component binding, so it is not
    // placed, and its current-pose path resolves to no expanded occurrence.
    let unbound = carriers
        .iter_mut()
        .find(|carrier| carrier.record_index == 400)
        .unwrap();
    unbound.component_record_index = 999;
    unbound.current_pose = Some(crate::records::xref::XrefCurrentPose {
        carrier_record_index: 903,
        frame_bytes: Vec::new().into(),
        transform: Some(pose(EYE, [1.0, 0.0, 0.0]).try_into().unwrap()),
        superseded: false,
    });
    let unbound_path = path(
        903,
        &[(999, Kind::Component), (400, Kind::Occurrence)],
        pose(EYE, [1.0, 0.0, 0.0]),
    );
    let projection = project(&carriers, &components, &[leaf_path(), unbound_path]);
    assert!(module_is_unplaced(&projection, &carriers));
}

#[test]
fn an_object_snapshot_with_an_explicit_source_frame_uses_its_closing_local_pose() {
    let (original, components) = fixture(1);
    let expected = project(&original, &components, &[]);
    for source_flag in [0, 1] {
        let mut carriers = original.clone();
        let carrier = carriers
            .iter_mut()
            .find(|carrier| carrier.record_index == 100)
            .unwrap();
        object_snapshot(carrier);
        let mut wire = json::to_value(&*carrier).unwrap();
        wire["attributed"]["ordinal_prefix_bytes"] = 2.into();
        wire["attributed"]["guid_marker"] = source_flag.into();
        if source_flag == 0 {
            wire["attributed"]["source_transform"] =
                json::to_value(pose(EYE, [7.0, 8.0, 9.0])).unwrap();
        }
        *carrier = json::from_value(wire).unwrap();
        let projection = project(&carriers, &components, &[]);
        for chain in [
            &[100][..],
            &[100, u32::try_from(SUB_MODULE).unwrap()],
            &[
                100,
                u32::try_from(SUB_MODULE).unwrap(),
                u32::try_from(LEAF).unwrap(),
            ],
        ] {
            let id = instance(&carriers, chain);
            assert_close(world(&projection, &id), world(&expected, &id));
        }
        assert!(!has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
        assert!(has(
            &projection,
            F3dLossCode::LocalOccurrenceMarkedPreludeAssumed
        ));
    }
}

#[test]
fn an_object_snapshot_with_a_resolved_world_path_uses_the_path_pose() {
    let (mut carriers, components) = fixture(1);
    object_snapshot(
        carriers
            .iter_mut()
            .find(|carrier| carrier.record_index == 100)
            .unwrap(),
    );
    let saved = pose(EYE, [2.0, 3.0, 5.0]);
    carriers
        .iter_mut()
        .find(|carrier| carrier.record_index == 100)
        .unwrap()
        .current_pose = Some(crate::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: Vec::new().into(),
        transform: Some(saved.try_into().unwrap()),
        superseded: false,
    });
    let projection = project(&carriers, &components, &[]);
    assert_close(
        world(&projection, &instance(&carriers, &[100])),
        millimetres(saved),
    );
}

#[test]
fn a_nested_object_snapshot_uses_an_independent_world_path() {
    let (mut carriers, components) = fixture(1);
    object_snapshot(
        carriers
            .iter_mut()
            .find(|carrier| carrier.record_index == 300)
            .unwrap(),
    );
    let saved = pose(EYE, [2.0, 3.0, 5.0]);
    let projection = project(
        &carriers,
        &components,
        &[path(
            900,
            &[(159, Kind::Component), (300, Kind::Occurrence)],
            saved,
        )],
    );
    assert_close(
        world(&projection, &instance(&carriers, &[100, 300])),
        millimetres(saved),
    );
}

#[test]
fn a_world_path_proves_one_expanded_object_snapshot() {
    let (mut carriers, components) = fixture(2);
    object_snapshot(
        carriers
            .iter_mut()
            .find(|carrier| carrier.record_index == 300)
            .unwrap(),
    );
    let saved = pose(EYE, [2.0, 3.0, 5.0]);
    let projection = project(
        &carriers,
        &components,
        &[path(
            900,
            &[
                (159, Kind::Component),
                (300, Kind::Occurrence),
                (100, Kind::Occurrence),
            ],
            saved,
        )],
    );
    assert_close(
        world(&projection, &instance(&carriers, &[100, 300])),
        millimetres(saved),
    );
    let unresolved = instance(&carriers, &[400, 300]);
    assert!(projection
        .occurrences
        .iter()
        .all(|occurrence| occurrence.id != unresolved));
}

fn project_with_scopes(
    carriers: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
    paths: &[DesignComponentPath],
    scopes: &[crate::records::feature::scope::DesignParameterScope],
) -> super::super::LocalComponentProjection {
    let empty = BTreeSet::new();
    super::super::project_local_components(&super::super::LocalComponentSources {
        hidden_bodies: None,
        scopes,
        occurrences: carriers,
        paths,
        components,
        body_bindings: &[],
        bodies: Some(&empty),
        limits: cadmpeg_core::decode::ResourceLimits::default(),
    })
    .unwrap()
}

/// A `Qualified`-form assembly alignment without a frame sense whose two
/// operand occurrence paths name `occurrence_guid`.
fn qualifier_scope(occurrence_guid: &str) -> crate::records::feature::scope::DesignParameterScope {
    use crate::records::feature::assembly::{
        DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
        DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, DesignAssemblyOperandQualifier,
    };
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayload,
    };
    use crate::records::identity::Located;
    let frames = [10, 20].map(|index| DesignAssemblyOperandFrame {
        reference_record_index: index,
        reference_offset: 0,
        transform: EYE_4.try_into().unwrap(),
        transform_offset: 0,
    });
    let qualifiers = [11_u32, 21].map(|index| {
        let link = DesignAssemblyOperandPathLink {
            locator_reference_offset: 0,
            locator_record_index: index - 1,
            locator_class_tag: "337".to_owned().try_into().unwrap(),
            locator_byte_offset: 0,
            locator_scope_reference_offset: 0,
            wrapper_record_index: index + 1,
            wrapper_reference_offset: 0,
            wrapper_class_tag: "341".to_owned().try_into().unwrap(),
            wrapper_byte_offset: 0,
            path_reference_offset: 0,
        };
        let occurrence = Located {
            value: guid(occurrence_guid).into(),
            offset: 200,
        };
        let identity = (0..4)
            .map(|ordinal| Located {
                value: guid("22222222-2222-2222-2222-22222222222b"),
                offset: 300 + ordinal,
            })
            .collect();
        let path = DesignAssemblyOperandPath::try_new(
            link,
            index,
            "386".to_owned().try_into().unwrap(),
            100,
            vec![occurrence],
            identity,
        )
        .unwrap();
        DesignAssemblyOperandQualifier::OccurrencePath { path }
    });
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#3"),
        DesignFeatureKind::Assemble,
        3,
    );
    scope
        .try_edit(|draft| {
            draft.payload = DesignScopePayload::Assemble(Some(
                DesignAssemblyAlignment::try_new(
                    0.0,
                    [0.0; 3],
                    Vec::new(),
                    Some(DesignAssemblyAlignmentForm::qualified(frames, qualifiers)),
                )
                .unwrap(),
            ));
        })
        .unwrap();
    scope
}

const EYE_4: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Guid of the module carrier, record 100.
const MODULE_GUID: &str = "00000000-0000-4000-8000-000000000001";

#[test]
fn a_carrier_placed_by_an_operand_qualifier_still_reports_the_object_prelude_assumption() {
    let (mut carriers, components) = fixture(1);
    snapshot_of_the_module(&mut carriers);
    let paths = [leaf_path()];
    let baseline = project(&carriers, &components, &paths);
    let projection = project_with_scopes(
        &carriers,
        &components,
        &paths,
        &[qualifier_scope(MODULE_GUID)],
    );
    let module = instance(&carriers, &[100]);
    assert_close(world(&projection, &module), world(&baseline, &module));
    let code = F3dLossCode::LocalOccurrenceObjectPreludeAssumed;
    assert!(has(&baseline, code));
    assert!(message(&baseline, code).starts_with("1 local occurrence(s)"));
    assert_eq!(message(&projection, code), message(&baseline, code));
}

#[test]
fn a_marked_carrier_placed_by_an_operand_qualifier_still_reports_the_marked_prelude_assumption() {
    let (mut carriers, components) = fixture(1);
    snapshot_of_the_module(&mut carriers);
    let carrier = carriers
        .iter_mut()
        .find(|carrier| carrier.record_index == 100)
        .unwrap();
    let mut wire = cadmpeg_core::serde_erase::to_json_value(&*carrier).unwrap();
    wire["attributed"]["ordinal_prefix_bytes"] = 2.into();
    wire["attributed"]["guid_marker"] = 1.into();
    *carrier = cadmpeg_core::serde_erase::from_json_value(&wire).unwrap();
    let paths = [leaf_path()];
    let baseline = project(&carriers, &components, &paths);
    let projection = project_with_scopes(
        &carriers,
        &components,
        &paths,
        &[qualifier_scope(MODULE_GUID)],
    );
    let code = F3dLossCode::LocalOccurrenceMarkedPreludeAssumed;
    assert!(has(&baseline, code));
    assert!(message(&baseline, code).starts_with("1 local occurrence(s)"));
    assert_eq!(message(&projection, code), message(&baseline, code));
}

fn module_with_prefix_one(carriers: &mut [DesignComponentOccurrence]) {
    object_snapshot_with_prefix(
        carriers
            .iter_mut()
            .find(|carrier| carrier.record_index == 100)
            .unwrap(),
        1,
    );
}

#[test]
fn a_prefix_one_object_snapshot_named_by_a_path_takes_its_world_pose() {
    let (mut carriers, components) = fixture(1);
    object_snapshot_with_prefix(
        carriers
            .iter_mut()
            .find(|carrier| u64::from(carrier.record_index) == SUB_MODULE)
            .unwrap(),
        1,
    );
    let sub_pose = pose(EYE, [2.0, 0.0, 1.0]);
    let projection = project(
        &carriers,
        &components,
        &[path(
            901,
            &[
                (SUB_COMPONENT, Kind::Component),
                (SUB_MODULE, Kind::Occurrence),
                (100, Kind::Occurrence),
            ],
            sub_pose,
        )],
    );
    let sub = u32::try_from(SUB_MODULE).unwrap();
    assert_close(
        world(&projection, &instance(&carriers, &[100, sub])),
        millimetres(sub_pose),
    );
    assert!(!has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrenceOrdinalPrefixOneAssumed
    ));
}

#[test]
fn a_prefix_one_object_snapshot_that_no_path_names_keeps_its_closing_matrix_in_a_resolved_stream() {
    let (original, components) = fixture(1);
    let paths = [leaf_path()];
    let expected = project(&original, &components, &paths);
    let mut carriers = original.clone();
    module_with_prefix_one(&mut carriers);
    let projection = project(&carriers, &components, &paths);
    let module = instance(&carriers, &[100]);
    assert_close(world(&projection, &module), world(&expected, &module));
    assert!(!has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrenceObjectPreludeAssumed
    ));
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrenceOrdinalPrefixOneAssumed
    ));
}

#[test]
fn a_prefix_one_object_snapshot_without_proof_stays_native_with_its_subtree() {
    let (mut carriers, mut components) = fixture(1);
    module_with_prefix_one(&mut carriers);
    // A path record of the stream that no path form keeps.
    components.get_mut(STREAM).unwrap().stored_paths = 1;
    let projection = project(&carriers, &components, &[]);
    assert!(module_is_unplaced(&projection, &carriers));
    let leaf = instance(
        &carriers,
        &[
            100,
            u32::try_from(SUB_MODULE).unwrap(),
            u32::try_from(LEAF).unwrap(),
        ],
    );
    assert!(projection
        .occurrences
        .iter()
        .all(|occurrence| occurrence.id != leaf));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrenceOrdinalPrefixOneAssumed
    ));
}

#[test]
fn a_prefix_one_object_snapshot_in_a_stream_without_paths_keeps_its_closing_matrix() {
    let (original, components) = fixture(1);
    let expected = project(&original, &components, &[]);
    let mut carriers = original.clone();
    module_with_prefix_one(&mut carriers);
    let projection = project(&carriers, &components, &[]);
    let module = instance(&carriers, &[100]);
    assert_close(world(&projection, &module), world(&expected, &module));
    assert!(!has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathlessPreludeAssumed
    ));
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrenceOrdinalPrefixOneAssumed
    ));
}

#[test]
fn a_zero_prefix_object_snapshot_reports_no_prefix_assumption() {
    let (mut carriers, components) = fixture(1);
    snapshot_of_the_module(&mut carriers);
    let projection = project(&carriers, &components, &[leaf_path()]);
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrenceObjectPreludeAssumed
    ));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrenceOrdinalPrefixOneAssumed
    ));
}
