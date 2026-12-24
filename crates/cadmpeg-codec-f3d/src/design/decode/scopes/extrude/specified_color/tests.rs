// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::bytes::lp_utf16_bytes;
use crate::design::decode::scopes::extrude::{
    decoded_prologue_losses, exact_extrude_prologue, exact_typed_extrude_prologue,
    extrude_prologue_loss,
};
use crate::layout::current_extrude_operation_fields as fields;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue,
};

const REFERENCE_COUNT: usize = 340;
/// Offset of the block in the scope.
const BLOCK: usize = 20;

/// The property block with the `SpecifiedColor` property.
fn color_block() -> Vec<u8> {
    let mut block = vec![1, 1, 0, 0, 0];
    block.extend_from_slice(&14u32.to_le_bytes());
    block.extend_from_slice(b"SpecifiedColor");
    block.extend_from_slice(&36u32.to_le_bytes());
    block.extend_from_slice(b"EA46307F-1FD6-4B11-9C97-353B74F5E413");
    for channel in [0.25f32, 0.5, 0.75, 1.0] {
        block.extend_from_slice(&channel.to_le_bytes());
    }
    block.extend_from_slice(&[0, 1, 0, 0, 0, 0]);
    block.extend(lp_utf16_bytes("BA5EE55E-9982-449B-9D66-9F036540E140").unwrap());
    block.extend_from_slice(&[0; 4]);
    block.extend(lp_utf16_bytes("PrismOpaque").unwrap());
    block.extend_from_slice(&[0; 4]);
    block.extend_from_slice(&1.0f32.to_le_bytes());
    block
}

/// A one-sided distance Cut with seven absent slots whose operation follows
/// the colour block after `prefix` zero bytes.
fn frame(prefix: usize) -> Vec<u8> {
    let mut bytes = vec![0; BLOCK];
    bytes.extend(color_block());
    bytes.resize(bytes.len() + prefix, 0);
    let operation = bytes.len();
    bytes.resize(REFERENCE_COUNT + 4, 0);
    for (offset, value) in [
        (fields::OPERATION, 2u32),
        (fields::DIRECTION, 1),
        (fields::FACE_EXTEND, 2),
        (fields::LEN + 7, 1),
    ] {
        bytes[operation + offset..operation + offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[operation + fields::GEOMETRY_KIND] = 1;
    let normal = operation + fields::PROFILE_NORMAL;
    bytes[normal..normal + 8].copy_from_slice(&1.0f64.to_le_bytes());
    bytes
}

fn plain(bytes: &[u8]) -> Option<DesignExtrudePrologue> {
    exact_extrude_prologue(bytes, 0, bytes.len(), "300", "260", REFERENCE_COUNT, &[10])
}

fn typed(bytes: &[u8]) -> Option<DesignExtrudePrologue> {
    exact_typed_extrude_prologue(bytes, 0, REFERENCE_COUNT, &[10])
}

#[test]
fn the_operation_fields_follow_the_colour_block() {
    assert_eq!(color_block().len(), block::LEN);
    for (prefix, operation) in [(1, 220), (2, 221), (3, 222)] {
        let prologue = plain(&frame(prefix)).unwrap();
        assert_eq!(prologue.operation(), DesignExtrudeOperation::Cut);
        assert_eq!(prologue.operation_offset(), operation);
        assert_eq!(
            prologue.extent(),
            Some(DesignExtrudeExtent::OneSidedDistance)
        );
    }
    assert_eq!(typed(&frame(1)).unwrap().operation_offset(), 220);
    assert!(typed(&frame(2)).is_none());
    for prefix in [0, 4] {
        assert!(plain(&frame(prefix)).is_none());
    }
}

#[test]
fn a_decoded_prologue_reports_the_colour_of_its_block() {
    for (prologue, prefix) in [
        (plain(&frame(1)), 1),
        (plain(&frame(2)), 2),
        (plain(&frame(3)), 3),
        (typed(&frame(1)), 1),
    ] {
        let losses = decoded_prologue_losses(&frame(prefix), 0, "scope", prologue.unwrap());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::ExtrudeScopeColorOmitted.kind()
        );
        assert!(losses[0].message.contains("(0.25, 0.5, 0.75, 1)"));
    }
}

#[test]
fn another_property_or_value_is_refused() {
    let with = |offset: usize, value: u8| {
        let mut bytes = frame(3);
        bytes[BLOCK + offset] = value;
        bytes
    };
    for (offset, value) in [
        (block::PROPERTY_COUNT, 2),
        (block::NAME, b's'),
        (block::TYPE_GUID, b'F'),
        (block::COLOR + 3, 0xbe),
        (block::ASSET_MANAGER, 1),
        (block::APPEARANCE_FLAG, 0),
        (block::LIBRARY, b'C'),
        (block::APPEARANCE_WORD, 1),
        (block::APPEARANCE_NAME, b'Q'),
        (block::TAIL_WORD, 1),
        (block::TAIL_SCALE + 3, 0),
        (block::LEN, 1),
    ] {
        let bytes = with(offset, value);
        assert!(plain(&bytes).is_none(), "byte {offset}");
        assert_eq!(
            extrude_prologue_loss(&bytes, 0, REFERENCE_COUNT, &[10]).code,
            crate::loss::F3dLossCode::FeatureExtrudePrologueUnparsed.kind()
        );
    }
}
