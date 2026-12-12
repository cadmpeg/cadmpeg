// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_ir::assets::AssetContent;

use super::{asset, check, project, Refusal, PREVIEW};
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

fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_i32(bytes: &mut [u8], offset: usize, value: i32) {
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
fn a_24_bit_bitmap_without_a_colour_table_reads() {
    let bytes = bitmap(24, 3, 2);
    assert_eq!(bytes.len(), 54 + 24);
    assert_eq!(checked(&bytes), Ok(()));
}

#[test]
fn a_stream_shorter_than_the_header_is_refused() {
    assert_eq!(refused(|bytes| bytes.truncate(53)), Refusal::Truncated);
}

#[test]
fn another_signature_is_refused() {
    assert_eq!(refused(|bytes| bytes[1] = b'A'), Refusal::Signature);
}

#[test]
fn a_file_size_other_than_the_stream_length_is_refused() {
    assert_eq!(
        refused(|bytes| put_u32(bytes, header::FILE_SIZE, 1)),
        Refusal::FileSize
    );
}

#[test]
fn nonzero_reserved_words_are_refused() {
    assert_eq!(
        refused(|bytes| bytes[header::RESERVED + 3] = 1),
        Refusal::Reserved
    );
}

#[test]
fn another_information_header_size_is_refused() {
    assert_eq!(
        refused(|bytes| put_u32(bytes, header::HEADER_SIZE, 124)),
        Refusal::HeaderSize
    );
}

#[test]
fn a_width_that_is_not_positive_is_refused() {
    assert_eq!(
        refused(|bytes| put_i32(bytes, header::WIDTH, 0)),
        Refusal::Width
    );
    assert_eq!(
        refused(|bytes| put_i32(bytes, header::WIDTH, -3)),
        Refusal::Width
    );
}

#[test]
fn a_zero_height_is_refused() {
    assert_eq!(
        refused(|bytes| put_i32(bytes, header::HEIGHT, 0)),
        Refusal::ZeroHeight
    );
}

#[test]
fn a_top_down_bitmap_is_refused() {
    let bytes = bitmap(8, 3, -2);
    assert_eq!(checked(&bytes), Err(Refusal::TopDown));
}

#[test]
fn a_plane_count_other_than_one_is_refused() {
    assert_eq!(
        refused(|bytes| put_u16(bytes, header::PLANES, 2)),
        Refusal::Planes
    );
}

#[test]
fn another_bit_count_is_refused() {
    assert_eq!(
        refused(|bytes| put_u16(bytes, header::BIT_COUNT, 32)),
        Refusal::BitCount
    );
}

#[test]
fn a_compressed_bitmap_is_refused() {
    assert_eq!(
        refused(|bytes| put_u32(bytes, header::COMPRESSION, 1)),
        Refusal::Compression
    );
}

#[test]
fn a_nonzero_colour_count_is_refused() {
    assert_eq!(
        refused(|bytes| put_u32(bytes, header::COLOURS_USED, 16)),
        Refusal::ColoursUsed
    );
    assert_eq!(
        refused(|bytes| put_u32(bytes, header::COLOURS_USED, 256)),
        Refusal::ColoursUsed
    );
}

#[test]
fn a_pixel_offset_that_does_not_follow_the_colour_table_is_refused() {
    assert_eq!(
        refused(|bytes| put_u32(bytes, header::PIXEL_OFFSET, 54)),
        Refusal::PixelOffset
    );
}

#[test]
fn an_image_size_other_than_the_pixel_row_length_is_refused() {
    assert_eq!(
        refused(|bytes| put_u32(bytes, header::IMAGE_SIZE, 0)),
        Refusal::ImageSize
    );
}

#[test]
fn pixel_rows_that_do_not_end_at_the_stream_end_are_refused() {
    assert_eq!(
        refused(|bytes| {
            bytes.push(0);
            let length = u32::try_from(bytes.len()).unwrap();
            put_u32(bytes, header::FILE_SIZE, length);
        }),
        Refusal::PixelRows
    );
}

#[test]
fn the_preview_asset_holds_the_stream_bytes_as_a_bitmap() {
    let bytes = bitmap(24, 3, 2);
    let preview = asset(&bytes).unwrap();
    assert_eq!(
        preview
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("document preview")
    );
    assert_eq!(
        preview
            .media_type
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("image/bmp")
    );
    let AssetContent::Embedded { data } = &preview.content else {
        panic!("the preview asset embeds its bytes");
    };
    assert_eq!(data.as_bytes(), bytes.as_slice());
    assert_eq!(preview.native_ref, None);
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
fn a_corpus_preview_projects_as_one_asset() {
    let (assets, notes) = projected(&scene(), |_, _| {});
    assert_eq!((assets, notes.len()), (1, 0));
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

/// The entities that `policy` leaves for the box scene once its container
/// is open, counted in a context of its own.
fn entities_left(policy: &DecodePolicy) -> u64 {
    let bytes = scene();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, policy).unwrap();
    let _snapshot = crate::container::open(&ctx, root).unwrap();
    let mut left = 0;
    while ctx.admit_optional(0, 1, "count the entity budget").is_ok() {
        left += 1;
    }
    left
}

fn entity_policy() -> DecodePolicy {
    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = 4096;
    policy
}

/// Spends the entity budget of `policy` down to `left` entities.
fn leave_entities(policy: &DecodePolicy, left: u64) -> impl FnOnce(&DecodeContext<'_>, u64) {
    let spend = entities_left(policy) - left;
    move |ctx, _| {
        for _ in 0..spend {
            ctx.admit_optional(0, 1, "spend the entity budget").unwrap();
        }
    }
}

#[test]
fn a_preview_that_the_entity_budget_cannot_admit_is_charged() {
    let policy = entity_policy();
    let (assets, notes) = projected_under(&policy, &scene(), leave_entities(&policy, 0));
    assert_eq!(assets, 0);
    assert!(one_note(&notes)
        .ends_with("the entities budget left by the scene cannot hold the preview asset"));
}

#[test]
fn a_preview_that_the_entity_budget_just_admits_projects() {
    let policy = entity_policy();
    let (assets, notes) = projected_under(&policy, &scene(), leave_entities(&policy, 1));
    assert_eq!((assets, notes.len()), (1, 0));
}
