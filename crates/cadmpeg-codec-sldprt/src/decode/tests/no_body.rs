// SPDX-License-Identifier: Apache-2.0
//! The note that the active configuration's body section states no body.

use std::io::{Cursor, Write as _};

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::report::Severity;
use cadmpeg_parasolid::test_support::sequence::F::{I, L, P};
use cadmpeg_parasolid::test_support::{owned_deltas, test_pmarks};

use crate::loss::SldprtLossCode;
use crate::test_support::container::{make_block, outer_header};
use crate::test_support::parasolid::sequence::direct_sequence_of;
use crate::test_support::parasolid::{
    parasolid_with_body, triangle_body, BODY_SCHEMA, PARTITION_DESCRIPTION, PLAIN_DESCRIPTION,
};
use crate::SldprtCodec;

const FIRST: &str = "Contents/Config-0-Partition";
const SECOND: &str = "Contents/Config-1-Partition";

/// A partition of its WORLD node alone.
fn empty_partition() -> Vec<u8> {
    empty_partition_of("SCH_999_13006")
}

fn empty_partition_of(schema: &str) -> Vec<u8> {
    let mut world = vec![P(1); 7];
    world.extend([L(true), P(1), I(1), I(1)]);
    direct_sequence_of(schema, &[(101, 2, world)]).0
}

fn empty_deltas() -> Vec<u8> {
    test_pmarks::complete(test_pmarks::prefix(1))
}

/// A chained section of one frame that holds `stream`. Its length field states
/// `excess` bytes more than the section holds.
fn chained(stream: &[u8], excess: u32) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(stream).unwrap();
    let member = encoder.finish().unwrap();
    let length = |bytes: &[u8]| u32::try_from(bytes.len()).unwrap();
    let mut chain = crate::layout::zlb_wrapper_header::MAGIC_VALUE.to_vec();
    chain.extend(length(stream).to_le_bytes());
    chain.extend(length(&member).to_le_bytes());
    chain.extend(member);
    let mut section = (length(&chain) + excess).to_le_bytes().to_vec();
    section.extend(chain);
    section
}

fn solid_partition() -> Vec<u8> {
    parasolid_with_body(PARTITION_DESCRIPTION, BODY_SCHEMA, &triangle_body())
}

/// The manifest of the configurations `First` and `Second`, of which `active`
/// names the active ones.
fn manifest(active: [bool; 2]) -> Vec<u8> {
    let recent = active.map(|active| if active { "YES" } else { "NO" });
    let xml = format!(
        r#"<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema"><swModel id="2" swConfigurationName="First" swConfigurationId="0"/><swModel id="9" swConfigurationName="Second" swConfigurationId="1"/><swConfiguration id="1" swName="First" swID="0" swModelRef="2" swMostRecentConfiguration="{}" swConfigurationNeedsUpdate="NO"/><swConfiguration id="8" swName="Second" swID="1" swModelRef="9" swMostRecentConfiguration="{}" swConfigurationNeedsUpdate="NO"/></swSolidWorks>"#,
        recent[0], recent[1]
    );
    make_block(0x43, "Contents/Features", xml.as_bytes())
}

fn part(active: [bool; 2], sections: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut source = outer_header();
    for (name, payload) in sections {
        source.extend(make_block(0x20, name, payload));
    }
    source.extend(manifest(active));
    source
}

fn decode(source: Vec<u8>) -> DecodeResult {
    SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap()
}

fn notes(decoded: &DecodeResult) -> Vec<Severity> {
    let code = SldprtLossCode::GeometryNoBodyStated.kind();
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.severity)
        .collect()
}

fn active_part_notes(sections: &[(&str, Vec<u8>)]) -> Vec<Severity> {
    notes(&decode(part([true, false], sections)))
}

#[test]
fn an_empty_partition_states_no_body() {
    let decoded = decode(part([true, false], &[(FIRST, empty_partition())]));
    assert_eq!(notes(&decoded), [Severity::Info]);
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded.report().geometry_transferred());
}

#[test]
fn an_empty_partition_with_empty_deltas_states_no_body() {
    let one_section = [empty_partition(), empty_deltas()].concat();
    assert_eq!(active_part_notes(&[(FIRST, one_section)]), [Severity::Info]);
}

#[test]
fn a_stream_that_ends_early_states_nothing() {
    let partition = empty_partition();
    let deltas = empty_deltas();
    let cut = |stream: &[u8]| stream[..stream.len() - 4].to_vec();
    for section in [
        cut(&partition),
        [cut(&partition), deltas.clone()].concat(),
        [partition, cut(&deltas)].concat(),
    ] {
        assert!(active_part_notes(&[(FIRST, section)]).is_empty());
    }
}

#[test]
fn a_chained_section_that_gives_no_stream_withholds_the_note() {
    let sections = |excess| {
        [
            chained(&empty_partition(), 0),
            chained(&empty_deltas(), excess),
        ]
        .concat()
    };
    assert_eq!(active_part_notes(&[(FIRST, sections(0))]), [Severity::Info]);
    assert!(active_part_notes(&[(FIRST, sections(9))]).is_empty());

    let beside_a_direct_stream = [empty_partition(), chained(&empty_deltas(), 0)].concat();
    assert!(active_part_notes(&[(FIRST, beside_a_direct_stream)]).is_empty());
}

#[test]
fn a_partition_under_assumed_field_lists_states_nothing() {
    let partition = empty_partition_of("SCH_999_16100");
    assert!(cadmpeg_parasolid::records::PrimaryRecords::states_no_body(&partition).unwrap());
    assert!(active_part_notes(&[(FIRST, partition)]).is_empty());
}

#[test]
fn deltas_that_name_a_body_state_nothing() {
    let deltas = test_pmarks::complete(owned_deltas::body_stream(36));
    let section = [empty_partition(), deltas].concat();
    assert!(active_part_notes(&[(FIRST, section)]).is_empty());
}

#[test]
fn the_deltas_section_of_the_active_configuration_is_read_too() {
    let deltas = empty_deltas();
    let cut = deltas[..deltas.len() - 4].to_vec();
    let sections = |deltas| {
        [
            (FIRST, empty_partition()),
            ("Contents/Config-0-Deltas", deltas),
        ]
    };
    assert_eq!(active_part_notes(&sections(deltas)), [Severity::Info]);
    assert!(active_part_notes(&sections(cut)).is_empty());
}

#[test]
fn an_imported_body_beside_an_empty_partition_withholds_the_note() {
    let stream = parasolid_with_body(PLAIN_DESCRIPTION, BODY_SCHEMA, &triangle_body());
    for name in [
        "Config-0-FeatureBodies/LocalBodies",
        "Config-1-FeatureBodies/LocalBodies",
        "Contents/Config-0-LocalBodies",
    ] {
        let sections = [(FIRST, empty_partition()), (name, stream.clone())];
        assert!(active_part_notes(&sections).is_empty(), "{name}");
    }
}

#[test]
fn an_empty_list_of_imported_bodies_keeps_the_note() {
    let sections = [
        (FIRST, empty_partition()),
        ("Config-0-FeatureBodies/LocalBodies", vec![0; 4]),
    ];
    assert_eq!(active_part_notes(&sections), [Severity::Info]);
}

#[test]
fn a_body_in_the_active_partition_withholds_the_note() {
    assert!(active_part_notes(&[(FIRST, solid_partition())]).is_empty());
}

#[test]
fn an_inactive_configuration_does_not_state_that_the_part_has_no_body() {
    let sections = [(FIRST, solid_partition()), (SECOND, empty_partition())];
    let decoded = decode(part([true, false], &sections));
    assert!(notes(&decoded).is_empty());
    assert!(!decoded.ir().geometry.bodies.is_empty());
}

#[test]
fn an_unresolved_active_configuration_states_nothing() {
    for active in [[false, false], [true, true]] {
        let source = part(active, &[(FIRST, empty_partition())]);
        assert!(notes(&decode(source)).is_empty(), "{active:?}");
    }
    let mut unnamed = outer_header();
    unnamed.extend(make_block(0x20, FIRST, &empty_partition()));
    assert!(notes(&decode(unnamed)).is_empty());
}

#[test]
fn a_given_up_section_withholds_the_note() {
    let mut source = part([true, false], &[(FIRST, empty_partition())]);
    let mut damaged = make_block(0x21, SECOND, &solid_partition());
    damaged[crate::layout::block_frame_header::CRC32] ^= 0xff;
    source.extend(damaged);
    assert!(notes(&decode(source)).is_empty());
}

#[test]
fn an_assembly_does_not_take_the_note() {
    const TREE: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema" swVersion="17000">
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="9" swDocType="PART" swPath="C:\work\Pin.SLDPRT"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swName="Pin" swConfigurationName="First" swFileRef="9"/>
  <swModel id="2" swName="Top" swConfigurationName="First" swFileRef="3">
   <swReference id="4" swName="Pin" swReferenceNumber="1" swModelRef="8" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0.003 0 0 1"/>
  </swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="First" swMostRecentConfiguration="YES" swModelRef="2"/>
 </swConfigurationList>
</swSolidWorks>"#;
    let mut source = part([true, false], &[(FIRST, empty_partition())]);
    source.extend(make_block(0x43, "swXmlContents/COMPINSTANCETREE", TREE));
    assert!(notes(&decode(source)).is_empty());
}
