// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{ArenaClass, DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::{classify, transfer, Bodies};
use cadmpeg_ir::unknown::part::{gives_up, record_undecoded_kind, record_unreadable_kind};

use crate::loss::IronCadLossCode;
use crate::test_support::{
    acis_stream, face_body, face_body_on, node, parasolid_record, plane_face_body,
    plane_face_body_with_extension, plane_face_body_with_unmapped_support, record,
};
use crate::{dialect, tree};

const ACIS: u32 = 0x8000_0001;

fn classified(payload: &[u8]) -> (Bodies<'_>, Vec<LossNote>) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(payload, &arena, &policy).unwrap();
    let tree = tree::read(View::over_retained(payload)).unwrap();
    let mut losses = Vec::new();
    let bodies = classify(&ctx, &tree.records, &mut dialect::layers(), &mut losses).unwrap();
    (bodies, losses)
}

fn count(losses: &[LossNote], code: IronCadLossCode) -> usize {
    let code = code.note("").code;
    losses.iter().filter(|loss| loss.code == code).count()
}

fn ranked(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    results: &[(Option<usize>, Vec<cadmpeg_ir::ids::BodyId>)],
    scene: &[crate::placement::SceneRecord],
    tree: &[crate::tree::Assembly],
    losses: &mut Vec<LossNote>,
) -> Vec<cadmpeg_ir::ids::OccurrenceId> {
    let Some(places) = super::rank_binding(scene, results.len(), tree, losses) else {
        return Vec::new();
    };
    super::place(ctx, ir, results, scene, &places, tree, losses).unwrap()
}

fn part(feature: &[u8], result: &[u8]) -> Vec<u8> {
    node(&[
        node(&[node(&[node(&[])]), record(ACIS, feature)]),
        record(ACIS, result),
    ])
}

#[test]
fn the_result_record_decodes_and_the_feature_record_is_retained() {
    let body = plane_face_body();
    let payload = part(&body, &body);
    let (bodies, losses) = classified(&payload);
    assert_eq!(count(&losses, IronCadLossCode::BodyExtensionsRetained), 0);
    assert!(bodies.given_up.is_empty());
    assert!(bodies.retained.is_empty());

    let decoded = transferred(&payload, bodies, super::Scene::default(), losses);
    assert_eq!(
        count(&decoded.body.losses, IronCadLossCode::FeatureShapeRetained),
        1
    );
    let feature = decoded
        .source_fidelity
        .retained_record("ironcad:source:kernel-record#0")
        .unwrap();
    assert_eq!(feature.data(), Some(&body[..]));
    assert_eq!(*feature.untyped(), [ArenaClass::Design].into());
    assert_eq!(decoded.ir.geometry.bodies.len(), 1);
    assert_eq!(decoded.ir.geometry.faces.len(), 1);
    assert_eq!(
        count(&decoded.body.losses, IronCadLossCode::FaceBoundaryUnstated),
        1
    );
    assert_eq!(decoded.ir.model.product_definitions.len(), 1);
}

#[test]
fn an_extension_integer_other_than_the_constant_is_charged_and_retained() {
    let payload = part(&plane_face_body(), &plane_face_body_with_extension(7));
    let (bodies, losses) = classified(&payload);
    assert_eq!(count(&losses, IronCadLossCode::BodyExtensionsRetained), 1);
    let kept: Vec<_> = bodies
        .retained
        .iter()
        .map(|record| (record.id().as_str(), record.untyped().clone()))
        .collect();
    assert_eq!(
        kept,
        [("ironcad:source:kernel-record#1", [ArenaClass::Model].into())]
    );
}

#[test]
fn result_records_of_two_parts_keep_disjoint_identities() {
    let body = plane_face_body();
    let payload = node(&[part(&body, &body), part(&body, &body)]);
    let (bodies, _) = classified(&payload);
    let brep = bodies.brep.unwrap();
    let ids: Vec<_> = brep.bodies.iter().map(|body| body.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "ironcad:brep/record-1/brep:entity#0",
            "ironcad:brep/record-3/brep:entity#0"
        ]
    );
}

/// The decode of the `bodies` and `losses` that `classified` read from
/// `payload`, with `scene`.
fn transferred(
    payload: &[u8],
    bodies: Bodies<'_>,
    scene: super::Scene,
    losses: Vec<LossNote>,
) -> Decoded {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(payload, &arena, &policy).unwrap();
    transfer(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::IronCadCodec),
        CadIr::empty(),
        bodies,
        scene,
        losses,
        Sha256Digest::digest(payload),
    )
    .unwrap()
}

fn unreadable_charges(decoded: &Decoded) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_kind(&decoded.body.losses, &record_unreadable_kind())
}

fn given_up(payload: &[u8], bodies: Bodies, losses: Vec<LossNote>) -> (LossNote, Vec<u8>) {
    let [part] = bodies.given_up.as_slice() else {
        panic!("one given-up part");
    };
    let stub = part.id().as_str().to_owned();
    let decoded = transferred(payload, bodies, super::Scene::default(), losses);
    assert!(decoded.ir.geometry.bodies.is_empty());
    let given_up: Vec<_> = decoded
        .body
        .losses
        .iter()
        .filter(|loss| gives_up(&loss.code))
        .cloned()
        .collect();
    let [loss] = given_up.as_slice() else {
        panic!("one give-up loss: {given_up:?}");
    };
    let retained = decoded.source_fidelity.retained_record(&stub).unwrap();
    (loss.clone(), retained.data().unwrap().to_vec())
}

#[test]
fn a_result_record_that_does_not_frame_is_given_up_as_unreadable() {
    let mut broken = acis_stream(&[]);
    broken.truncate(broken.len() - 18);
    broken.extend_from_slice(b"\x0d\x04body\x0c");
    let payload = part(&plane_face_body(), &broken);
    let (bodies, losses) = classified(&payload);
    assert!(bodies.brep.is_none());
    assert!(bodies.retained.is_empty());
    let (loss, retained) = given_up(&payload, bodies, losses);
    assert_eq!(loss.code, record_unreadable_kind());
    assert_eq!(retained, broken);
}

#[test]
fn a_result_record_whose_acis_prologue_does_not_read_is_given_up_as_undecoded() {
    let unknown = b"a kernel record of another ACIS save form".to_vec();
    let payload = part(&plane_face_body(), &unknown);
    let (bodies, losses) = classified(&payload);
    assert_eq!(count(&losses, IronCadLossCode::KernelPrologueUnreadable), 0);
    assert!(bodies.brep.is_none());
    let (loss, retained) = given_up(&payload, bodies, losses);
    assert_eq!(loss.code, record_undecoded_kind());
    assert_eq!(retained, unknown);
}

#[test]
fn a_face_on_an_unrecognized_surface_record_is_charged() {
    let body = face_body("mystery");
    let payload = part(&body, &body);
    let (bodies, losses) = classified(&payload);
    let decoded = transferred(&payload, bodies, super::Scene::default(), losses);
    let codes: Vec<_> = decoded
        .body
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    assert_eq!(
        count(&decoded.body.losses, IronCadLossCode::SurfaceUntyped),
        1,
        "{codes:?}"
    );
    assert_eq!(
        count(&decoded.body.losses, IronCadLossCode::BodyRecordsRetained),
        1,
        "{codes:?}"
    );
}

#[test]
fn part_records_that_do_not_match_the_part_results_are_unbound() {
    let payload = plane_face_body();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&payload, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let placed = ranked(&ctx, &mut ir, &[(None, Vec::new())], &[], &[], &mut losses);
    assert!(placed.is_empty());
    assert_eq!(count(&losses, IronCadLossCode::PlacementUnbound), 1);
    assert!(ir.model.product_definitions.is_empty());
}

const PARASOLID: u32 = 0x8000_0002;

const CREATED: &str = ": TRANSMIT FILE created by modeller version 3401176";

fn parasolid_part(result: &[u8]) -> Vec<u8> {
    node(&[
        node(&[
            node(&[node(&[])]),
            record(PARASOLID, &parasolid_record(CREATED, 0)),
        ]),
        record(PARASOLID, result),
    ])
}

#[test]
fn a_parasolid_result_with_empty_user_fields_decodes_without_give_up() {
    let result = parasolid_record(CREATED, 1);
    let payload = parasolid_part(&result);
    let (bodies, losses) = classified(&payload);
    assert_eq!(bodies.parasolid.len(), 1);
    assert!(bodies.parasolid[0].geometry.bodies.is_empty());
    assert!(bodies.retained.is_empty());
    assert!(
        bodies.given_up.is_empty(),
        "expected no given-up part, got {}",
        bodies.given_up.len()
    );
    assert!(
        losses.iter().all(|loss| !gives_up(&loss.code)),
        "expected no give-up loss, got {losses:?}"
    );
}

#[test]
fn a_failed_result_leaves_a_single_decoded_result_unqualified() {
    let mut broken = acis_stream(&[]);
    broken.truncate(broken.len() - 18);
    broken.extend_from_slice(b"\x0d\x04body\x0c");
    let body = plane_face_body();
    let payload = node(&[part(&body, &broken), part(&body, &body)]);
    let (bodies, _) = classified(&payload);
    let ranks: Vec<_> = bodies
        .results
        .iter()
        .map(|(ordinal, ids)| (*ordinal, ids.len()))
        .collect();
    assert_eq!(ranks, [(1, 0), (3, 1)]);
    let brep = bodies.brep.unwrap();
    let ids: Vec<_> = brep.bodies.iter().map(|body| body.id.as_str()).collect();
    assert_eq!(ids, ["ironcad:brep:entity#0"]);
}

#[test]
fn a_history_partition_is_charged_and_retained() {
    let solved = plane_face_body();
    let end = solved.len() - 18;
    let mut body = solved[..end].to_vec();
    body.extend_from_slice(&[0x0d, 16]);
    body.extend_from_slice(b"delta_state%");
    body.extend_from_slice(&7_u32.to_le_bytes());
    body.push(0x04);
    body.extend_from_slice(&0_i32.to_le_bytes());
    body.push(0x11);
    body.extend_from_slice(&solved[end..]);
    let payload = part(&plane_face_body(), &body);
    let (bodies, losses) = classified(&payload);
    assert_eq!(count(&losses, IronCadLossCode::BodyPartitionUnread), 1);
    assert!(bodies.brep.is_some());
    assert_eq!(bodies.retained.len(), 1);
}

#[test]
fn a_face_whose_surface_names_no_record_is_given_up_in_its_result_record() {
    let body = face_body_on("plane", 9);
    let payload = node(&[part(&body, &body), part(&body, &body)]);
    let (bodies, losses) = classified(&payload);
    let decoded = transferred(&payload, bodies, super::Scene::default(), losses);
    let mut charges = unreadable_charges(&decoded);
    charges.sort_unstable();
    assert_eq!(charges.len(), 2, "{charges:#?}");
    for (charge, ordinal) in charges.iter().zip([1, 3]) {
        assert!(
            charge.starts_with(&format!(
                "part face stream=\"ironcad:Brep Data/record-{ordinal}\" offset="
            )),
            "{charge}"
        );
        assert!(
            charge.contains("the face record's surface reference names no record"),
            "{charge}"
        );
        assert!(
            charge.ends_with(&format!(
                "; dropped=[ironcad:brep/record-{ordinal}/brep:entity#3]"
            )),
            "{charge}"
        );
    }
}

fn scene_record(name: &str, has_features: bool, z: f64) -> crate::placement::SceneRecord {
    use crate::placement::Role;
    crate::placement::SceneRecord {
        name: name.to_owned(),
        role: if has_features {
            Role::Part
        } else {
            Role::Assembly
        },
        id: None,
        tree_path: None,
        copy: false,
        paths: Vec::new(),
        matrix_searched: false,
        version_unrecognized: false,
        embedded: None,
        transform: cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, z],
        ]),
        properties: Vec::new(),
        unread_property: None,
    }
}

#[test]
fn every_value_that_no_field_states_is_an_attribute() {
    use crate::placement::PropertyValue::{Real, Text};
    use cadmpeg_ir::products::{ProductDefinition, Storage};

    let mut record = scene_record("part", true, 0.0);
    record.properties = [
        ("Title", Text("Plate".into())),
        ("Title", Text("Cover".into())),
        ("PartMass", Real(2.0)),
        ("PartMass", Real(3.0)),
        ("MassDensity", Real(0.0)),
    ]
    .map(|(name, value)| (name.to_owned(), value))
    .into();
    let id = cadmpeg_ir::ids::ProductDefinitionId::mint("ironcad:model:product-definition#0")
        .expect("identity grammar");
    let mut definition = ProductDefinition::new(id, Storage::Embedded);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = CadIr::empty();
    super::part_properties(&ctx, &mut ir, &record, &mut definition, 0)
        .expect("the properties fit the service policy");
    let mass = super::mass_properties(&record, &definition.id, 0).expect("the part has a mass");

    assert_eq!(definition.title.as_deref(), Some("Plate"));
    assert_eq!(
        mass.mass.map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(2.0)
    );
    assert_eq!(mass.density, None);
    let attributes: Vec<_> = ir
        .model
        .attributes
        .into_iter()
        .map(|attribute| (attribute.name, attribute.values))
        .collect();
    let number = |value| vec![cadmpeg_ir::attributes::AttributeValue::float(value)];
    assert_eq!(
        attributes,
        [
            (
                "Title".to_owned(),
                vec![Some(cadmpeg_ir::attributes::AttributeValue::String(
                    "Cover".to_owned()
                ))]
            ),
            ("PartMass".to_owned(), number(3.0)),
            ("MassDensity".to_owned(), number(0.0)),
        ]
    );
}

#[test]
fn a_result_record_that_no_kernel_reader_opens_keeps_the_placement_of_the_others() {
    let body = plane_face_body();
    let unknown = b"a kernel record of another ACIS save form";
    let other_kernel = node(&[
        node(&[node(&[node(&[])]), record(ACIS, unknown)]),
        record(0x8000_0003, unknown),
    ]);
    let payload = node(&[part(&body, unknown), other_kernel, part(&body, &body)]);
    let (bodies, losses) = classified(&payload);
    let ranks: Vec<_> = bodies
        .results
        .iter()
        .map(|(ordinal, ids)| (*ordinal, ids.len()))
        .collect();
    assert_eq!(ranks, [(1, 0), (3, 0), (5, 1)]);
    let scene = super::Scene {
        records: Some(vec![
            scene_record("a", true, 1.0),
            scene_record("b", true, 2.0),
            scene_record("c", true, 3.0),
        ]),
        ..super::Scene::default()
    };
    let decoded = transferred(&payload, bodies, scene, losses);
    let model = &decoded.ir.model;
    let [solid] = decoded.ir.geometry.bodies.as_slice() else {
        panic!("one body");
    };
    let owner = model
        .product_definitions
        .iter()
        .find(|definition| definition.bodies.contains(&solid.id))
        .unwrap();
    assert_eq!(owner.source_name.as_deref(), Some("c"));
    let placed = model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.prototype == owner.id)
        .unwrap();
    assert_eq!(placed.transform.unwrap().affine_rows()[2][3], 3.0);
}

fn placed_scene(
    tree_assemblies: &[crate::tree::Assembly],
    b_assembly: Option<usize>,
) -> (CadIr, Vec<cadmpeg_ir::ids::OccurrenceId>, Vec<LossNote>) {
    let scene = [
        scene_record("a", true, 1.0),
        scene_record("b", true, 2.0),
        scene_record("asm", false, 10.0),
    ];
    let payload = plane_face_body();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&payload, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let results = vec![(None, Vec::new()), (b_assembly, Vec::new())];
    let placed = ranked(
        &ctx,
        &mut ir,
        &results,
        &scene,
        tree_assemblies,
        &mut losses,
    );
    (ir, placed, losses)
}

#[test]
fn an_assembly_of_the_tree_holds_its_parts_and_is_placed_by_its_record() {
    let tree = [crate::tree::Assembly {
        parent: None,
        end: 0,
    }];
    let (ir, placed, losses) = placed_scene(&tree, Some(0));
    assert_eq!(count(&losses, IronCadLossCode::AssemblyBoundByOrder), 1);
    assert_eq!(count(&losses, IronCadLossCode::AssemblyFlattened), 0);
    let name = |id: &cadmpeg_ir::ids::OccurrenceId| {
        let occurrence = ir.model.occurrences.iter().find(|o| &o.id == id).unwrap();
        let z = occurrence.transform.unwrap().affine_rows()[2][3];
        (occurrence.name.clone().unwrap(), z)
    };
    let root: Vec<_> = placed.iter().map(name).collect();
    assert_eq!(root, [("a".to_owned(), 1.0), ("asm".to_owned(), 10.0)]);
    let assembly = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.source_name.as_deref() == Some("asm"))
        .unwrap();
    assert_eq!(
        assembly.kind,
        Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly)
    );
    let members: Vec<_> = assembly.occurrences.iter().map(name).collect();
    assert_eq!(members, [("b".to_owned(), 2.0)]);
}

#[test]
fn assembly_records_that_do_not_match_the_tree_are_flattened() {
    let (ir, placed, losses) = placed_scene(&[], None);
    assert_eq!(count(&losses, IronCadLossCode::AssemblyFlattened), 1);
    assert_eq!(placed.len(), 2);
    assert!(ir
        .model
        .product_definitions
        .iter()
        .all(|definition| definition.source_name.as_deref() != Some("asm")));
}

#[test]
fn a_body_property_set_names_the_body_and_a_searched_matrix_is_charged() {
    use crate::placement::{PropertyValue, BODY_SET_CLASS};
    let body = plane_face_body();
    let payload = part(&body, &body);
    let (bodies, losses) = classified(&payload);
    let mut record = scene_record("Part1", true, 0.0);
    record.matrix_searched = true;
    record.embedded = Some((
        BODY_SET_CLASS,
        vec![
            (
                "PartName".to_owned(),
                PropertyValue::Text("Body<1>".to_owned()),
            ),
            (
                "PartVolume".to_owned(),
                PropertyValue::Text("0,5".to_owned()),
            ),
        ],
    ));
    let scene = super::Scene {
        records: Some(vec![record]),
        ..super::Scene::default()
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&payload, &arena, &policy).unwrap();
    let decoded = transfer(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::IronCadCodec),
        CadIr::empty(),
        bodies,
        scene,
        losses,
        Sha256Digest::digest(&payload),
    )
    .unwrap();
    assert_eq!(
        decoded.ir.geometry.bodies[0].name.as_deref(),
        Some("Body<1>")
    );
    let losses = &decoded.body.losses;
    assert_eq!(count(losses, IronCadLossCode::PlacementMatrixSearched), 1);
    let unread: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == IronCadLossCode::PropertyUnread.note("").code)
        .map(|loss| loss.message.clone())
        .collect();
    assert_eq!(unread.len(), 1);
    assert!(unread[0].contains("PartVolume") && !unread[0].contains("PartName"));
}

#[test]
fn a_copy_stored_before_its_part_leaves_the_definition_to_the_part_record() {
    use crate::binding::Place;
    use crate::placement::PropertyValue;
    let mut copy = scene_record("", true, 5.0);
    copy.copy = true;
    let mut part = scene_record("Stool", true, 1.0);
    part.properties = vec![(
        "Part Number".to_owned(),
        PropertyValue::Text("S-1".to_owned()),
    )];
    let scene = [copy, part];
    let payload = plane_face_body();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&payload, &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let places = [Some(Place::Part(0)), Some(Place::Part(0))];
    let placed = super::place(
        &ctx,
        &mut ir,
        &[(None, Vec::new())],
        &scene,
        &places,
        &[],
        &mut losses,
    )
    .unwrap();
    assert_eq!(placed.len(), 2);
    assert_eq!(ir.model.product_definitions.len(), 1);
    let definition = &ir.model.product_definitions[0];
    assert_eq!(definition.source_name.as_deref(), Some("Stool"));
    assert_eq!(definition.part_number.as_deref(), Some("S-1"));
}

#[test]
fn acis_header_tolerances_and_unreadable_metadata_are_transferred() {
    let mut body = plane_face_body();
    let mut cursor = 31; // ACIS BinaryFile fixed words; docs/layouts/asm.toml.
    let first_string_at = cursor + 2;
    for _ in 0..3 {
        assert_eq!(body[cursor], 0x07);
        cursor += 2 + usize::from(body[cursor + 1]);
    }
    let resabs_at = cursor + 9 + 1;
    let resnor_at = cursor + 18 + 1;

    body[resabs_at..resabs_at + 8].copy_from_slice(&2.0e-5_f64.to_le_bytes());
    body[resnor_at..resnor_at + 8].copy_from_slice(&3.0e-9_f64.to_le_bytes());
    let payload = part(&body, &body);
    let (bodies, losses) = classified(&payload);
    let decoded = transferred(&payload, bodies, super::Scene::default(), losses);
    assert_eq!(decoded.ir.tolerances.linear.get(), 2.0e-4);
    assert_eq!(decoded.ir.tolerances.angular.get(), 3.0e-9);
    let codes = [
        IronCadLossCode::HeaderMetadataUnresolved,
        IronCadLossCode::HeaderToleranceUnresolved,
    ];
    for code in codes {
        assert_eq!(count(&decoded.body.losses, code), 0);
    }

    let mut damaged = body;
    damaged[first_string_at] = 0xff;
    damaged[resabs_at..resabs_at + 8].copy_from_slice(&(-1.0_f64).to_le_bytes());
    let payload = part(&damaged, &damaged);
    let (bodies, losses) = classified(&payload);
    let decoded = transferred(&payload, bodies, super::Scene::default(), losses);
    for code in codes {
        assert_eq!(count(&decoded.body.losses, code), 1);
    }
}

#[test]
fn a_decoded_pcurve_without_a_support_surface_charges_the_support_chart_loss() {
    for (body, expected) in [
        (plane_face_body(), 0),
        (plane_face_body_with_unmapped_support(), 1),
    ] {
        let payload = part(&body, &body);
        let (bodies, losses) = classified(&payload);
        let decoded = transferred(&payload, bodies, super::Scene::default(), losses);
        assert_eq!(
            count(
                &decoded.body.losses,
                IronCadLossCode::GeometrySupportChartUnresolved
            ),
            expected
        );
    }
}

#[test]
fn acis_transfer_reports_unmapped_support_charts_and_all_asm_losses() {
    let mut graph = cadmpeg_asm::brep::AsmBrep::default();
    graph.stats.partial_procedural_supports = 1;
    for id in ["ironcad:brep:tedge#1", "ironcad:brep:spline#2"] {
        graph
            .unknowns
            .push(cadmpeg_ir::native::unknown::UnknownRecord::retained(
                cadmpeg_ir::ids::UnknownId::try_from(id).unwrap(),
                0,
                Vec::new(),
                Vec::new(),
            ));
    }
    graph.retained_kinds.insert(
        cadmpeg_ir::ids::UnknownId::try_from("ironcad:brep:tedge#1").unwrap(),
        cadmpeg_asm::brep::loss::RetainedKind::Edge,
    );
    for (kind, count) in [
        ("cached-procedural-surface-untyped", 1),
        ("procedural-surface-fields-unprojected", 1),
        ("tcoedge-extension-unsettled", 1),
        ("tcoedge-extension-tail-unread", 1),
        ("mesh_data", 2),
    ] {
        graph.stats.other_record_kinds.insert(kind.into(), count);
    }
    for curve in cadmpeg_test_support::intersection::unbound_support(false, true)
        .geometry
        .procedural_curves
    {
        let owner = cadmpeg_ir::ids::CurveId::try_from("ironcad:brep:curve#7").unwrap();
        graph.curves.push(cadmpeg_ir::geometry::Curve::new(
            owner.clone(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Unknown { record: None },
            ),
        ));
        graph.procedural_curves.push((owner, curve));
    }
    let payload = plane_face_body();
    let bodies = Bodies {
        brep: Some(graph),
        ..Bodies::default()
    };
    let decoded = transferred(&payload, bodies, super::Scene::default(), Vec::new());
    let losses = decoded.body.losses;
    let expected = [
        ("body.records-retained", "edge tolerance is not positive"),
        ("surface.untyped", "1 surface construction(s) are untyped"),
        ("surface.untyped", "1 blend construction(s) decode without"),
        ("surface.untyped", "1 rolling-ball blend definition(s) "),
        (
            "body.extensions-retained",
            "1 tolerant coedge record(s) of save",
        ),
        (
            "body.extensions-retained",
            "1 tolerant coedge record(s) keep",
        ),
        ("body.records-retained", "2 record(s) that no decoded body"),
        ("geometry.support-chart-unresolved", "Curve "),
        ("body.records-retained", "1 ACIS record(s) have no typed"),
    ];
    assert_eq!(losses.len(), expected.len(), "{losses:?}");
    for (loss, (code, start)) in losses.iter().zip(expected) {
        assert_eq!(loss.code.to_string(), format!("ironcad/{code}"));
        assert!(loss.message.starts_with(start), "{}", loss.message);
    }
}

#[test]
fn a_result_of_an_unknown_kernel_is_charged_and_given_up() {
    let result = b"another kernel";
    let payload = node(&[
        node(&[node(&[node(&[])]), record(ACIS, &plane_face_body())]),
        record(0x8000_0009, result),
    ]);
    let (bodies, losses) = classified(&payload);
    assert_eq!(count(&losses, IronCadLossCode::KernelUnrecognized), 1);
    let (loss, retained) = given_up(&payload, bodies, losses);
    assert_eq!(loss.code, record_undecoded_kind());
    assert_eq!(retained, result);
}

#[test]
fn each_unverified_acis_record_is_named_by_its_carrier() {
    let mut body = plane_face_body();
    body[15..19].copy_from_slice(&99_900_u32.to_le_bytes());
    let payload = node(&[part(&body, &body), part(&body, &body)]);
    let (_, losses) = classified(&payload);
    let unverified = IronCadLossCode::KernelDialectUnverified.note("").code;
    let messages: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == unverified)
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(messages.len(), 4, "{messages:?}");
    for (ordinal, message) in messages.iter().enumerate() {
        assert!(
            message.contains(&format!("Brep Data/record {ordinal} ")),
            "{message}"
        );
    }
}

#[test]
fn rank_binding_charges_each_copy_record_that_it_leaves_unplaced() {
    let mut copy = scene_record("Stool copy", true, 5.0);
    copy.copy = true;
    let scene = [scene_record("Stool", true, 1.0), copy];
    let mut losses = Vec::new();
    let places = super::rank_binding(&scene, 1, &[], &mut losses).expect("ranked");
    assert!(places[1].is_none());
    assert_eq!(count(&losses, IronCadLossCode::PlacementUnbound), 1);
}

#[test]
fn a_negative_part_density_adds_a_loss() {
    use crate::placement::PropertyValue::Real;

    let mut record = scene_record("part", true, 0.0);
    record.properties = vec![("MassDensity".to_owned(), Real(-1.0))];
    let definition = "test:model:definition#part".try_into().unwrap();
    let mut losses = Vec::new();
    assert!(super::mass_properties(&record, &definition, 0, &mut losses).is_none());
    let [loss] = losses.as_slice() else {
        panic!("{losses:?}");
    };
    assert_eq!(loss.code, IronCadLossCode::PropertyUnread.note("").code);
}
