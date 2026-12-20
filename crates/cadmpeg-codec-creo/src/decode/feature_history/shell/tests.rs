// SPDX-License-Identifier: Apache-2.0

use super::wall_side;
use crate::decode::source_carriers::SourceUnitCarriers;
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
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::{Point3, Vector3};
    Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("surface identity"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, z),
                Vector3::new(0.0, 0.0, chart_sign),
                Vector3::new(chart_sign, 0.0, 0.0),
            )
            .expect("plane"),
        )),
        source_object: None,
    }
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
        crate::feature::entity::FeatureEntityTable::new(
            17,
            80,
            pairs
                .iter()
                .map(|&(source, output, _)| entry(source, output))
                .collect(),
            &std::collections::BTreeSet::new(),
            0,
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
