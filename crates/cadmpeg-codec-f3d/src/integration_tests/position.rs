use crate::test_support::design_facts::{operation, rows, wire};
use crate::test_support::{lp_ascii, push_reference_u64};
use cadmpeg_ir::transform::Transform;
use std::io::{Cursor, Read, Write};

#[test]
fn localized_position_decodes_dispatches_projects_and_binds_after_products() {
    const PLACEMENT: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";
    const POSITION: &str = "8EE00B00-76BB-49AB-8C25-E837FEC5BDA5";
    const LOCATOR: &str = "2E3AC990-483D-4A55-8662-C064B976A957";
    const PATH: &str = "96CBEA21-17E0-4BCB-BA77-04EA87B47934";
    const TIMELINE: &str = "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B";
    const TIMELINE_BASE: &str = "98542EB9-A4F2-4137-A808-DBB5B3CD6159";
    const OTHER: &str = "00000000-0000-4000-8000-000000000002";
    let matrix = [
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 1.0, 0.0, -3.0],
        [0.0, 0.0, 1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let (mut bulk, _, mut types) = crate::test_support::position::fixture(&[Some(matrix), None]);
    let locator_at = bulk.len();
    crate::test_support::position::append_locator_path(
        &mut bulk,
        &mut types,
        500,
        &["66666666-7777-8888-9999-aaaaaaaaaaaa"],
        &[],
    );
    let placement_at = bulk.len();
    let role = crate::test_support::assembly_fixture::XREF_ROLE;
    let mut placement =
        crate::test_support::legacy_attributed_external_placement(role, false, None);
    placement[4..7].copy_from_slice(b"256");
    bulk.extend(placement);
    let timeline_at = bulk.len();
    lp_ascii(&mut bulk, "263");
    bulk.extend_from_slice(&35_u64.to_le_bytes());
    lp_ascii(&mut bulk, "Timeline");
    bulk.extend_from_slice(&[0, 0]);
    push_reference_u64(&mut bulk, 500);
    bulk.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut bulk, 500);
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[
            (PLACEMENT, "", 2, "Component", &[10]),
            (POSITION, "", 6, "Fusion", &[500]),
            (OTHER, "", 0, "Fusion", &[]),
            (LOCATOR, "", 5, "Fusion", &[700]),
            (PATH, "", 1, "Fusion", &[701]),
            (OTHER, "", 0, "Fusion", &[702]),
            (OTHER, "", 0, "Fusion", &[703]),
            (TIMELINE, TIMELINE_BASE, 2, "Fusion", &[35]),
        ],
        &[
            (500, 0),
            (700, u64::try_from(locator_at).unwrap()),
            (10, u64::try_from(placement_at).unwrap()),
            (35, u64::try_from(timeline_at).unwrap()),
        ],
    );
    let base = crate::test_support::assembly_fixture::f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("part.f3d", role)],
    );
    let mut source = zip::ZipArchive::new(Cursor::new(base)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        Read::read_to_end(&mut entry, &mut bytes).unwrap();
        zip.start_file(name, stored).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    for (name, bytes) in [("BulkStream.dat", bulk), ("MetaStream.dat", meta)] {
        zip.start_file(format!("FusionAssetName[Active]/Design1/{name}"), stored)
            .unwrap();
        zip.write_all(&bytes).unwrap();
    }
    let position_member = zip.finish().unwrap().into_inner();
    let decoded = super::decode(position_member.clone());
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    let scope = native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.record_index == 500)
        .unwrap();
    assert_eq!(scope.source_kind_name(), "Posición");
    assert_eq!(scope.kind_name(), "Position");
    assert_eq!(
        native.design_feature_timelines[0].frame().items()[0].value,
        500
    );
    let wire = wire(decoded.ir());
    let [timeline] = rows(&wire["design"]["containers"]) else {
        panic!("one timeline");
    };
    let [feature] = rows(&wire["design"]["features"]) else {
        panic!("one feature");
    };
    assert_eq!(feature["native_ref"], scope.id.as_str());
    let [member] = rows(&timeline["value"]["members"]) else {
        panic!("one timeline member");
    };
    assert_eq!(member["value"], feature["id"]);
    assert_eq!(operation(feature, "native")["kind"], "f3d:Position");
    let scope_rows = &rows(&wire["native"]["f3d"]["design_parameter_scopes"])
        .iter()
        .find(|row| row["id"] == scope.id.as_str())
        .unwrap()["captured_positions"]["rows"];
    let [placed, identity] = rows(scope_rows) else {
        panic!("two captured rows: {scope_rows}");
    };
    assert_eq!(placed["target"]["value"], 700);
    assert_eq!(
        placed["matrix"]["value"],
        cadmpeg_core::json!(matrix.concat())
    );
    assert_eq!(identity["target"]["value"], 703);
    assert!(identity["matrix"].is_null());
    let captured = scope.captured_positions.as_ref().unwrap();
    let [placed_row, identity_row] = captured.rows.as_slice() else {
        panic!("two captured position rows");
    };
    let occurrence = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| Some(&occurrence.id) == placed_row.occurrence.as_ref())
        .expect("bound occurrence");
    assert_eq!(placed["occurrence"], occurrence.id.as_str());
    assert_eq!(occurrence.transform, Some(Transform::identity()));
    assert!(identity_row.occurrence.is_none());
    assert!(identity["occurrence"].is_null());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::FeatureNativeValueOmitted.kind()));
    super::assert_valid(&decoded);

    let root = crate::test_support::assembly_fixture::f3d_with_identity_xrefs(
        "assembly-design",
        "assembly.f3d",
        &[("root.f3d", role)],
    );
    let part =
        crate::test_support::assembly_fixture::f3d_without_brep("part-design", "part.f3d", &[]);
    let archive = crate::test_support::assembly_fixture::f3z_archive(
        "assembly.f3d",
        &[
            ("assembly.f3d", &root),
            ("root.f3d", &position_member),
            ("part.f3d", &part),
        ],
    );
    let merged = super::decode(archive);
    let native = crate::test_support::native_fixture::f3d_native(merged.ir());
    let scope = native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.kind_name() == "Position")
        .expect("merged position scope");
    let row = &scope.captured_positions.as_ref().unwrap().rows[0];
    let occurrence = row.occurrence.as_ref().expect("merged occurrence binding");
    assert!(merged
        .ir()
        .model
        .occurrences
        .iter()
        .any(|held| &held.id == occurrence));
    assert!(occurrence.as_str().contains("root.f3d@"));
    super::assert_valid(&merged);
}
