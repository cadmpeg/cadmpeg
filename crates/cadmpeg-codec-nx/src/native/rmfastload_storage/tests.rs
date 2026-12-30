// SPDX-License-Identifier: Apache-2.0
use super::{admit, collect, RmFastLoadStorage};
use crate::test_support::decode_prt;
use crate::test_support::native_findings;
use crate::test_support::rmfastload;
use crate::test_support::test_wire::with_member;
use cadmpeg_core::decode::test_support::with_decode_context_over;
use cadmpeg_core::serde_erase::json;

#[test]
fn rmfastload_native_wire_rejects_missing_arrays_and_inconsistent_source_positions() {
    let bytes = rmfastload::prt();
    with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let container = crate::container::scan_bytes(bytes.clone()).unwrap();
            let value = json::to_value(&collect(ctx, &container, &[]).unwrap()[0]).unwrap();
            for field in [
                "boundaries",
                "table_words",
                "physical_spans",
                "terminal_rows",
            ] {
                let mut bad = value.clone();
                bad[field].as_array_mut().unwrap().pop();
                assert!(
                    json::from_value::<RmFastLoadStorage>(bad).is_err(),
                    "{field}"
                );
            }
            for field in [
                "header_source_offset",
                "boundary_source_offset",
                "table_count_source_offset",
                "byte_len",
            ] {
                assert!(
                    json::from_value::<RmFastLoadStorage>(with_member(
                        &value,
                        field,
                        cadmpeg_core::json!(u64::MAX)
                    ))
                    .is_err(),
                    "{field}"
                );
            }
            let mut bad = value.clone();
            bad["header_source_offset"] = bad["source_offset"].clone();
            assert!(json::from_value::<RmFastLoadStorage>(bad).is_err());
            let mut bad = value.clone();
            bad["physical_spans"][0]["byte_len"] = cadmpeg_core::json!(113);
            assert!(json::from_value::<RmFastLoadStorage>(bad).is_err());
            let mut bad = value;
            bad["terminal_rows"][0]["source_offset"] = cadmpeg_core::json!(0);
            assert!(json::from_value::<RmFastLoadStorage>(bad).is_err());
        },
    );
}

#[test]
fn rmfastload_native_admission_checks_the_owning_section_class_count() {
    let result = decode_prt(rmfastload::prt());
    let (mut ir, _, _) = result.into_parts();
    crate::test_support::with_decode_context(|ctx| {
        assert!(native_findings(ctx, &ir).is_empty());
        let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("nx"));
        let original =
            json::to_value(&namespace.arenas()["rmfastload_physical_storages"][0]).unwrap();
        let mut bad = original.clone();
        bad["header_words"][3] = cadmpeg_core::json!(1);
        assert!(json::from_value::<RmFastLoadStorage>(bad.clone()).is_ok());
        namespace
            .set_arena(ctx, "rmfastload_physical_storages", &[bad])
            .unwrap();
        assert!(admit(ctx, namespace).is_err());
        namespace
            .set_arena(ctx, "rmfastload_physical_storages", &[original])
            .unwrap();
        assert!(admit(ctx, namespace).is_ok());
    });
}
