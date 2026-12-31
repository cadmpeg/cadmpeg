// SPDX-License-Identifier: Apache-2.0
//! The current geometry of a part holds the active configuration's bodies;
//! the bodies another configuration stores are its evaluation's.

use crate::test_support::native::configuration_read;
use std::collections::BTreeSet;

use super::{assert_valid, decode};
use crate::loss::SldprtLossCode;
use crate::test_support::container::{
    make_block, native_envelope_fixture, outer_header, sldprt_with_colliding_sites,
};
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::parasolid::{
    owned_triangle, owned_triangle_with_resolution, parasolid_with_body, triangle_sheet,
};
use crate::test_support::tessellation::display_list_payload;
use crate::test_support::visual_states::{Shown, VisualStates};
use cadmpeg_test_support::EditableDecodeResult;

fn two_configurations() -> Vec<u8> {
    two_configurations_of(sldprt_with_colliding_sites())
}

const KEYWORDS: &str = r#"<Keywords Name="Bracket">
    <Configuration Name="First" SourceIndex="0"/>
    <Configuration Name="Second" SourceIndex="1"/>
    <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
</Keywords>"#;

fn two_configurations_of(source: Vec<u8>) -> Vec<u8> {
    configurations_of(source, KEYWORDS)
}

fn configurations_of(mut source: Vec<u8>, keywords: &str) -> Vec<u8> {
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        keywords.as_bytes(),
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[]),
    ));
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Second"/></swSolidWorks>"#,
    ));
    source
}

fn ids<'a>(ids: impl IntoIterator<Item = &'a str>) -> BTreeSet<&'a str> {
    ids.into_iter().collect()
}

#[test]
fn the_current_geometry_holds_the_active_configuration_alone() {
    let result = decode(native_envelope_fixture(&two_configurations()));
    let ir = result.ir();
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    let [current] = scope.current.as_slice() else {
        panic!("one current state");
    };
    let [evaluation] = ir.design.evaluations.as_slice() else {
        panic!("one evaluation: {:#?}", ir.design.evaluations);
    };
    let stored = &evaluation.content.as_ref().unwrap().delta.records;
    assert_eq!(stored.bodies.len(), 1);
    assert_eq!(
        ids(ir.geometry.bodies.iter().map(|body| body.id.as_str())),
        ids(current.bodies.iter().map(cadmpeg_ir::ids::BodyId::as_str))
    );
    let geometry = ids(ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .chain(ir.geometry.points.iter().map(|point| point.id.as_str())));
    assert!(stored
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .chain(stored.points.iter().map(|point| point.id.as_str()))
        .all(|id| !geometry.contains(id)));
    let configurations = configuration_read(ir);
    let first = configurations
        .iter()
        .find(|configuration| configuration.name.as_deref() == Some("First"))
        .unwrap();
    assert_eq!(first.bodies, None);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::ConfigIncoherentBodyRefs.kind()));
    assert_valid(&result);
}

/// `source` with an appearance stream; the configurations have the identifiers 4 and 9.
fn with_display_states(source: Vec<u8>, stream: &[u8]) -> Vec<u8> {
    let keywords = KEYWORDS
        .replace("Name=\"First\"", "Name=\"First\" id=\"4\"")
        .replace("Name=\"Second\"", "Name=\"Second\" id=\"9\"");
    let mut source = configurations_of(source, &keywords);
    source.extend(make_block(0x44, "ThirdPtyStore/VisualStates", stream));
    native_envelope_fixture(&source)
}

fn losses_of(result: &EditableDecodeResult, code: SldprtLossCode) -> usize {
    let losses = &result.report().losses;
    losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

fn scope_losses(result: &EditableDecodeResult) -> usize {
    losses_of(result, SldprtLossCode::NativeAppearanceScopeUnresolved)
}

#[test]
fn faces_take_the_colour_of_the_display_state_that_the_active_configuration_shows() {
    let states = &[(2, "<First>_Display State 1"), (3, "Display State-2")];
    let red_and_blue = &[Shown::Rgb([255, 0, 0]), Shown::Rgb([0, 0, 255])];
    for (shown, expected) in [
        ([(4, 2), (9, 3)], [0, 0, 255, 255]),
        ([(4, 3), (9, 2)], [255, 0, 0, 255]),
        ([(9, 3), (4, 2)], [0, 0, 255, 255]),
        ([(4, 2), (9, 2)], [255, 0, 0, 255]),
    ] {
        let stream = VisualStates::new(&shown, states).part(red_and_blue).bytes();
        let result = decode(with_display_states(sldprt_with_colliding_sites(), &stream));
        let faces = &result.ir().geometry.faces;
        assert!(!faces.is_empty());
        for face in faces {
            assert_eq!(
                face.color.map(cadmpeg_ir::topology::Color::to_rgba8),
                Some(expected)
            );
        }
        assert_eq!(scope_losses(&result), 0, "{shown:?}");
        assert_valid(&result);
    }
}

/// A part whose active configuration has one face, with an identity list, on the body 502.
fn sldprt_with_identities() -> Vec<u8> {
    use crate::test_support::parasolid::{
        int_list_attribute, triangle_nodes, BODY_SCHEMA, PARTITION_DESCRIPTION,
    };
    let mut nodes = triangle_nodes();
    let list = [81, 37, 0x6523_4178, 0, 2, 0, 7];
    int_list_attribute(&mut nodes, "FACE_ID_2001", &[9, 9, 1, 1], 1100, 10, &list);
    int_list_attribute(&mut nodes, "ATOM_ID_2001", &[9, 1], 1110, 900, &[502]);
    let partition = parasolid_with_body(PARTITION_DESCRIPTION, BODY_SCHEMA, &nodes.stream_body());
    let mut source = outer_header();
    for (block, name) in [
        (0x20, "Contents/Config-0-Partition"),
        (0x21, "Contents/Config-1-Partition"),
    ] {
        source.extend(make_block(block, name, &partition));
    }
    source
}

#[test]
fn a_face_component_without_an_entry_costs_no_colour_of_another_component() {
    let red = &[Shown::Rgb([255, 0, 0])];
    let body = |stream: VisualStates| stream.part(&[Shown::Nothing]).solid_body(502, red);
    let face = |stream: VisualStates| stream.face([37, 0x6523_4178], [2, 0, 7], &[Shown::Absent]);
    let empty = VisualStates::new(&[(4, 1), (9, 1)], &[(1, "Display State-1")]);
    for empty in [empty.clone(), empty.without_face_end()] {
        for stream in [
            face(empty.clone()).solid_body(502, red),
            face(empty.clone()).part(red),
            face(empty.clone()).face([37, 0x6523_4178], [2, 0, 7], red),
            face(body(empty.clone())),
            face(body(empty.clone())).with_string_count(3),
        ] {
            let result = decode(with_display_states(
                sldprt_with_identities(),
                &stream.bytes(),
            ));
            let [face] = result.ir().geometry.faces.as_slice() else {
                panic!("one face");
            };
            let red = cadmpeg_ir::topology::Color::from_rgba8(255, 0, 0, 255);
            assert_eq!(face.color, Some(red));
            assert_eq!(scope_losses(&result), 0);
            assert_valid(&result);
        }
    }
}

#[test]
fn an_appearance_stream_that_stops_charges_a_loss_with_and_without_a_solid() {
    let part = VisualStates::new(&[(4, 1), (9, 1)], &[(1, "Display State-1")])
        .part(&[Shown::Rgb([255, 0, 0])]);
    let stream = part.clone().feature(36, 10, &[Shown::Rgb([0, 0, 255])]);
    let whole = stream.clone().bytes();
    let part_end = part.bytes().len() - 8;
    let class = b"moVisualProperties_c";
    let declared = memchr::memmem::find(&whole, class).unwrap() + class.len();
    let red = cadmpeg_ir::topology::Color::from_rgba8(255, 0, 0, 255);
    for source in [sldprt_with_colliding_sites(), outer_header()] {
        for (cut, colour, lost) in [
            (declared - class.len(), None, 0),
            (declared, None, 2),
            (part_end, Some(red), 2),
        ] {
            let result = decode(with_display_states(source.clone(), &whole[..cut]));
            let faces = &result.ir().geometry.faces;
            assert!(faces.iter().all(|face| face.color == colour), "{cut}");
            assert_eq!(scope_losses(&result), lost, "{cut}");
            assert_valid(&result);
        }
    }
}

#[test]
fn an_assumed_display_state_and_a_texture_image_are_losses() {
    let red = [255, 0, 0];
    // The active configuration has the identifier 9.
    for (row, shown, expected) in [
        ((9, 1), Shown::Rgb(red), [0, 0]),
        ((5, 1), Shown::Rgb(red), [1, 0]),
        ((9, 1), Shown::Image(red, "teak.jpg"), [0, 1]),
    ] {
        let stream = VisualStates::new(&[row], &[(1, "Display State-1")]);
        let stream = stream.part(&[shown]).bytes();
        let result = decode(with_display_states(sldprt_with_colliding_sites(), &stream));
        let losses = [
            SldprtLossCode::AppearanceDisplayStateAssumed,
            SldprtLossCode::AppearanceTextureNotTransferred,
        ]
        .map(|code| losses_of(&result, code));
        assert_eq!(losses, expected, "{row:?} {shown:?}");
        let faces = &result.ir().geometry.faces;
        assert!(!faces.is_empty());
        let red = Some(cadmpeg_ir::topology::Color::from_rgba8(255, 0, 0, 255));
        assert!(faces.iter().all(|face| face.color == red));
    }
}

#[test]
fn a_row_of_no_configuration_and_no_display_state_is_a_loss() {
    for (rows, losses) in [
        (&[(4, 1), (9, 1)][..], 0),
        (&[(4, 1), (9, 1), (5, 1)], 0),
        (&[(4, 1), (9, 1), (5, 7)], 2),
    ] {
        let stream = VisualStates::new(rows, &[(1, "Display State-1")]);
        let stream = stream.part(&[Shown::Rgb([255, 0, 0])]).bytes();
        let result = decode(with_display_states(sldprt_with_colliding_sites(), &stream));
        assert_eq!(scope_losses(&result), losses, "{rows:?}");
    }
}

#[test]
fn a_written_part_keeps_the_bodies_of_every_configuration() {
    let result = decode(native_envelope_fixture(&two_configurations()));
    let mut written = Vec::new();
    crate::test_support::plan_inherited_write(result.ir(), result.source_fidelity(), &mut written)
        .unwrap();
    let rewritten = decode(written);
    let ir = rewritten.ir();
    let stored = ir
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .map(|content| content.delta.records.bodies.len())
        .collect::<Vec<_>>();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(stored, [1]);
}

#[test]
fn a_display_table_binds_to_the_active_copy_of_a_stored_face() {
    let mut partitions = outer_header();
    for (index, owner) in [(0, 700), (1, 701)] {
        partitions.extend(make_block(
            0x20 + index,
            &format!("Contents/Config-{index}-Partition"),
            &parasolid_with_body(
                "partition body",
                "SCH_SW_33103_11000",
                &triangle_sheet(&[owned_triangle(0, owner, 0.0)]).stream_body(),
            ),
        ));
    }
    let mut source = two_configurations_of(partitions);
    source.extend(make_block(
        0x41,
        "Contents/DisplayLists",
        &display_list_payload(),
    ));
    let result = decode(native_envelope_fixture(&source));
    let ir = result.ir();
    let [body] = ir.geometry.bodies.as_slice() else {
        panic!("one current body: {:#?}", ir.geometry.bodies);
    };
    let [face] = ir.geometry.faces.as_slice() else {
        panic!("one current face");
    };
    let [mesh] = ir.model.tessellations.as_slice() else {
        panic!("one display table: {:#?}", ir.model.tessellations);
    };
    assert_eq!(mesh.of.body(), Some(&body.id));
    assert_eq!(mesh.of.faces(), std::slice::from_ref(&face.id));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::ConfigStatePresentationUnstated.kind()));
    assert_valid(&result);
}

#[test]
fn a_stored_configuration_state_writes_its_partition() {
    let result = decode(native_envelope_fixture(&two_configurations()));
    let ir = result.ir();
    let configurations = configuration_read(ir);
    let first = configurations
        .iter()
        .find(|configuration| configuration.name.as_deref() == Some("First"))
        .unwrap();
    assert_eq!(first.bodies, None);
    let [evaluation] = ir.design.evaluations.as_slice() else {
        panic!("one evaluation");
    };
    let stored = &evaluation.content.as_ref().unwrap().delta.records;
    let sections = crate::writer::configuration_partitions(
        ir,
        &configurations,
        cadmpeg_parasolid::precision::DEFAULT_LINEAR_RESOLUTION,
    )
    .unwrap()
    .sections;
    let section = format!("Contents/Config-{}-Partition", first.source_index.unwrap());
    let (_, payload) = sections
        .iter()
        .find(|(name, _)| *name == section)
        .unwrap_or_else(|| {
            panic!(
                "{section} in {:?}",
                sections.iter().map(|(name, _)| name).collect::<Vec<_>>()
            )
        });
    let mut written = outer_header();
    written.extend(make_block(0x20, &section, payload));
    let reread = decode(written);
    assert_eq!(reread.ir().geometry.bodies.len(), stored.bodies.len());
    assert_eq!(reread.ir().geometry.faces.len(), stored.faces.len());
}

fn write_without_source(
    ir: &cadmpeg_ir::CadIr,
) -> (Vec<cadmpeg_ir::report::loss::LossNote>, Vec<u8>) {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    let mut written = Vec::new();
    let report = crate::SldprtCodec
        .plan(EncodeInput::new(ir, None))
        .unwrap()
        .write_to(&mut written)
        .unwrap();
    (report.losses, written)
}

fn stored_states(ir: &cadmpeg_ir::CadIr) -> Vec<(usize, usize)> {
    ir.design
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .map(|content| {
            let records = &content.delta.records;
            (records.bodies.len(), records.faces.len())
        })
        .collect()
}

fn bodiless_note(losses: &[cadmpeg_ir::report::loss::LossNote]) -> Option<&str> {
    losses
        .iter()
        .find(|loss| {
            loss.code.local_code() == "record.residual-unavailable"
                && loss.message.contains("which hold no body")
        })
        .map(|loss| loss.message.as_str())
}

#[test]
fn a_part_written_without_its_source_holds_the_active_configuration_alone() {
    let result = decode(two_configurations());
    let ir = result.ir();
    let (losses, written) = write_without_source(ir);
    assert!(bodies_omitted(&losses).is_none(), "{losses:#?}");
    let reread = decode(written);
    let back = reread.ir();
    assert_eq!(back.geometry.bodies.len(), ir.geometry.bodies.len());
    assert_eq!(back.geometry.faces.len(), ir.geometry.faces.len());
    assert!(stored_states(back).is_empty());
    let active = ir.design.scopes[0].active_configuration.clone();
    let name = |ir: &cadmpeg_ir::CadIr| {
        ir.design
            .configurations
            .iter()
            .filter(|configuration| {
                Some(&configuration.id) == ir.design.scopes[0].active_configuration.as_ref()
            })
            .filter_map(|configuration| configuration.name.as_ref())
            .map(|name| name.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(name(ir), ["Second"]);
    assert_eq!(name(back), ["Second"]);
    assert_eq!(back.design.configurations.len(), 1);
    for id in ir
        .design
        .configurations
        .iter()
        .map(|configuration| &configuration.id)
        .filter(|id| Some(*id) != active.as_ref())
        .map(ToString::to_string)
    {
        assert!(
            losses.iter().any(|loss| {
                loss.code.local_code() == "writer.design-records-omitted"
                    && loss.message.contains(&id)
            }),
            "{id}: {losses:#?}"
        );
    }
    assert!(!ir.design.evaluations.is_empty());
    assert!(
        losses.iter().any(|loss| {
            loss.code.local_code() == "arena.omitted"
                && loss.message.contains("`design.evaluations`")
        }),
        "{losses:#?}"
    );
}

fn faceless_active_configuration(stored: bool) -> Vec<u8> {
    let mut partitions = outer_header();
    let first = if stored {
        parasolid_with_body(
            "partition body",
            "SCH_SW_33103_11000",
            &triangle_sheet(&[owned_triangle(0, 700, 0.0)]).stream_body(),
        )
    } else {
        let mut empty = parasolid_with_body("partition body", "SCH_SW_33103_11000", &[]);
        empty.extend(parasolid_with_body(
            "deltas body",
            "SCH_SW_33103_11000",
            &[],
        ));
        empty
    };
    partitions.extend(make_block(0x20, "Contents/Config-0-Partition", &first));
    let mut empty = parasolid_with_body("partition body", "SCH_SW_33103_11000", &[]);
    empty.extend(parasolid_with_body(
        "deltas body",
        "SCH_SW_33103_11000",
        &[],
    ));
    partitions.extend(make_block(0x21, "Contents/Config-1-Partition", &empty));
    two_configurations_of(partitions)
}

#[test]
fn a_faceless_active_configuration_is_written_bodiless() {
    for stored in [true, false] {
        let result = decode(faceless_active_configuration(stored));
        let ir = result.ir();
        assert!(ir.geometry.faces.is_empty());
        let (losses, written) = write_without_source(ir);
        let note = bodiless_note(&losses).unwrap_or_else(|| panic!("{losses:#?}"));
        assert!(note.contains("Contents/Config-0-Partition"), "{note}");
        assert!(!note.contains("Contents/Config-1-Partition"), "{note}");
        assert!(
            losses
                .iter()
                .any(|loss| loss.code.local_code() == "output.empty"),
            "{losses:#?}"
        );
        assert!(decode(written).ir().geometry.bodies.is_empty());
    }
}

#[test]
fn every_configuration_written_without_its_source_states_the_written_linear_tolerance() {
    for (source, linear) in [
        (faceless_active_configuration(true), None),
        (two_configurations(), Some(1.0e-7)),
    ] {
        let result = decode(source);
        let mut ir = result.ir().clone();
        if let Some(linear) = linear {
            ir.tolerances.linear = cadmpeg_ir::scalar::PositiveLength::new(linear).unwrap();
        }
        let (losses, written) = write_without_source(&ir);
        assert!(
            !losses
                .iter()
                .any(|loss| loss.code.local_code() == "value.unwritable"
                    && loss.message.contains("tolerances.linear")),
            "{losses:#?}"
        );
        assert_eq!(decode(written).ir().tolerances.linear, ir.tolerances.linear);
    }
}

fn untyped_surface_triangle() -> Vec<u8> {
    triangle_sheet(&[crate::test_support::parasolid::Triangle::at(10, [0.0; 3]).on_surface(999)])
        .stream_body()
}

#[test]
fn an_edit_beside_a_coarser_configuration_patches_the_active_partition() {
    let first = parasolid_with_body(
        "partition body",
        "SCH_SW_33103_11000",
        &triangle_sheet(&[owned_triangle_with_resolution(0, 700, 0.0, 1.0e-6)]).stream_body(),
    );
    let second = parasolid_with_body(
        "partition body",
        "SCH_SW_33103_11000",
        &untyped_surface_triangle(),
    );
    let mut partitions = outer_header();
    partitions.extend(make_block(0x20, "Contents/Config-0-Partition", &first));
    partitions.extend(make_block(0x21, "Contents/Config-1-Partition", &second));
    let mut result = decode(native_envelope_fixture(&two_configurations_of(partitions)));
    assert_eq!(
        Some(result.ir().tolerances.linear),
        cadmpeg_parasolid::precision::linear_precision(1.0e-6)
    );
    {
        let mut ir = result.ir_mut();
        let point = &mut ir.geometry.points[1];
        let at = point.position().get();
        point.set_position(
            cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                at.x + 0.25,
                at.y,
                at.z,
            ))
            .unwrap(),
        );
    }
    let mut written = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        result.ir(),
        result.source_fidelity(),
        &mut written,
    )
    .unwrap();
    let scan = crate::test_support::container::scan(&written);
    let payload = |name: &str| {
        scan.blocks
            .iter()
            .find(|block| block.section.name() == Some(name))
            .map_or_else(|| panic!("{name}"), |block| block.payload.clone())
    };
    assert_eq!(payload("Contents/Config-0-Partition"), first);
    let active = payload("Contents/Config-1-Partition");
    assert_ne!(active, second);
    assert_eq!(active.len(), second.len());
}

fn with_wire_bodies(ir: &cadmpeg_ir::CadIr, current: bool, stored: bool) -> cadmpeg_ir::CadIr {
    use cadmpeg_ir::topology::BodyKind;
    let mut ir = ir.clone();
    if current {
        for body in &mut ir.geometry.bodies {
            body.kind = BodyKind::Wire;
        }
    }
    if stored {
        for content in ir
            .design
            .evaluations
            .iter_mut()
            .filter_map(|evaluation| evaluation.content.as_mut())
        {
            for body in &mut content.delta.records.bodies {
                body.kind = BodyKind::Wire;
            }
        }
    }
    ir
}

fn bodies_omitted(losses: &[cadmpeg_ir::report::loss::LossNote]) -> Option<&str> {
    losses
        .iter()
        .find(|loss| loss.code.local_code() == "writer.bodies-omitted")
        .map(|loss| loss.message.as_str())
}

#[test]
fn a_current_body_the_encoder_cannot_write_is_left_out_with_a_note() {
    let result = decode(two_configurations());
    let ir = with_wire_bodies(result.ir(), true, false);
    let (losses, _) = write_without_source(&ir);
    let note = bodies_omitted(&losses).unwrap_or_else(|| panic!("{losses:#?}"));
    assert!(note.contains(ir.geometry.bodies[0].id.as_str()), "{note}");
}

fn stored_producers() -> Vec<u8> {
    use crate::test_support::history::resolved_feature_classes_with_ids;
    use crate::test_support::parasolid::{int_list_attribute, triangle_nodes};
    let mut stored = triangle_nodes();
    int_list_attribute(
        &mut stored,
        "FACE_ID_2001",
        &[9, 9, 1, 1],
        1100,
        10,
        &[36, 7, 0x6523_4178, 0],
    );
    int_list_attribute(
        &mut stored,
        "LAST_BODY_MODIFYING_FEATURE_ID",
        &[9, 1],
        1120,
        900,
        &[9],
    );
    let stored = stored.stream_body();
    let mut active = triangle_nodes();
    int_list_attribute(
        &mut active,
        "FACE_ID_2001",
        &[9, 9, 1, 1],
        1100,
        10,
        &[36, 7, 0x6523_4179, 0],
    );
    let active = active.stream_body();
    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &stored),
    ));
    source.extend(make_block(
        0x21,
        "Contents/Config-1-Partition",
        &parasolid_with_body("partition body", "SCH_SW_33103_11000", &active),
    ));
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Bracket">
    <Configuration Name="First" SourceIndex="0"/>
    <Configuration Name="Second" SourceIndex="1"/>
    <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
    <Extrusion Name="Cut" Type="CutExtrude" id="9"/>
</Keywords>"#,
    ));
    for lane in 0..2 {
        source.extend(make_block(
            0x44 + lane,
            &format!("Contents/Config-{lane}-ResolvedFeatures"),
            &resolved_feature_classes_with_ids(&[
                ("moExtrusion_c", "Boss", 7),
                ("moExtrusion_c", "Cut", 9),
            ]),
        ));
    }
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Second"/></swSolidWorks>"#,
    ));
    source
}

#[test]
fn a_last_modifying_feature_that_no_face_names_is_named() {
    let result = decode(stored_producers());
    let design = &result.ir().design;
    let mut features = design.features.iter();
    let cut = features.find(|feature| feature.name.as_deref() == Some("Cut"));
    let mut configurations = design.configurations.iter();
    let first = configurations.find(|own| own.name.as_ref().is_some_and(|name| *name == "First"));
    let named = format!("of {} by {}", first.unwrap().id, cut.unwrap().id);
    let losses = &result.report().losses;
    let notes = losses
        .iter()
        .filter(|loss| loss.code.local_code() == "design.body-modifier-unstated")
        .collect::<Vec<_>>();
    let [note] = notes[..] else {
        panic!("one note: {losses:#?}");
    };
    assert!(
        note.message.starts_with("1 bodies") && note.message.ends_with(&named),
        "{note:#?}"
    );
}

#[test]
fn a_face_of_a_stored_state_keeps_the_name_of_its_producer() {
    use cadmpeg_ir::design::names::TopoName;
    let result = decode(stored_producers());
    let design = &result.ir().design;
    let boss = design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap();
    let names = design
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .flat_map(|content| content.delta.names.values().flatten())
        .filter_map(|entry| entry.name.as_ref())
        .collect::<Vec<_>>();
    assert!(
        matches!(names[..], [TopoName::Generated { feature, .. }] if *feature == boss.id),
        "{names:#?}"
    );
}

fn producer_names(ir: &cadmpeg_ir::CadIr) -> [usize; 2] {
    use cadmpeg_ir::design::refs::EntityRef;
    let names = ir.design.names.entries().keys().chain(
        ir.design
            .evaluations
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref())
            .flat_map(|content| content.delta.names.iter())
            .filter(|(_, entry)| entry.is_some())
            .map(|(entity, _)| entity),
    );
    let (mut faces, mut bodies) = (0, 0);
    for entity in names {
        match entity {
            EntityRef::Face(_) => faces += 1,
            EntityRef::Body(_) => bodies += 1,
            _ => {}
        }
    }
    [faces, bodies]
}

#[test]
fn a_part_written_without_its_source_counts_the_outputs_and_names_it_drops() {
    let result = decode(stored_producers());
    let ir = result.ir();
    let [faces, _] = producer_names(ir);
    assert!(faces > 0);
    let (losses, written) = write_without_source(ir);
    let note = losses
        .iter()
        .find(|loss| loss.code.local_code() == "writer.producer-attributes-omitted")
        .unwrap_or_else(|| panic!("{losses:#?}"));
    let named = ir
        .design
        .names
        .entries()
        .keys()
        .filter(|entity| matches!(entity, cadmpeg_ir::design::refs::EntityRef::Face(_)))
        .count();
    assert!(
        note.message.contains(&format!("{named} face name(s)")),
        "{}",
        note.message
    );
    let features = losses
        .iter()
        .find(|loss| loss.code.local_code() == "writer.features-omitted")
        .unwrap_or_else(|| panic!("{losses:#?}"));
    for feature in &ir.design.features {
        assert!(
            features.message.contains(feature.id.as_str()),
            "{}",
            features.message
        );
    }
    let reread = decode(written);
    assert_eq!(producer_names(reread.ir()), [0; 2]);
}

#[test]
fn a_part_written_with_its_partition_charges_no_producer_note() {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    let result = decode(native_envelope_fixture(&stored_producers()));
    let mut written = Vec::new();
    let report = crate::SldprtCodec
        .plan(EncodeInput::new(
            result.ir(),
            Some(result.source_fidelity()),
        ))
        .unwrap()
        .write_to(&mut written)
        .unwrap();
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "writer.producer-attributes-omitted"),
        "{:#?}",
        report.losses
    );
}

#[test]
fn colliding_configuration_sites_name_distinct_given_up_records() {
    let result =
        decode(include_bytes!("../../tests/golden/fixtures/colliding_sites.sldprt").to_vec());
    let held = serde_json::to_string(result.ir()).expect("serialize the document");
    let give_ups = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.message.contains(" given up: "))
        .collect::<Vec<_>>();
    for loss in &give_ups {
        for id in loss
            .message
            .split([' ', ',', '[', ']', ';'])
            .filter(|token| token.starts_with("sldprt:") && token.contains('#'))
        {
            assert!(
                id.contains("@block@"),
                "{id} names no site: {}",
                loss.message
            );
        }
    }
    let named = give_ups
        .iter()
        .filter_map(|loss| loss.message.strip_prefix("record ")?.split(' ').next())
        .collect::<Vec<_>>();
    assert!(named.len() >= 2, "give-ups: {named:?}");
    let distinct = named.iter().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(distinct.len(), named.len(), "give-ups: {named:?}");
    for id in &named {
        assert!(id.contains("@block@"), "{id} names no site");
        assert!(
            !held.contains(&format!("\"{id}\"")),
            "the document holds {id}"
        );
    }
}

#[test]
fn demand_keeps_the_active_partition_and_global_parameters() {
    use crate::SldprtCodec;
    use cadmpeg_core::decode::{DecodeDemand, NativeDemand, Product};
    use cadmpeg_ir::{Codec, DecodeOptions};

    let mut part = sldprt_with_colliding_sites();
    part.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
        <Configuration Name="First" SourceIndex="0"/>
        <Configuration Name="Second" SourceIndex="1"/>
        <Feature Name="Equations" Type="EquationDriven" id="16">
            <Dimension Name="wall">5</Dimension>
        </Feature>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
    </Keywords>"#,
    ));
    part.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Second"/></swSolidWorks>"#,
    ));
    for bytes in [
        native_envelope_fixture(&part),
        faceless_active_configuration(true),
    ] {
        let decode = |demand| {
            SldprtCodec
                .decode(
                    &mut std::io::Cursor::new(&bytes),
                    &DecodeOptions {
                        demand,
                        ..DecodeOptions::default()
                    },
                )
                .unwrap()
        };
        let all = DecodeDemand::everything();
        let full = decode(all);
        let original = full.ir();
        assert!(original.omitted().is_empty());
        assert!(!original.design.evaluations.is_empty());
        let active = original.design.scopes[0]
            .active_configuration
            .as_ref()
            .unwrap();
        let configuration = |ir: &cadmpeg_ir::CadIr| {
            ir.design
                .configurations
                .iter()
                .find(|record| record.id == *active)
                .unwrap()
                .clone()
        };
        let globals = |ir: &cadmpeg_ir::CadIr| {
            ir.design
                .parameters
                .iter()
                .filter(|parameter| parameter.owner.is_none())
                .cloned()
                .collect::<Vec<_>>()
        };
        if !original.geometry.bodies.is_empty() {
            assert_eq!(globals(original).len(), 1);
        }
        let no_history = all.without(Product::ModelingHistory);
        for demand in [
            all.without(Product::StoredStates),
            no_history,
            no_history.with_native(NativeDemand::None),
            all.with_native(NativeDemand::None),
        ] {
            let decoded = decode(demand);
            let ir = decoded.ir();
            let validation = cadmpeg_check::validate::validate_neutral_with_source_fidelity(
                ir,
                decoded.source_fidelity(),
            )
            .unwrap();
            assert!(validation.is_ok(), "{demand:?} {:#?}", validation.findings);
            assert_eq!(ir.geometry, original.geometry);
            assert_eq!(ir.model, original.model);
            assert_eq!(
                ir.design.scopes[0].active_configuration.as_ref(),
                Some(active)
            );
            assert_eq!(configuration(ir), configuration(original));
            assert_eq!(globals(ir), globals(original));
            assert_eq!(
                ir.design.evaluations.is_empty(),
                !demand.wants(Product::StoredStates)
            );
            assert_eq!(
                ir.design.features.is_empty(),
                !demand.wants(Product::ModelingHistory)
            );
            for product in Product::ALL {
                assert_eq!(ir.omitted().contains(product), !demand.wants(product));
            }
            if !demand.wants_native("sldprt") {
                assert!(ir
                    .native
                    .namespace_any("sldprt")
                    .is_none_or(|ns| !ns.arenas().contains_key("feature_histories")));
            }
            if demand.wants(Product::StoredStates) {
                assert_eq!(decoded.report().losses, full.report().losses);
            }
            for loss in &decoded.report().losses {
                assert!(
                    loss.code.local_code() == "demand.not-delivered"
                        || full.report().losses.contains(loss),
                    "{demand:?} {loss:?}"
                );
            }
        }
    }
}
