// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::scalar::FiniteReal;

use super::frame;
use crate::feature::tests::{segment, test_header};
use crate::feature::{PmDcWorkPlane, PmDcWorkPlanePayload, WORK_PLANE_TYPE};
use crate::record_identity::{Located, RecordTypeId};

fn finite(values: [f64; 3]) -> [FiniteReal; 3] {
    values.map(|value| FiniteReal::new(value).expect("finite"))
}

pub(crate) fn work_plane(
    ordinal: u32,
    origin: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
) -> PmDcWorkPlane {
    Located::new(
        PmDcWorkPlanePayload {
            save_version_major: 19,
            header: test_header(),
            entity_flags: 0x8000,
            values: vec![0; 3],
            marker: true,
            origin: finite(origin),
            u_axis: finite(u),
            v_axis: finite(v),
        },
        RecordTypeId::from_bytes(WORK_PLANE_TYPE),
        segment(),
        ordinal,
    )
}

#[test]
fn frame_refuses_axes_that_are_not_orthonormal() {
    for (u, v) in [
        ([2.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([1.0, 0.0, 0.0], [0.0, 0.5, 0.0]),
        ([1.0, 0.0, 0.0], [0.6, 0.8, 0.0]),
        ([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
    ] {
        assert!(
            frame(&work_plane(3, [0.0; 3], u, v)).is_none(),
            "{u:?} {v:?}"
        );
    }
}
