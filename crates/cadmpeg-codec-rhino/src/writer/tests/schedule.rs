// SPDX-License-Identifier: Apache-2.0
//! Brep scopes written on worker threads.

use std::collections::BTreeSet;
use std::time::Duration;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::document::CadIr;

use crate::RhinoArchiveVersion;

/// The object records and losses `ir` is written with when each face of
/// each region is its own Brep, or the error that stops the write.
fn plan(ir: &CadIr, schedule: Schedule) -> Result<(Vec<u8>, Vec<String>), String> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Geometry);
    let unjoined = ir
        .geometry
        .regions
        .iter()
        .map(|region| region.id.as_str())
        .collect::<BTreeSet<_>>();
    super::super::prepare_write(ir, RhinoArchiveVersion::V8, &unjoined, &ctx, schedule)
        .map(|plan| {
            let losses = plan
                .losses
                .iter()
                .map(|loss| format!("{}: {}", loss.code, loss.message))
                .collect();
            (plan.records.into_inner(), losses)
        })
        .map_err(|error| error.to_string())
}

/// Brep scopes built and written on worker threads give the object records
/// and losses of the calling thread.
#[test]
fn worker_threads_write_the_serial_plan() {
    let serial = Schedule {
        serial_span: Duration::MAX,
        workers: 1,
    };
    for ir in [
        super::planar_tetrahedron(),
        super::mixed_plane_nurbs_sheet(),
    ] {
        let expected = plan(&ir, serial);
        assert!(expected.is_ok(), "{expected:?}");
        for workers in [2, 4, 8] {
            let schedule = Schedule {
                serial_span: Duration::ZERO,
                workers,
            };
            assert_eq!(plan(&ir, schedule), expected, "{workers} workers");
        }
    }
}
