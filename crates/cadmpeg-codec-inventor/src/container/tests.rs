// SPDX-License-Identifier: Apache-2.0

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, Confidence};

use crate::test_support::test_fixtures::{fixture, primary_envelope_fixture_with_broken_metadata};
use crate::InventorCodec;

use super::{model_filenames, ReferenceModel};

#[test]
fn detects_only_structurally_corroborated_inventor_cfb() {
    let inventor = fixture(true);
    let unrelated = fixture(false);
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &inventor),
        Confidence::High
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &unrelated),
        Confidence::No
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, b"not a compound file"),
        Confidence::No
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &inventor[..400]),
        Confidence::No
    );
}

#[test]
fn a_compound_file_without_the_rse_storage_has_the_wrong_format() {
    let bytes = cadmpeg_test_support::compound::compound_fixture();
    let refused = InventorCodec.inspect(
        &mut std::io::Cursor::new(bytes),
        &cadmpeg_core::decode::InspectOptions::default(),
    );
    assert!(matches!(
        refused,
        Err(cadmpeg_core::CodecError::WrongFormat(_))
    ));
}

#[test]
fn malformed_metadata_inspection_retains_its_declaration() {
    let mut input = std::io::Cursor::new(primary_envelope_fixture_with_broken_metadata());
    let summary = InventorCodec
        .inspect(&mut input, &cadmpeg_core::decode::InspectOptions::default())
        .expect("malformed metadata remains inspectable");
    let entry = summary
        .entries
        .iter()
        .find(|entry| entry.name.ends_with("/Mseg"))
        .expect("metadata stream entry");
    assert_eq!(entry.attributes["meta_marker"], "RSe Meta Stream Version 8");
    assert_eq!(entry.attributes["meta_stream_version"], "8");
    assert!(entry.attributes.contains_key("framing_error"));
}

#[test]
fn a_noncanonical_stream_chain_loss_names_the_stream() {
    let mut bytes = cadmpeg_test_support::compound::compound_fixture();
    let link = 10 * 512 + 8 * 4;
    bytes[link..link + 4].copy_from_slice(&0xdead_beef_u32.to_le_bytes());
    let arena = DecodeArena::new();
    let (setup, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("build the decode context");
    let snapshot = CompoundSnapshot::new(&setup, root).expect("the snapshot builds");
    let losses = super::deviation_losses(&snapshot, &[]);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert!(loss.message.starts_with("Payload: "), "{}", loss.message);
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// `text` in UTF-16LE after its u16 count of code units.
fn counted(text: &str) -> Vec<u8> {
    let count = u16::try_from(text.encode_utf16().count()).expect("test text fits u16");
    [count.to_le_bytes().to_vec(), utf16(text)].concat()
}

/// A model file name of `length` characters, none of which counts the rest.
fn name_of_length(length: usize) -> String {
    format!("{:a<width$}.ipt", "plate", width = length - 4)
}

fn stated(name: &str) -> ReferenceModel {
    ReferenceModel {
        name: name.to_owned(),
        doubt: None,
    }
}

fn cut(name: &str) -> ReferenceModel {
    counting(name, &[])
}

fn counting(name: &str, others: &[&str]) -> ReferenceModel {
    ReferenceModel {
        name: name.to_owned(),
        doubt: Some(
            others
                .iter()
                .map(|other| name.strip_suffix(other).expect("a shorter name").len())
                .collect(),
        ),
    }
}

#[test]
fn a_reference_name_is_in_doubt_only_if_its_bytes_allow_another_start_or_end() {
    let [n31, n35, n47, n48, n49, n58] = [31, 35, 47, 48, 49, 58].map(name_of_length);
    let colon = 58_u16.to_le_bytes().to_vec();
    let value = 50_u32.to_le_bytes().to_vec();
    let cases: Vec<(Vec<u8>, Vec<Option<ReferenceModel>>)> = vec![
        // No path can hold the units beside the name.
        (counted("part.ipt"), vec![Some(stated("part.ipt"))]),
        (utf16("\0part.ipt\0"), vec![Some(stated("part.ipt"))]),
        (utf16("\"part.ipt|"), vec![Some(stated("part.ipt"))]),
        (utf16("\u{1f}  part.ipt  "), vec![Some(stated("part.ipt"))]),
        (b"\x08part.ipt\0".to_vec(), vec![Some(stated("part.ipt"))]),
        // A letter, or a character that the search does not take, is beside it.
        (counted("Gehäuse.ipt"), vec![Some(cut("use.ipt"))]),
        (counted("Gehäuse .ipt"), vec![Some(cut("use .ipt"))]),
        (counted("Gehä use.ipt"), vec![Some(cut("use.ipt"))]),
        (counted("gear-𝛼2.ipt"), vec![Some(cut("2.ipt"))]),
        (counted("R&D.iam"), vec![Some(cut("D.iam"))]),
        (utf16("part.ipt\u{cccd}"), vec![Some(cut("part.ipt"))]),
        (
            "Gehäuse.ipt".as_bytes().to_vec(),
            vec![Some(cut("use.ipt"))],
        ),
        (counted(&n35), vec![Some(cut(&n35))]),
        // The cut leaves the extension alone.
        (counted("Gehäuseä.ipt"), vec![None]),
        (counted("筐体 .IAM"), vec![None]),
        (utf16("\0.ipt\0"), vec![]),
        (utf16("\0.iptä"), vec![]),
        // `1` is 49.
        (
            counted(&n49),
            vec![Some(counting(&format!("1{n49}"), &[&n49]))],
        ),
        (
            [utf16("Part1"), counted(&n49)].concat(),
            vec![Some(counting(&format!("Part11{n49}"), &[&n49]))],
        ),
        (
            utf16(&format!("1{n48} ")),
            vec![Some(counting(&format!("1{n48}"), &[&n48]))],
        ),
        (
            utf16(&format!("1{n48}\0")),
            vec![Some(counting(&format!("1{n48}"), &[&n48]))],
        ),
        (
            format!("1{n49}").into_bytes(),
            vec![Some(counting(&format!("1{n49}"), &[&n49]))],
        ),
        (
            utf16(&format!("1{n48}")),
            vec![Some(stated(&format!("1{n48}")))],
        ),
        // The readings have no outer spaces. A space is 32.
        (
            counted(&format!("  {n47}")),
            vec![Some(counting(&format!("1  {n47}"), &[&n47]))],
        ),
        (
            utf16(&format!("a  {n31}\0")),
            vec![Some(counting(&format!("a  {n31}"), &[&n31]))],
        ),
        (counted("part.ipt:1"), vec![]),
        // `2` is 50, the low unit of the u32 value after the text.
        ([counted("part.ipt"), value.clone()].concat(), vec![None]),
        ([counted("Gehäuse.ipt"), value.clone()].concat(), vec![None]),
        ([counted("筐体.ipt"), value.clone()].concat(), vec![None]),
        ([counted("part.ipt:1"), value.clone()].concat(), vec![]),
        ([counted("筐体.ipt:1"), value].concat(), vec![]),
        // `:` is 58. Before a digit it starts the number of an occurrence label.
        ([counted("part.ipt"), colon.clone()].concat(), vec![None]),
        ([counted("筐体.ipt"), colon.clone()].concat(), vec![None]),
        (
            [counted("part.ipt"), counted(&n58)].concat(),
            vec![None, Some(counting(&format!("part.ipt:{n58}"), &[&n58]))],
        ),
        ([counted("part.ipt:1"), colon].concat(), vec![]),
        (
            [counted("part.ipt"), counted(&n49)].concat(),
            vec![None, Some(counting(&format!("part.ipt1{n49}"), &[&n49]))],
        ),
    ];
    for (bytes, expected) in cases {
        for offset in 0..2 {
            let bytes = [vec![0; offset], bytes.clone()].concat();
            let found: Vec<_> = model_filenames(&bytes).collect();
            assert_eq!(found, expected, "{bytes:x?}");
        }
    }
}

/// `1` is 49, `0` is 48, and `(` is 40.
#[test]
fn each_count_in_a_reference_name_gives_a_reading() {
    let inner = format!("{:a<36}.ipt", "");
    let after_zero = format!("plateaa({inner}");
    let name = format!("0{after_zero}");
    assert_eq!([name.len(), after_zero.len(), inner.len()], [49, 48, 40]);
    let found: Vec<_> = model_filenames(&counted(&name)).collect();
    let readings = [&*name, &*after_zero, &*inner];
    assert_eq!(found, [Some(counting(&format!("1{name}"), &readings))]);
}

/// The search takes each longest run of ASCII path characters, without outer
/// spaces, that ends as a model file name.
#[test]
fn a_doubt_does_not_change_the_names_of_a_reference_stream() {
    let path_character = |ch: char| ch.is_ascii_alphanumeric() || r"_-./\: ()".contains(ch);
    let pieces = [
        "part.ipt",
        "Gehäuse.IAM",
        "1",
        "#",
        " ",
        "\0",
        "ä",
        ".idw",
        r"C:\a b\",
        "x.ipn",
        "(2)",
        "&",
        "\u{cccd}",
        "\u{9}",
        ":1",
        "a.ipt.bak",
    ];
    let extensions = [".ipt", ".iam", ".ipn", ".idw"];
    for first in pieces {
        for second in pieces {
            for third in pieces {
                let text = [first, second, third].concat();
                let expected: Vec<&str> = text
                    .split(|ch| !path_character(ch))
                    .map(|run| run.trim_matches(' '))
                    .filter(|run| {
                        let stem = run.len().saturating_sub(4);
                        stem > 0 && extensions.contains(&run[stem..].to_lowercase().as_str())
                    })
                    .collect();
                let bytes = utf16(&text);
                let found: Vec<_> = model_filenames(&bytes).flatten().collect();
                let names: Vec<&str> = found.iter().map(|model| model.name.as_str()).collect();
                assert_eq!(names, expected, "{text:?}");
            }
        }
    }
}
