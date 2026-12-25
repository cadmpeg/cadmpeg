// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

use super::{check, project, Refusal, PREVIEW};
use crate::layout::preview_bitmap_header as header;
use crate::loss::IronCadLossCode;
use crate::test_support::corpus;

/// A bitmap file of `width` by `height` pixels and `bit_count` bits per pixel
/// in the form of §1.3, with zero pixels.
fn bitmap(bit_count: u16, width: i32, height: i32) -> Vec<u8> {
    let palette: usize = if bit_count == 8 { 256 * 4 } else { 0 };
    let row = (usize::try_from(width).unwrap() * usize::from(bit_count)).div_ceil(32) * 4;
    let rows = row * usize::try_from(height.unsigned_abs()).unwrap();
    let offset = header::LEN + palette;
    let mut bytes = Vec::with_capacity(offset + rows);
    bytes.extend_from_slice(b"BM");
    bytes.extend_from_slice(&u32::try_from(offset + rows).unwrap().to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
    bytes.extend_from_slice(&40_u32.to_le_bytes());
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&bit_count.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(rows).unwrap().to_le_bytes());
    bytes.extend_from_slice(&[0; 16]);
    bytes.resize(offset + rows, 0);
    bytes
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn checked(bytes: &[u8]) -> Result<(), Refusal> {
    check(View::over_retained(bytes))
}

/// The refusal of an 8-bit bitmap of three by two pixels after `change`.
fn refused(change: impl FnOnce(&mut Vec<u8>)) -> Refusal {
    let mut bytes = bitmap(8, 3, 2);
    change(&mut bytes);
    checked(&bytes).unwrap_err()
}

#[test]
fn an_8_bit_bitmap_with_its_colour_table_and_padded_rows_reads() {
    let bytes = bitmap(8, 3, 2);
    assert_eq!(bytes.len(), 54 + 1024 + 8);
    assert_eq!(checked(&bytes), Ok(()));
}

#[test]
fn a_top_down_bitmap_is_refused() {
    let bytes = bitmap(8, 3, -2);
    assert_eq!(checked(&bytes), Err(Refusal::TopDown));
}

#[test]
fn a_pixel_offset_that_does_not_follow_the_colour_table_is_refused() {
    assert_eq!(
        refused(|bytes| put_u32(bytes, header::PIXEL_OFFSET, 54)),
        Refusal::PixelOffset
    );
}

/// The corpus box scene.
fn scene() -> Vec<u8> {
    corpus("Box_50x40x25.ics")
}

/// The preview assets and the pending notes that `project` states for
/// `bytes` under `policy`, after `spend` has taken from the session budget.
fn projected_under(
    policy: &DecodePolicy,
    bytes: &[u8],
    spend: impl FnOnce(&DecodeContext<'_>, u64),
) -> (usize, Vec<String>) {
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, policy).unwrap();
    let snapshot = crate::container::open(&ctx, root).unwrap();
    let length = snapshot.stream(PREVIEW).unwrap().logical_size();
    spend(&ctx, length);
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut losses = Vec::new();
    project(&ctx, &snapshot, &mut ir, &mut losses).unwrap();
    let pending = IronCadLossCode::SceneStreamsPending.note("").code;
    assert!(losses.iter().all(|loss| loss.code == pending));
    (
        ir.model.assets.len(),
        losses.into_iter().map(|loss| loss.message).collect(),
    )
}

fn projected(bytes: &[u8], spend: impl FnOnce(&DecodeContext<'_>, u64)) -> (usize, Vec<String>) {
    projected_under(&DecodePolicy::default(), bytes, spend)
}

/// The one pending note of `notes`, which names `PREVIEW`.
fn one_note(notes: &[String]) -> &str {
    let [note] = notes else {
        panic!("one pending note: {notes:?}");
    };
    assert!(note.contains(&format!("`{PREVIEW}`")));
    note
}

#[test]
fn a_corpus_preview_that_fails_a_check_is_charged_with_the_check() {
    let mut bytes = scene();
    let start = bytes
        .windows(6)
        .position(|window| window == b"BM6\x04\x01\x00")
        .expect("the preview bitmap header");
    put_u32(&mut bytes, start + header::COLOURS_USED, 256);
    let (assets, notes) = projected(&bytes, |_, _| {});
    assert_eq!(assets, 0);
    assert!(one_note(&notes).ends_with(Refusal::ColoursUsed.check()));
}

/// Spends the retained-byte budget down to `left` bytes.
fn leave_bytes(ctx: &DecodeContext<'_>, left: u64) {
    let available = ctx.retained_bytes_available();
    ctx.retain_bytes(available - left, "spend the session budget")
        .unwrap();
}

#[test]
fn a_preview_that_the_retained_byte_budget_cannot_hold_is_charged() {
    let (assets, notes) = projected(&scene(), |ctx, length| leave_bytes(ctx, length - 1));
    assert_eq!(assets, 0);
    assert!(one_note(&notes)
        .ends_with("the retained_bytes budget left by the scene cannot hold the preview asset"));
}

#[test]
fn a_preview_that_the_retained_byte_budget_just_holds_projects() {
    let (assets, notes) = projected(&scene(), leave_bytes);
    assert_eq!((assets, notes.len()), (1, 0));
}
