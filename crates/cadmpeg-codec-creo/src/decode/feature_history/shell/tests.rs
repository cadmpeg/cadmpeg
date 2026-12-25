// SPDX-License-Identifier: Apache-2.0

use super::{removed_faces, wall_side};
use crate::decode::operation::Faces;
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::test_support::cylinder_geometry;
use crate::test_support::feature_entity_table;
use crate::test_support::model_surface;
use crate::test_support::plane_geometry;
use crate::test_support::{build_prt, push_generated_plane_row};
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::PositiveLength;

struct Fixture {
    scan: crate::container::ContainerScan<'static>,
    ir: CadIr,
    carriers: SourceUnitCarriers,
}

fn surface(id: u8, z: f64, chart_sign: f64) -> cadmpeg_ir::geometry::Surface {
    model_surface(
        u32::from(id),
        plane_geometry(
            [0.0, 0.0, z],
            [0.0, 0.0, chart_sign],
            [chart_sign, 0.0, 0.0],
        ),
    )
}

fn scan(offset: f64) -> Fixture {
    scan_with_pairs(&[(11, 12, offset)])
}

fn scan_with_pairs(pairs: &[(u8, u8, f64)]) -> Fixture {
    scan_with_geometry(pairs, false)
}

fn scan_with_geometry(pairs: &[(u8, u8, f64)], unplaced_source: bool) -> Fixture {
    scan_with_chart(pairs, unplaced_source, 1.0)
}

fn scan_with_chart(pairs: &[(u8, u8, f64)], unplaced_source: bool, chart_sign: f64) -> Fixture {
    let mut ir = CadIr::empty();
    let mut carriers = SourceUnitCarriers::default();
    let mut visible = b"srf_array\0\xf8".to_vec();
    visible.push(u8::try_from(pairs.len() * 2).expect("fixture count"));
    for &(source, output, offset) in pairs {
        for (id, reversed, z) in [(source, false, 0.0), (output, true, offset)] {
            let undefined = unplaced_source && id == source;
            push_generated_plane_row(
                &mut visible,
                id,
                reversed,
                if undefined {
                    [0.0; 3]
                } else {
                    [chart_sign, 0.0, 0.0]
                },
                if undefined { [0.0; 3] } else { [0.0, 1.0, 0.0] },
                [0.0, 0.0, z],
            );
            if !undefined {
                let plane = surface(id, z, chart_sign);
                carriers.record_surface(&plane);
                ir.geometry.surfaces.push(plane);
            }
        }
    }
    let mut scan =
        crate::container::scan_bytes_ok(build_prt("shell-test", &[("VisibGeom", visible)]));
    for row in &mut scan.surfaces.rows {
        row.feature_id = if pairs
            .iter()
            .any(|(source, _, _)| u32::from(*source) == row.id)
        {
            3
        } else {
            17
        };
    }
    scan.features.entity_tables.push(
        feature_entity_table(
            17,
            80,
            pairs
                .iter()
                .map(|&(source, output, _)| entry(source, output))
                .collect(),
        )
        .with_surface_ids(pairs.iter().map(|(_, output, _)| u32::from(*output))),
    );
    Fixture { scan, ir, carriers }
}

fn entry(source: u8, output: u8) -> crate::feature::entity::FeatureEntityTableEntry {
    crate::feature::entity::FeatureEntityTableEntry {
        payload: crate::feature::entity::entry_payload(210, None, Some(u32::from(source)), Some(0)),
        entity_id: u32::from(output),
        prefixed: true,
        offset: 0,
        end_offset: 0,
    }
}

fn read(fixture: &Fixture, length: Option<f64>) -> Option<WallSide> {
    wall_side(
        &fixture.scan,
        17,
        &fixture.ir,
        &fixture.carriers,
        length.and_then(PositiveLength::new),
    )
}

#[test]
fn linked_planar_wall_offsets_establish_inside_and_outside() {
    assert_eq!(read(&scan(-2.0), Some(2.0)), Some(WallSide::Inside));
    assert_eq!(read(&scan(2.0), Some(2.0)), Some(WallSide::Outside));
    assert_eq!(read(&scan(2.0), Some(4.0)), None);
    assert_eq!(read(&scan(2.0), None), None);
    assert_eq!(read(&scan(0.0), Some(2.0)), None);
    let unplaced = scan_with_geometry(&[(11, 12, 2.0)], true);
    assert_eq!(read(&unplaced, Some(2.0)), None);
}

#[test]
fn every_linked_wall_offset_must_agree_in_magnitude_and_direction() {
    let equal = scan_with_pairs(&[(11, 12, 2.0), (13, 14, 2.0)]);
    assert_eq!(read(&equal, Some(2.0)), Some(WallSide::Outside));
    let mixed = scan_with_pairs(&[(11, 12, 2.0), (13, 14, -2.0)]);
    assert_eq!(read(&mixed, Some(2.0)), None);
    let unequal = scan_with_pairs(&[(11, 12, 2.0), (13, 14, 4.0)]);
    assert_eq!(read(&unequal, Some(2.0)), None);
}

#[test]
fn plane_walls_give_the_side_beside_curved_and_unplaced_walls() {
    let curved = |id: u8| {
        let geometry = cylinder_geometry([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], f64::from(id));
        model_surface(u32::from(id), geometry)
    };
    let mut fixture = scan_with_pairs(&[(11, 12, 2.0), (13, 14, 2.0), (15, 16, 2.0)]);
    for id in [13, 14] {
        fixture.carriers.record_surface(&curved(id));
        *surface_mut(&mut fixture, id) = curved(id);
    }
    let unplaced = curved(16).id;
    fixture.carriers.remove_surface(&unplaced);
    fixture
        .ir
        .geometry
        .surfaces
        .retain(|surface| surface.id != unplaced);
    assert_eq!(read(&fixture, Some(2.0)), Some(WallSide::Outside));
    *surface_mut(&mut fixture, 12) = curved(12);
    fixture.carriers.record_surface(&curved(12));
    assert_eq!(read(&fixture, Some(2.0)), None);
}

fn surface_mut(fixture: &mut Fixture, id: u8) -> &mut cadmpeg_ir::geometry::Surface {
    let target = surface(id, 0.0, 1.0).id;
    fixture
        .ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == target)
        .expect("fixture surface")
}

#[test]
fn wall_direction_requires_unique_owned_complete_plane_links() {
    let mut missing_link = scan(2.0);
    missing_link.scan.features.entity_tables[0].entries[0].payload =
        crate::feature::entity::entry_payload(210, None, None, None);
    assert_eq!(read(&missing_link, Some(2.0)), None);
    let mut repeated = scan(2.0);
    repeated.scan.features.entity_tables[0]
        .entries
        .push(entry(11, 12));
    assert_eq!(read(&repeated, Some(2.0)), None);
    for missing in [11, 12] {
        let mut scan = scan(2.0);
        scan.scan.surfaces.rows.retain(|row| row.id != missing);
        assert_eq!(read(&scan, Some(2.0)), None);
    }
    for (id, owner) in [(11, 17), (12, 3)] {
        let mut scan = scan(2.0);
        for row in scan
            .scan
            .surfaces
            .rows
            .iter_mut()
            .filter(|row| row.id == id)
        {
            row.feature_id = owner;
        }
        assert_eq!(read(&scan, Some(2.0)), None);
    }
    let mut no_links = scan(2.0);
    no_links.scan.features.entity_tables.clear();
    assert_eq!(read(&no_links, Some(2.0)), None);
}

#[test]
fn repeated_wall_targets_and_equal_face_senses_leave_direction_unread() {
    let mut repeated = scan_with_pairs(&[(11, 12, 2.0), (13, 14, 2.0)]);
    repeated.scan.features.entity_tables[0].entries[1].entity_id = 12;
    assert_eq!(read(&repeated, Some(2.0)), None);
    let mut equal_senses = scan(2.0);
    for row in &mut equal_senses.scan.surfaces.rows {
        row.reversed = false;
    }
    assert_eq!(read(&equal_senses, Some(2.0)), None);
}

#[test]
fn wall_direction_uses_stored_units_before_feature_admission() {
    let mut fixture = scan_with_geometry(&[(11, 12, 2.0)], true);
    fixture.ir = CadIr::empty();
    fixture.carriers = SourceUnitCarriers::new(cadmpeg_ir::scalar::PositiveReal::new(25.4));
    for (id, z) in [(11, 0.0), (12, 2.0)] {
        fixture.carriers.record_surface(&surface(id, z, 1.0));
        fixture
            .ir
            .geometry
            .surfaces
            .push(surface(id, z * 25.4, 1.0));
    }
    assert_eq!(read(&fixture, Some(2.0)), Some(WallSide::Outside));
}

#[test]
fn wall_direction_uses_oriented_carriers_instead_of_unsigned_plane_normals() {
    let fixture = scan_with_chart(&[(11, 12, 2.0)], false, -1.0);
    assert_eq!(read(&fixture, Some(2.0)), Some(WallSide::Inside));
}

fn plain_entry(entity_id: u32) -> crate::feature::entity::FeatureEntityTableEntry {
    crate::feature::entity::dummy_table_entry(entity_id)
}

fn face_reference(entity_id: u32, source: u32) -> crate::feature::entity::FeatureEntityTableEntry {
    crate::feature::entity::FeatureEntityTableEntry {
        payload: crate::feature::entity::entry_payload(214, None, Some(source), Some(0)),
        ..plain_entry(entity_id)
    }
}

/// Feature 3 makes surfaces 11, 13 and 15. Shell 17 offsets 11 and 13 and
/// references 15 from entity 30.
fn removed_face_scan() -> Fixture {
    let mut fixture = scan_with_pairs(&[(11, 12, 2.0), (13, 14, 2.0), (15, 16, 2.0)]);
    let shell = &mut fixture.scan.features.entity_tables[0];
    shell.entries.truncate(2);
    shell.entries.push(face_reference(30, 15));
    fixture.scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
            3,
            29,
            vec![plain_entry(11), plain_entry(13), plain_entry(15)],
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids([11, 13, 15]),
    );
    fixture
}

fn removed(fixture: &Fixture) -> Faces {
    removed_faces(&fixture.scan, 17).expect("removed faces").0
}

fn generated_face(surface_id: u32) -> Faces {
    Faces::generated(
        vec![(
            cadmpeg_ir::design::ids::FeatureId::mint("creo:model:feature#3")
                .expect("feature identity"),
            surface_id,
        )],
        format!("creo:allfeatur:shell_face_reference#17:{surface_id}"),
    )
}

#[test]
fn referenced_face_without_an_offset_is_the_removed_face() {
    assert_eq!(removed(&removed_face_scan()), generated_face(15));
}

#[test]
fn affected_geometry_roster_takes_precedence_over_the_face_reference() {
    let mut fixture = removed_face_scan();
    fixture
        .scan
        .features
        .affected_ids
        .push(crate::feature::rows::FeatureAffectedIds {
            feature_id: 17,
            kind: crate::feature::rows::AffectedIdKind::Geometry,
            ids: vec![13],
            offset: 0,
        });
    assert!(matches!(
        removed_faces(&fixture.scan, 17).expect("removed faces"),
        (Faces::Generated { entities, .. }, false)
            if entities.iter().map(|(_, id)| *id).eq([13])
    ));
}

#[test]
fn absent_or_repeated_face_references_leave_the_removed_face_unread() {
    let mut absent = removed_face_scan();
    absent.scan.features.entity_tables[0].entries.truncate(2);
    assert_eq!(removed(&absent), Faces::Unread);
    let mut repeated = removed_face_scan();
    repeated.scan.features.entity_tables[0]
        .entries
        .push(face_reference(31, 15));
    assert_eq!(removed(&repeated), Faces::Unread);
}

#[test]
fn a_second_face_without_an_offset_leaves_the_removed_face_unread() {
    let mut fixture = removed_face_scan();
    fixture.scan.features.entity_tables[0].entries.remove(1);
    assert_eq!(removed(&fixture), Faces::Unread);
}

#[test]
fn an_offset_or_unowned_referenced_face_leaves_the_removed_face_unread() {
    let mut offset = removed_face_scan();
    offset.scan.features.entity_tables[0].entries[2] = face_reference(30, 13);
    assert_eq!(removed(&offset), Faces::Unread);
    let mut not_in_results = removed_face_scan();
    not_in_results.scan.features.entity_tables[1]
        .entries
        .truncate(2);
    assert_eq!(removed(&not_in_results), Faces::Unread);
    let mut missing_row = removed_face_scan();
    missing_row.scan.surfaces.rows.retain(|row| row.id != 15);
    assert_eq!(removed(&missing_row), Faces::Unread);
    let mut unresolved_link = removed_face_scan();
    unresolved_link.scan.features.entity_tables[0].entries[0] = entry(40, 12);
    assert_eq!(removed(&unresolved_link), Faces::Unread);
}

#[test]
fn a_face_reference_without_any_offset_link_leaves_the_removed_face_unread() {
    let mut fixture = removed_face_scan();
    fixture.scan.features.entity_tables[0].entries.drain(..2);
    fixture.scan.features.entity_tables[1] = crate::feature::entity::FeatureEntityTable::new(
        3,
        29,
        vec![plain_entry(15)],
        &std::collections::BTreeSet::new(),
        0,
    )
    .with_surface_ids([15]);
    assert_eq!(removed(&fixture), Faces::Unread);
}

#[test]
fn an_unlinked_face_of_a_second_producer_leaves_the_removed_face_unread() {
    let mut fixture = removed_face_scan();
    // Feature 4 makes surfaces 13 and 16. The shell offsets 13 only.
    for row in &mut fixture.scan.surfaces.rows {
        if row.id == 13 || row.id == 16 {
            row.feature_id = 4;
        }
    }
    for (feature_id, ids) in [(3, vec![11, 15]), (4, vec![13, 16])] {
        fixture
            .scan
            .features
            .entity_tables
            .retain(|table| table.feature_id != feature_id);
        fixture.scan.features.entity_tables.push(
            crate::feature::entity::FeatureEntityTable::new(
                feature_id,
                29,
                ids.iter().copied().map(plain_entry).collect(),
                &std::collections::BTreeSet::new(),
                0,
            )
            .with_surface_ids(ids),
        );
    }
    assert_eq!(removed(&fixture), Faces::Unread);
}

#[test]
fn a_shell_operation_states_the_referenced_removed_face() {
    let fixture = removed_face_scan();
    let operation = crate::decode::with_service_context(|ctx| {
        crate::decode::feature_history::draft::schema_operation(
            ctx,
            &fixture.scan,
            &fixture.ir,
            &fixture.carriers,
            17,
            Some(crate::feature::schema::SchemaClass::Shell),
            "Shell",
        )
    })
    .expect("shell operation");
    assert!(matches!(
        operation,
        crate::decode::operation::Operation::Shell { removed, removed_from_reference: true, .. }
            if removed == generated_face(15)
    ));
}
