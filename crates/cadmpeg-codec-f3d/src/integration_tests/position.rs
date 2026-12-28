use crate::test_support::design_facts::{operation, rows, wire};
use crate::test_support::{lp_ascii, push_reference_u64};
use cadmpeg_ir::transform::Transform;
use std::io::{Cursor, Read, Write};

const MATRIX: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 2.0],
    [0.0, 1.0, 0.0, -3.0],
    [0.0, 0.0, 1.0, 4.0],
    [0.0, 0.0, 0.0, 1.0],
];

type Change = fn(&mut Vec<u8>, usize);

const PLACED_KEY: &str = "66666666-7777-8888-9999-aaaaaaaaaaaa";

fn position_member(version: u32, base: u32, change: Change) -> Vec<u8> {
    position_member_along(version, base, change, &[PLACED_KEY], &[])
}

fn position_member_along(
    version: u32,
    base: u32,
    change: Change,
    keys: &[&str],
    lists: &[&[&str]],
) -> Vec<u8> {
    position_member_ending(version, base, change, (keys, lists), |_| {})
}

fn position_member_ending(
    version: u32,
    base: u32,
    change: Change,
    (keys, lists): (&[&str], &[&[&str]]),
    end: fn(&mut Vec<u8>),
) -> Vec<u8> {
    const PLACEMENT: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";
    const POSITION: &str = "8EE00B00-76BB-49AB-8C25-E837FEC5BDA5";
    const LOCATOR: &str = "2E3AC990-483D-4A55-8662-C064B976A957";
    const PATH: &str = "96CBEA21-17E0-4BCB-BA77-04EA87B47934";
    const TIMELINE: &str = "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B";
    const TIMELINE_BASE: &str = "98542EB9-A4F2-4137-A808-DBB5B3CD6159";
    const OPERATION_BASE: &str = "A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB";
    const OTHER: &str = "00000000-0000-4000-8000-000000000002";
    let (mut bulk, scope, mut types) =
        crate::test_support::position::fixture(&[Some(MATRIX), None]);
    change(
        &mut bulk,
        usize::try_from(scope.reference_count_offset()).unwrap(),
    );
    let locator_at = bulk.len();
    crate::test_support::position::append_locator_path(&mut bulk, &mut types, 500, keys, lists);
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
    end(&mut bulk);
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[
            (PLACEMENT, "", 2, "Component", &[10]),
            (POSITION, "", version, "Fusion", &[500]),
            (OTHER, "", 0, "Fusion", &[]),
            (LOCATOR, "", 5, "Fusion", &[700]),
            (PATH, "", 1, "Fusion", &[701]),
            (OTHER, "", 0, "Fusion", &[702]),
            (LOCATOR, "", 5, "Fusion", &[703]),
            (TIMELINE, TIMELINE_BASE, 2, "Fusion", &[35]),
            (OPERATION_BASE, "", base, "Fusion", &[]),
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
    zip.finish().unwrap().into_inner()
}

#[test]
fn position_reports_an_unread_record_an_unread_envelope_another_version_and_each_assumed_frame() {
    use crate::layout::captured_position_prefix as prefix;
    use crate::loss::F3dLossCode::{PositionEnvelopeUnparsed, PositionFrameAssumed};
    let unparsed = PositionEnvelopeUnparsed.kind();
    let assumed = PositionFrameAssumed.kind();
    let cases: [(u32, u32, Change, bool, Option<_>); 11] = [
        (6, 4, |_, _| {}, true, None),
        (3, 4, |_, _| {}, true, Some(&unparsed)),
        (7, 4, |_, _| {}, true, Some(&unparsed)),
        (
            6,
            4,
            |bulk, _| {
                bulk[prefix::ZERO_WORD - 1] = 1;
                bulk.splice(prefix::ZERO_WORD..prefix::ZERO_WORD, [0; 4]);
            },
            true,
            None,
        ),
        (
            6,
            4,
            |bulk, count_at| bulk[count_at] = 0,
            false,
            Some(&unparsed),
        ),
        (
            6,
            4,
            |bulk, count_at| {
                bulk[count_at] = 0;
                bulk.drain(count_at + 4..count_at + 15);
            },
            true,
            None,
        ),
        (
            6,
            4,
            |bulk, count_at| {
                bulk[count_at] = 0;
                bulk.drain(count_at + 4..count_at + 15);
                bulk[count_at + 4..count_at + 8].copy_from_slice(&3_u32.to_le_bytes());
            },
            false,
            Some(&unparsed),
        ),
        (6, 4, |bulk, _| bulk[prefix::LEN] = 2, true, Some(&unparsed)),
        (
            6,
            4,
            |bulk, _| {
                let mut joint = 0_u32.to_le_bytes().to_vec();
                joint.extend(crate::test_support::position::reference(801, false));
                joint.extend(crate::test_support::position::reference(802, false));
                joint.extend_from_slice(&2_u32.to_le_bytes());
                bulk[prefix::JOINT_COUNT] = 1;
                let joints_at = prefix::JOINT_COUNT + 4;
                bulk.splice(joints_at..joints_at, joint);
            },
            true,
            Some(&assumed),
        ),
        (
            6,
            1,
            |bulk, count_at| drop(bulk.drain(count_at - 2..count_at)),
            true,
            Some(&assumed),
        ),
        (6, 1, |_, _| {}, true, None),
    ];
    for (ordinal, (version, base, change, scoped, expected)) in cases.into_iter().enumerate() {
        let decoded = super::decode(position_member(version, base, change));
        let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
        assert_eq!(
            native
                .design_parameter_scopes
                .iter()
                .any(|scope| scope.record_index == 500),
            scoped,
            "case {ordinal}"
        );
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .map(|loss| &loss.code)
                .filter(|code| [&unparsed, &assumed].contains(code))
                .collect::<Vec<_>>(),
            expected.into_iter().collect::<Vec<_>>(),
            "case {ordinal}"
        );
        super::assert_valid(&decoded);
    }
}

#[test]
fn a_decode_reports_the_locator_path_that_it_sets_aside() {
    let keys: &[&str] = &[PLACED_KEY];
    let read = |end| {
        let member = position_member_ending(6, 4, |_, _| {}, (keys, &[]), end);
        let decoded = super::decode(member);
        let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
        let scopes = native.design_parameter_scopes;
        let positions = scopes
            .iter()
            .find_map(|scope| scope.captured_positions.clone())
            .unwrap();
        let assumed = crate::loss::F3dLossCode::PositionFrameAssumed.kind();
        let losses = decoded.report().losses.iter();
        let reported = losses.filter(|loss| loss.code == assumed).any(|loss| {
            loss.message
                .contains("has priority over another complete path")
        });
        (positions, reported)
    };
    let (alone, reported) = read(|_| {});
    assert!(alone.rows[0].path_index.is_some());
    assert!(!reported);
    let beside = read(|bulk| {
        let mut types = [].into_iter().collect();
        crate::test_support::position::append_identity_locator_path(
            bulk,
            &mut types,
            6,
            &[PLACED_KEY],
        );
        bulk.truncate(bulk.len() - 11);
        let mut tag = Vec::new();
        lp_ascii(&mut tag, "261");
        let wrapper = bulk.windows(tag.len()).rposition(|bytes| bytes == tag);
        let wrapper = wrapper.unwrap();
        bulk[wrapper + crate::layout::assembly_operand_path_wrapper::CONSTANT_ONE_BYTE] = 1;
    });
    assert_eq!(beside, (alone, true));
}

#[test]
fn localized_position_decodes_dispatches_projects_and_binds_after_products() {
    let role = crate::test_support::assembly_fixture::XREF_ROLE;
    let position_member = position_member(6, 4, |_, _| {});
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
    let stated = operation(feature, "native");
    assert_eq!(stated["kind"], "f3d:Position");
    let [selector, coefficients, selected] = rows(&stated["native_options"]["f3d:row:0"]["value"])
    else {
        panic!("a selector, a matrix, and an occurrence: {stated}");
    };
    assert_eq!(selector["value"]["value"], 700);
    assert_eq!(
        rows(&coefficients["value"])
            .iter()
            .map(|value| value["value"]["value"].as_f64().unwrap())
            .collect::<Vec<_>>(),
        MATRIX.concat()
    );
    assert_eq!(
        rows(&stated["native_options"]["f3d:row:1"]["value"]).len(),
        1
    );
    let omitted = crate::loss::F3dLossCode::FeatureNativeValueOmitted.kind();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == omitted));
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
        cadmpeg_core::json!(MATRIX.concat())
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
    assert_eq!(selected["kind"], "selection");
    let options = match &decoded.ir().design.features[0].definition.operation {
        cadmpeg_ir::design::feature::FeatureOperation::Native { native_options, .. } => {
            native_options
        }
        operation => panic!("a native Position: {operation:?}"),
    };
    let key =
        cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "row:0").unwrap();
    let cadmpeg_ir::design::options::NativeOption::List(members) = &options[&key] else {
        panic!("a row");
    };
    assert_eq!(
        members.last(),
        Some(&cadmpeg_ir::design::options::NativeOption::Selection(
            cadmpeg_ir::design::selection::SetSelection::one(
                cadmpeg_ir::design::selection::Anchor::Input,
                cadmpeg_ir::design::selection::Picked::component(
                    std::iter::once(occurrence.id.clone()).collect()
                )
            )
        ))
    );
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

fn stated_rows(ir: &cadmpeg_ir::CadIr) -> Vec<cadmpeg_ir::design::options::NativeOption> {
    ir.design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            cadmpeg_ir::design::feature::FeatureOperation::Native {
                kind,
                native_options,
                ..
            } if kind.as_str() == "f3d:Position" => Some(native_options),
            _ => None,
        })
        .flat_map(|options| {
            options
                .iter()
                .filter(|(key, _)| key.as_str().starts_with("f3d:row:"))
                .map(|(_, row)| row.clone())
        })
        .collect()
}

#[test]
fn a_row_whose_path_has_identity_lists_states_no_occurrence() {
    use cadmpeg_ir::design::options::NativeOption;
    for (lists, selects) in [(&[][..], true), (&[&[PLACED_KEY][..]][..], false)] {
        let decoded = super::decode(position_member_along(6, 4, |_, _| {}, &[PLACED_KEY], lists));
        let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
        let scope = native
            .design_parameter_scopes
            .iter()
            .find(|scope| scope.record_index == 500)
            .unwrap();
        let positions = scope.captured_positions.as_ref().unwrap();
        assert_eq!(positions.paths[0].occurrence_lists().is_empty(), selects);
        let NativeOption::List(members) = &stated_rows(decoded.ir())[0] else {
            panic!("a row");
        };
        assert_eq!(
            matches!(members.last(), Some(NativeOption::Selection(_))),
            selects
        );
        super::assert_valid(&decoded);
    }
}

#[test]
fn a_row_that_continues_in_a_linked_design_states_its_keys_there() {
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{PickContext, StepRef};
    const LINKED: &str = "abcdefab-1111-4222-8333-444444444444";
    let decoded = super::decode(position_member_along(
        6,
        4,
        |_, _| {},
        &[PLACED_KEY, LINKED],
        &[],
    ));
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    let scope = native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.record_index == 500)
        .unwrap();
    assert!(scope.captured_positions.as_ref().unwrap().rows[0]
        .occurrence
        .is_none());
    let rows = stated_rows(decoded.ir());
    let NativeOption::List(members) = &rows[0] else {
        panic!("a row");
    };
    let Some(NativeOption::Selection(selection)) = members.last() else {
        panic!("a selection: {members:?}");
    };
    let cadmpeg_ir::design::selection::Picks::Named(picks) = &selection.picks else {
        panic!("named picks: {selection:?}");
    };
    let picked = &picks.as_slice()[0];
    let Some(PickContext::Occurrence(path)) = &picked.context else {
        panic!("an occurrence path: {picked:?}");
    };
    let [placed, linked] = path.0.as_slice() else {
        panic!("two steps: {path:?}");
    };
    assert_eq!(
        placed.occurrence.occurrence_id(),
        Some(&decoded.ir().model.occurrences[0].id)
    );
    let StepRef::Native(name) = &linked.occurrence else {
        panic!("a native step: {linked:?}");
    };
    assert!(matches!(&name.value, NativeNameValue::Text(text) if text.as_str() == LINKED));
    let omitted = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == crate::loss::F3dLossCode::FeatureNativeValueOmitted.kind())
        .unwrap();
    assert!(omitted.message.contains(
        "the occurrences of 1 captured rows in part only as stored keys of a linked design"
    ));
    super::assert_valid(&decoded);
}

#[test]
fn nested_rows_of_a_corpus_assembly_state_their_occurrence_paths() {
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{PickContext, Picks};
    let decoded = super::decode(include_bytes!("../../../../corpus/f3d/F30b.f3z").to_vec());
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    let positions = native
        .design_parameter_scopes
        .iter()
        .find_map(|scope| scope.captured_positions.as_ref())
        .unwrap();
    let moved = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence.transform.as_ref().is_some_and(|transform| {
                transform
                    .rows()
                    .iter()
                    .zip([20.0, 30.0, 50.0])
                    .all(|(row, offset)| (row[3] - offset).abs() < 1.0e-9)
            })
        })
        .collect::<Vec<_>>();
    let [owner_a] = moved[..] else {
        panic!("one occurrence at the captured position: {moved:?}");
    };
    let rows = stated_rows(decoded.ir());
    assert_eq!(rows.len(), positions.rows.len());
    for (row, stored) in rows.iter().zip(&positions.rows) {
        let NativeOption::List(members) = row else {
            panic!("a row");
        };
        let Some(NativeOption::Selection(selection)) = members.last() else {
            panic!("a selection: {row:?}");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("named picks: {selection:?}");
        };
        let Some(PickContext::Occurrence(path)) = &picks.as_slice()[0].context else {
            panic!("an occurrence path: {picks:?}");
        };
        let keys = positions.paths[stored.path_index.unwrap()].occurrence_guids();
        assert_eq!(path.0.len(), keys.len());
        assert_eq!(path.0[0].occurrence.occurrence_id(), Some(&owner_a.id));
        assert!(path
            .0
            .iter()
            .all(|step| step.occurrence.occurrence_id().is_some()));
    }
}
