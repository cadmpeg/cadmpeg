// SPDX-License-Identifier: Apache-2.0

use super::{codes, ctx, named_block, synthetic_scan, tree};
use crate::loss::SldprtLossCode;

/// A one-mate list: a coincident mate between the instances `Sub-1` and
/// `Sub-2` of an assembly with another name.
fn mate_list() -> Vec<u8> {
    let framed = |text: &str| {
        let mut bytes = vec![0xff, 0xfe, 0xff, u8::try_from(text.len()).expect("short")];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    };
    let mut bytes = vec![0xc8, 0, 0, 0, 1, 0, 0xff, 0xff, 1, 0, 16, 0];
    bytes.extend(b"moMateCoincident");
    bytes.extend([0x06, 0x80]);
    bytes.extend(framed("Coincident1"));
    let mut tail = [0; 163];
    tail[7] = 0x40;
    tail[8] = 30;
    bytes.extend(tail);
    bytes.extend([1, 0, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(framed("Sub-1@Earlier"));
    bytes.extend(framed("Sub-2@Earlier"));
    bytes
}

#[test]
fn mate_records_are_native_records_that_name_root_occurrences() {
    let scan = synthetic_scan(
        vec![
            named_block(crate::assembly::TREE_SECTION, tree().into_bytes()),
            named_block("Contents/Config-0-MatesList", mate_list()),
            named_block("Contents/Config-0-MatesList__ZLB", mate_list()),
        ],
        Vec::new(),
    );
    let projection = crate::assembly::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    let [mate] = projection.mates() else {
        panic!("one mate record");
    };
    assert_eq!(mate.configuration, 0);
    assert_eq!(mate.name, "Coincident1");
    assert_eq!(
        mate.components
            .iter()
            .map(|component| component
                .occurrence
                .as_ref()
                .map(cadmpeg_ir::ids::OccurrenceId::as_str))
            .collect::<Vec<_>>(),
        [
            Some("sldprt:assembly:occurrence#4"),
            Some("sldprt:assembly:occurrence#7"),
        ]
    );
    let codes = codes(&projection);
    let code = |code: SldprtLossCode| code.kind().local_code().to_string();
    assert!(codes.contains(&code(SldprtLossCode::AssemblyMatesNotTransferred)));
    assert!(!codes.contains(&code(SldprtLossCode::AssemblyMateUnread)));
}

#[test]
fn a_read_dimension_flip_names_its_assumption() {
    let mut list = mate_list();
    // The same record as a distance mate, with its flip word and close.
    let class = b"moMateDistanceDim_c";
    list.splice(10..28, [19, 0].into_iter().chain(*class));
    list.extend([1, 0, 1, 0, 3, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]);
    let scan = synthetic_scan(
        vec![
            named_block(crate::assembly::TREE_SECTION, tree().into_bytes()),
            named_block("Contents/Config-0-MatesList", list),
        ],
        Vec::new(),
    );
    let projection = crate::assembly::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert_eq!(projection.mates()[0].dimension_flip, Some(false));
    assert!(codes(&projection).contains(
        &SldprtLossCode::AssemblyMateFlipAssumed
            .kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn a_further_differing_mate_list_of_one_configuration_is_reported() {
    let mut other = mate_list();
    other.push(0);
    let scan = synthetic_scan(
        vec![
            named_block(crate::assembly::TREE_SECTION, tree().into_bytes()),
            named_block("Contents/Config-0-MatesList", mate_list()),
            named_block("Contents/Config-0-MatesList__ZLB", other),
        ],
        Vec::new(),
    );
    let projection = crate::assembly::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert_eq!(projection.mates().len(), 1);
    assert!(codes(&projection).contains(
        &SldprtLossCode::AssemblyMateUnread
            .kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn embedded_documents_and_mate_lists_are_reported_as_not_transferred() {
    let scan = synthetic_scan(
        vec![
            named_block(crate::assembly::TREE_SECTION, tree().into_bytes()),
            named_block("ImportedComp/Pin.SLDPRT", vec![0]),
            named_block(
                "Contents/Config-0-MatesList",
                b"\0\0\0\0\0\0moMateCoincident".to_vec(),
            ),
        ],
        Vec::new(),
    );
    let projection = crate::assembly::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert_eq!(projection.occurrences().len(), 5);
    let codes = codes(&projection);
    for code in [
        SldprtLossCode::AssemblyEmbeddedDocumentsNotTransferred,
        SldprtLossCode::AssemblyMatesNotTransferred,
    ] {
        assert!(codes.contains(&code.kind().local_code().to_string()));
    }
}

#[test]
fn a_mate_list_without_a_mate_class_makes_an_assembly_without_a_mates_loss() {
    let scan = synthetic_scan(
        vec![
            named_block(crate::assembly::TREE_SECTION, tree().into_bytes()),
            named_block("contents\\config-0-mateslist", vec![0; 6]),
        ],
        Vec::new(),
    );
    let projection = crate::assembly::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert!(!codes(&projection).contains(
        &SldprtLossCode::AssemblyMatesNotTransferred
            .kind()
            .local_code()
            .to_string()
    ));
}
