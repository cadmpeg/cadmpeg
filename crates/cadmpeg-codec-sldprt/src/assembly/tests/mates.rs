// SPDX-License-Identifier: Apache-2.0

use super::{codes, named_block, projection_of, synthetic_scan, tree};
use crate::assembly::AssemblyProjection;
use crate::container::Block;
use crate::loss::SldprtLossCode;
use crate::test_support::cstring;
use cadmpeg_ir::report::loss::LossNote;

/// A one-mate list: a coincident mate between the instances `Sub-1` and
/// `Sub-2` of an assembly with another name.
fn mate_list() -> Vec<u8> {
    let mut bytes = vec![0xc8, 0, 0, 0, 1, 0, 0xff, 0xff, 1, 0, 16, 0];
    bytes.extend(b"moMateCoincident");
    bytes.extend([0x06, 0x80]);
    bytes.extend(cstring("Coincident1"));
    let mut tail = [0; 163];
    tail[7] = 0x40;
    tail[8] = 30;
    bytes.extend(tail);
    bytes.extend([1, 0, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(cstring("Sub-1@Earlier"));
    bytes.extend(cstring("Sub-2@Earlier"));
    bytes
}

/// The projection of the assembly document that holds the component tree and `blocks`.
fn tree_and<const N: usize>(blocks: [Block; N]) -> AssemblyProjection {
    let tree = named_block(crate::assembly::TREE_SECTION, tree().into_bytes());
    projection_of(&synthetic_scan(
        std::iter::once(tree).chain(blocks).collect(),
        Vec::new(),
    ))
}

/// The losses of `losses` that have the code `code`.
fn losses_of(losses: &[LossNote], code: SldprtLossCode) -> Vec<&LossNote> {
    losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .collect()
}

#[test]
fn mate_records_are_native_records_that_name_root_occurrences() {
    let projection = tree_and([
        named_block("Contents/Config-0-MatesList", mate_list()),
        named_block("Contents/Config-0-MatesList__ZLB", mate_list()),
    ]);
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
fn the_mates_of_a_list_that_is_not_walked_are_joint_features_that_name_their_components() {
    let projection = tree_and([named_block("Contents/Config-0-MatesList", mate_list())]);
    let [joint] = projection.joints() else {
        panic!("one joint feature");
    };
    assert_eq!(joint.name.as_deref(), Some("Coincident1"));
    assert_eq!(
        joint
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(projection.mates()[0].id.as_str())
    );
    assert!(matches!(
        joint.definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
    ));
    assert!(codes(&projection).contains(
        &SldprtLossCode::AssemblyMateConnectorUnresolved
            .kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn a_read_dimension_flip_names_its_assumption() {
    let mut list = mate_list();
    // The same record as a distance mate, with its flip word and close.
    let class = b"moMateDistanceDim_c";
    list.splice(10..28, [19, 0].into_iter().chain(*class));
    list.extend([1, 0, 1, 0, 3, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]);
    let projection = tree_and([named_block("Contents/Config-0-MatesList", list)]);
    assert_eq!(projection.mates()[0].dimension_flip, Some(false));
    assert!(codes(&projection).contains(
        &SldprtLossCode::AssemblyMateFlipAssumed
            .kind()
            .local_code()
            .to_string()
    ));
}

/// The losses of a one-mate list whose mate record has class `class`.
fn mate_class_losses(class: &str) -> Vec<LossNote> {
    let mut list = mate_list();
    let length = u8::try_from(class.len()).expect("short class name");
    list.splice(10..28, [length, 0].into_iter().chain(class.bytes()));
    let projection = tree_and([named_block("Contents/Config-0-MatesList", list)]);
    assert_eq!(projection.joints().len(), 1, "{class}");
    projection.losses().to_vec()
}

#[test]
fn a_limit_mate_charges_its_unread_bounds() {
    for (class, bounds) in [
        ("moMateLimitDistanceDim_c", "distance limits"),
        ("moMateLimitPlanarAngleDim_c", "angle limits"),
    ] {
        let losses = mate_class_losses(class);
        let [loss] = losses_of(&losses, SldprtLossCode::AssemblyMateLimitsUnread)[..] else {
            panic!("one limits loss for {class}");
        };
        assert!(
            loss.message.contains(&format!("Coincident1 ({bounds})")),
            "{}",
            loss.message
        );
        assert!(!losses
            .iter()
            .any(|loss| loss.code == SldprtLossCode::AssemblyMateValueUnread.kind()));
    }
}

#[test]
fn a_width_mate_charges_its_assumed_reading() {
    let losses = mate_class_losses("moMateWidth");
    let [loss] = losses_of(&losses, SldprtLossCode::AssemblyMateReadingAssumed)[..] else {
        panic!("one reading loss");
    };
    assert!(
        loss.message.starts_with(
            "1 joint feature(s) apply an assumed reading of their mate: `Coincident1 (the first \
             two mated entities are the width faces"
        ),
        "{}",
        loss.message
    );
}

#[test]
fn a_gear_mate_charges_its_unread_ratio() {
    let losses = mate_class_losses("moMateGearDim_c");
    let [loss] = losses_of(&losses, SldprtLossCode::AssemblyMateValueUnread)[..] else {
        panic!("one value loss");
    };
    assert!(
        loss.message.contains("Coincident1 (gear ratio)"),
        "{}",
        loss.message
    );
    assert!(!losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::AssemblyMateLimitsUnread.kind()));
}

#[test]
fn a_further_differing_mate_list_of_one_configuration_is_reported() {
    let mut other = mate_list();
    other.push(0);
    let projection = tree_and([
        named_block("Contents/Config-0-MatesList", mate_list()),
        named_block("Contents/Config-0-MatesList__ZLB", other),
    ]);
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
    let projection = tree_and([
        named_block("ImportedComp/Pin.SLDPRT", vec![0]),
        named_block(
            "Contents/Config-0-MatesList",
            b"\0\0\0\0\0\0moMateCoincident".to_vec(),
        ),
    ]);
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
    let projection = tree_and([named_block("contents\\config-0-mateslist", vec![0; 6])]);
    assert!(!codes(&projection).contains(
        &SldprtLossCode::AssemblyMatesNotTransferred
            .kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn demand_keeps_the_joint_and_its_native_reference() {
    use crate::test_support::container::{make_block, outer_header};
    use crate::SldprtCodec;
    use cadmpeg_core::decode::{DecodeDemand, NativeDemand, Product};
    use cadmpeg_ir::{Codec, DecodeOptions};

    let mut bytes = outer_header();
    bytes.extend(make_block(
        0x43,
        crate::assembly::TREE_SECTION,
        tree().as_bytes(),
    ));
    bytes.extend(make_block(
        0x43,
        "Contents/Config-0-MatesList",
        &mate_list(),
    ));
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
    assert!(matches!(
        full.ir().design.features[0].definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
    ));
    let no_history = all.without(Product::ModelingHistory);
    for demand in [
        all.without(Product::StoredStates),
        no_history,
        no_history.with_native(NativeDemand::None),
    ] {
        let result = decode(demand);
        let ir = result.ir();
        assert!(ir.omitted().is_empty());
        assert_eq!(ir.geometry, full.ir().geometry);
        assert_eq!(ir.model, full.ir().model);
        assert_eq!(ir.design, full.ir().design);
        assert_eq!(result.report().losses, full.report().losses);
        let validation =
            cadmpeg_ir::validate_neutral_with_source_fidelity(ir, result.source_fidelity())
                .unwrap();
        assert!(validation.is_ok(), "{:#?}", validation.findings);
    }
}
