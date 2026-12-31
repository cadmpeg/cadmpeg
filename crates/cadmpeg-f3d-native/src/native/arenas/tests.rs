// SPDX-License-Identifier: Apache-2.0

use super::{F3dNative, ARENAS, F3D_ARENA_NAMES};
use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_core::json;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::{NativeConvertError, NativeNamespace};

fn namespace_of(arenas: &[(&str, &[&str])]) -> NativeNamespace {
    let ctx = service_decode_context();
    let mut namespace = NativeNamespace::default();
    for (name, ids) in arenas {
        let rows = ids.iter().map(|id| json!({ "id": id }));
        namespace
            .set_arena(&ctx, name, &rows.collect::<Vec<_>>())
            .unwrap();
    }
    namespace
}

#[test]
fn an_arena_is_found_by_its_name() {
    assert!(F3D_ARENA_NAMES.is_sorted_by(|a, b| a < b));
    assert!(ARENAS
        .iter()
        .map(|arena| arena.name)
        .eq(F3D_ARENA_NAMES.iter().copied()));
}

#[test]
fn a_store_replaces_every_arena() {
    let ctx = service_decode_context();
    let mut held = F3dNative::default();
    held.cam_tool_definitions
        .push(json!({ "id": "f3d:cam:tool#1" }));
    let mut namespace = NativeNamespace::default();
    held.store(&ctx, &mut namespace).unwrap();
    assert_eq!(namespace.arenas()["cam_tool_definitions"].len(), 1);

    F3dNative::default().store(&ctx, &mut namespace).unwrap();
    assert!(namespace.arenas().values().all(Vec::is_empty));
}

#[test]
fn a_document_that_keeps_an_unlinked_source_record_is_not_compacted() {
    const NAME: &str = "design_sketch_placements";
    let baseline = CadIr::empty();
    let stated = namespace_of(&[(NAME, &["f3d:design:placement#1", "f3d:design:placement#2"])]);

    let one_deleted = namespace_of(&[(NAME, &["f3d:design:placement#2"])]);
    assert!(!F3dNative::is_source_image_compacted(
        &baseline,
        &stated,
        &one_deleted
    ));
    assert!(F3dNative::is_source_image_compacted(
        &baseline,
        &stated,
        &namespace_of(&[])
    ));
}

#[test]
fn a_document_without_source_records_is_not_compacted() {
    let stated = namespace_of(&[]);
    assert!(!F3dNative::is_source_image_compacted(
        &CadIr::empty(),
        &stated,
        &namespace_of(&[])
    ));
}

#[test]
fn batched_native_rows_preserve_ties_and_the_original_error_ordinal() {
    let rows = (0..600)
        .map(|index| json!({"id": format!("f3d:native:row#{}", index % 7), "n": index}))
        .collect::<Vec<_>>();
    let store = |rows: &[_], batched| {
        let ctx = service_decode_context();
        let mut ns = NativeNamespace::default();
        if batched {
            super::store_rows(&ctx, &mut ns, "rows", rows)?;
        } else {
            ns.set_arena(&ctx, "rows", rows)?;
        }
        Ok::<_, NativeConvertError>(ns)
    };
    assert_eq!(store(&rows, true).unwrap(), store(&rows, false).unwrap());
    let mut malformed = rows;
    malformed[540] = json!({"n":540});
    assert_eq!(
        store(&malformed, true).unwrap_err().to_string(),
        store(&malformed, false).unwrap_err().to_string()
    );
}
