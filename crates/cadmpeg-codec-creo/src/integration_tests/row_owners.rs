// SPDX-License-Identifier: Apache-2.0

use crate::surface::owners::SurfaceOwner;
use crate::test_support::build_prt;

fn file(stated_count: bool) -> Vec<u8> {
    let mut geomlists = b"\xe0\x01frst_geom_ptr\0\x0a\xe0\x01first_quilt_ptr\0\x46".to_vec();
    if stated_count {
        geomlists.extend_from_slice(b"\xe0\x01n_bodies\0\x02");
    }
    let geometry = b"\xe0\x00srf_array\0\xf8\x03\
\xe3\x0a\x22\x04\x01\x00\x00\xe3\x02\xe1\
\xe3\x14\x22\x05\x01\x00\x00\xe3\x02\xe1\
\xe3\x1e\x22\x05\x01\x06\x00\xe3\x02\xe1\
\xe0\x00qlt_array\0\xf3\xf8\x01\xf7\x33\xfb\xe3\
\xe0\x01quilt_id\0\x46\xe0\x01data_type\0\x39\
\xe0\x01feat_id\0\x05\xe0\x01first_geom_ptr\0\x14\
\xe0\x01used_by_feat_id\0\xf6\xe0\x01next_quilt_ptr\0\x00"
        .to_vec();
    build_prt(
        "test",
        &[("Geomlists", geomlists), ("ND:0:VisibGeom:0", geometry)],
    )
}

#[test]
fn scanning_infers_single_root_owners_without_charging_transfer_assumptions() {
    let scan = crate::container::scan_bytes_ok(file(false));
    assert_eq!(scan.framing.solid_geometry_root, Some(10));
    assert_eq!(scan.framing.declared_body_count, None);
    assert_eq!(
        scan.surfaces
            .row_owners
            .iter()
            .map(|row| (row.surface_id, row.owner))
            .collect::<Vec<_>>(),
        [
            (10, SurfaceOwner::Body(10)),
            (20, SurfaceOwner::Quilt(70)),
            (30, SurfaceOwner::Unowned)
        ]
    );
    assert_eq!(scan.surfaces.quilt_geometry_ids, [20].into());
    assert!(!scan
        .framing
        .local_work_cap_losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::TopologyRowOwnersInferred.kind()));
    let stated = crate::container::scan_bytes_ok(file(true));
    assert_eq!(stated.framing.declared_body_count, Some(2));
    assert_eq!(stated.framing.solid_geometry_root, None);
    assert!(stated.surfaces.row_owners.is_empty());
}

#[test]
fn stated_positional_owners_take_precedence_over_the_assumptions() {
    let geomlists = b"\xe0\x01frst_geom_ptr\0\x0a\xe0\x01first_quilt_ptr\0\x46".to_vec();
    let geometry = b"\xe0\x00srf_array\0\xf8\x02\
\xe3\x0a\x22\x04\x01\x00\x00\xe3\x02\xe1\x63\x62\
\xe3\x14\x22\x05\x01\x00\x00\xe3\x02\xe1\xf6\xf6\
\xe0\x00qlt_array\0\xf3\xf8\x01\xf7\x33\xfb\xe3\
\xe0\x01quilt_id\0\x46\xe0\x01data_type\0\x39\
\xe0\x01feat_id\0\x05\xe0\x01first_geom_ptr\0\x14\
\xe0\x01used_by_feat_id\0\xf6\xe0\x01next_quilt_ptr\0\x00"
        .to_vec();
    let scan = crate::container::scan_bytes_ok(build_prt(
        "test",
        &[("Geomlists", geomlists), ("ND:0:VisibGeom:0", geometry)],
    ));
    assert_eq!(scan.framing.solid_geometry_root, None);
    assert_eq!(
        scan.surfaces
            .row_owners
            .iter()
            .map(|row| (row.surface_id, row.owner))
            .collect::<Vec<_>>(),
        [(10, SurfaceOwner::Body(99)), (20, SurfaceOwner::Unowned)]
    );
}

#[test]
fn a_quilt_list_reads_its_active_datum_links_from_the_file() {
    let geomlists = b"\xe0\x01frst_geom_ptr\0\x0a\xe0\x01first_quilt_ptr\0\x46".to_vec();
    let geometry = b"\xe0\x00srf_array\0\xf8\x03\
\xe3\x0a\x22\x04\x01\x00\x00\xe3\x02\xe1\
\xe3\x14\x22\x05\x01\x00\x6f\xe3\x02\xe1\
\xe3\x6d\x22\x05\x01\x00\x00\xe3\x02\xe1\
\xe0\x00qlt_array\0\xf3\xf8\x01\xf7\x33\xfb\xe3\
\xe0\x01quilt_id\0\x46\xe0\x01data_type\0\x39\
\xe0\x01feat_id\0\x05\xe0\x01first_geom_ptr\0\x14\
\xe0\x01used_by_feat_id\0\xf6\xe0\x01next_quilt_ptr\0\x00"
        .to_vec();
    let datums = b"\xe0\x00srf_array\0\xf8\x01\xe3\x6f\x22\x05\x01\x01\x6d\xe3\x02\xe1".to_vec();
    let scan = crate::container::scan_bytes_ok(build_prt(
        "test",
        &[
            ("Geomlists", geomlists),
            ("ActDatums", datums),
            ("ND:0:VisibGeom:0", geometry),
        ],
    ));
    assert_eq!(scan.surfaces.quilt_geometry_ids, [20, 109].into());
    assert_eq!(
        scan.surfaces
            .row_owners
            .iter()
            .map(|row| (row.surface_id, row.owner))
            .collect::<Vec<_>>(),
        [
            (10, SurfaceOwner::Body(10)),
            (20, SurfaceOwner::Quilt(70)),
            (109, SurfaceOwner::Quilt(70)),
        ]
    );
}
