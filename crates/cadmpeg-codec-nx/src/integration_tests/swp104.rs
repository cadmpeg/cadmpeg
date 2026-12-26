// SPDX-License-Identifier: Apache-2.0
//! Registered native CHECK admits the complete SWP104 column sequence.

use crate::test_support::native_findings;
use crate::test_support::{assert_native_link_error, set_nx_arena};

#[test]
fn swp104_native_validator_rejects_a_nonconsecutive_successor() {
    let mut wire = cadmpeg_core::json!({
        "id":"nx:feature-history:swp104-leading-branch#0", "operation_label":"operation",
        "parameter_class_index":33, "profile_class_index":35,
        "scalars":[0.04,0.04,0.04,0.04],
        "raw_scalars":["2fa47ae147ae147b","2fa47ae147ae147b",
                       "2fa47ae147ae147b","2fa47ae147ae147b"],
        "leading_zero":false, "declared_count":2, "state_lane":"0000000000",
        "members":[{"ordinal":0,"object_index":255,"raw_object_index":"f0ff",
                    "source_offset":240}],
        "successor":{"ordinal":1,"object_index":256,"raw_object_index":"f10100",
                     "source_offset":250},
        "byte_len":54, "source_offset":200
    });
    crate::test_support::with_decode_context(|ctx| {
        let mut ir = cadmpeg_ir::CadIr::empty();
        set_nx_arena(ctx, &mut ir, "feature_swp104_leading_branches", &[&wire]);
        assert!(native_findings(ctx, &ir).is_empty());
        wire["successor"]["object_index"] = cadmpeg_core::json!(257);
        wire["successor"]["raw_object_index"] = cadmpeg_core::json!("f10101");
        set_nx_arena(ctx, &mut ir, "feature_swp104_leading_branches", &[&wire]);
        let findings = native_findings(ctx, &ir);
        assert_native_link_error(&findings, "consecutive column indices");
    });
}
