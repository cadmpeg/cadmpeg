// SPDX-License-Identifier: Apache-2.0
//! The current geometry of a part holds the active configuration's bodies;
//! the bodies another configuration stores are its evaluation's.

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

/// Two configurations, each with its own one-triangle partition; `Second`,
/// whose partition is `Config-1-Partition`, is active.
fn two_configurations() -> Vec<u8> {
    two_configurations_of(sldprt_with_colliding_sites())
}

/// The two configurations of [`two_configurations`] over the partitions
/// that `source` holds.
fn two_configurations_of(mut source: Vec<u8>) -> Vec<u8> {
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Bracket">
    <Configuration Name="First" SourceIndex="0"/>
    <Configuration Name="Second" SourceIndex="1"/>
    <Extrusion Name="Boss" Type="BossExtrude" id="7"/>
</Keywords>"#,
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

fn configuration_read(
    ir: &cadmpeg_ir::CadIr,
) -> Vec<crate::design_read::configurations::Configuration> {
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut configurations =
        crate::design_read::configurations::read(&native.feature_histories).unwrap();
    let active = ir.design.scopes[0].active_configuration.as_ref().unwrap();
    let current = configurations
        .iter_mut()
        .find(|configuration| &configuration.id == active)
        .unwrap();
    current.active = true;
    current.bodies = Some(
        ir.geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap(),
    );
    configurations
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

/// The display table of a face that the active configuration's partition and
/// the other configuration's partition both hold, at the same place, binds to
/// the active body: the display tables are the active configuration's.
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

/// A configuration whose body list its evaluation holds writes its own
/// partition from that evaluation's records. A write with no retained or
/// patched partition reaches it; the write tests below take that path.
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
        (
            0.001,
            cadmpeg_parasolid::precision::DEFAULT_LINEAR_RESOLUTION,
        ),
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

/// The losses of a write of `ir` with no retained source, and the bytes.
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

/// The body and face counts of each state the design stores.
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

/// The message of the write's note on the partitions it writes with no body.
fn bodiless_note(losses: &[cadmpeg_ir::report::loss::LossNote]) -> Option<&str> {
    losses
        .iter()
        .find(|loss| {
            loss.code.local_code() == "record.residual-unavailable"
                && loss.message.contains("which hold no body")
        })
        .map(|loss| loss.message.as_str())
}

/// A part written with no retained source holds one configuration, the
/// active one with its bodies; the loss of the design records names the other
/// configuration and the state it stores.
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
        .chain(
            ir.design
                .evaluations
                .iter()
                .map(|evaluation| evaluation.id.to_string()),
        )
    {
        assert!(
            losses.iter().any(|loss| {
                loss.code.local_code() == "writer.design-records-omitted"
                    && loss.message.contains(&id)
            }),
            "{id}: {losses:#?}"
        );
    }
}

/// The two configurations of [`two_configurations`], with the partition of
/// the active one, `Second`, an empty partition/deltas model; `stored`
/// gives `First` a one-triangle body, else an empty model too.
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

/// Where the active configuration holds no face, the one partition a write
/// with no retained source writes holds no body, whatever another
/// configuration stores.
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

/// A part written without its source reads back at the linear tolerance it
/// was written with, also where a configuration other than the active one
/// stores the bodies.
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

/// A one-face body whose surface reference names no carrier, so the decode
/// holds an untyped surface and a write of an edit patches its partition.
fn untyped_surface_triangle() -> Vec<u8> {
    triangle_sheet(&[crate::test_support::parasolid::Triangle::at(10, [0.0; 3]).on_surface(999)])
        .stream_body()
}

/// An edit of the active configuration beside a configuration whose bodies
/// store a coarser `res_linear` patches the active partition in place and
/// keeps the other partition.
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
    let mut result = decode(two_configurations_of(partitions));
    assert_eq!(
        Some(result.ir().tolerances.linear),
        cadmpeg_parasolid::precision::linear_precision(1.0e-6)
    );
    {
        let mut ir = result.ir_mut();
        let point = &mut ir.geometry.points[1];
        let at = point.position().get();
        point.set_position(
            cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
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

/// `ir` with its current bodies, its stored bodies, or both made wire bodies,
/// which the partition encoder cannot write as a solid lump.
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

/// The message of the write's note on the bodies it cannot encode.
fn bodies_omitted(losses: &[cadmpeg_ir::report::loss::LossNote]) -> Option<&str> {
    losses
        .iter()
        .find(|loss| loss.code.local_code() == "writer.bodies-omitted")
        .map(|loss| loss.message.as_str())
}

/// A body the encoder cannot write is left out with a note.
#[test]
fn a_current_body_the_encoder_cannot_write_is_left_out_with_a_note() {
    let result = decode(two_configurations());
    let ir = with_wire_bodies(result.ir(), true, false);
    let (losses, _) = write_without_source(&ir);
    let note = bodies_omitted(&losses).unwrap_or_else(|| panic!("{losses:#?}"));
    assert!(note.contains(ir.geometry.bodies[0].id.as_str()), "{note}");
}

/// Two configurations: `First`, not active, whose partition holds a triangle
/// whose face names `Boss` as its producer in `FACE_ID_2001`, and whose body
/// names `Cut` as the last feature that modified it; and `Second`, active, with a triangle of its own whose face names `Boss`.
/// Both lanes list `Boss` and `Cut`.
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

/// The last feature that modified a body of a stored state, which no name of
/// its faces states, is named with its configuration.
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

/// A face of a stored state keeps the name that gives its producer, in the
/// evaluation of its configuration.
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

/// The face and body names of the current state and stored states of `ir`.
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

/// A write with no retained source generates a partition without the
/// attributes the face and body names are read from. Its note counts what the
/// document states of them, the features that produced them are named, and
/// the written part reads back with none of them.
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

/// A write that keeps the source's partition writes no generated partition,
/// and charges no such note.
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
            let validation =
                cadmpeg_ir::validate_neutral_with_source_fidelity(ir, decoded.source_fidelity())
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
