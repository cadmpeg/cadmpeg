// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::parallelism::serially;

use crate::reader::topology::roots::{roots_built_on_this_thread, with_root_threads};
use crate::test_support::exchange::decode_inline;
use crate::test_support::validated_part::{part, PartBody};

/// Boxes along x, every third an open sheet, and a solid whose shell names
/// a point.
fn bodies() -> String {
    let bodies = (0..24_u32)
        .map(|index| {
            let x = f64::from(index) * 20.0;
            let (min, max) = ([x, 0.0, 0.0], [x + 10.0, 10.0, 5.0]);
            if index % 3 == 0 {
                PartBody::Sheet { min, max }
            } else {
                PartBody::Solid { min, max }
            }
        })
        .collect::<Vec<_>>();
    let part = part(&bodies);
    format!(
        "{}#90000=CARTESIAN_POINT('',(0.,0.,0.));\n#90001=MANIFOLD_SOLID_BREP('',#90000);\n",
        part.records
    )
}

#[test]
fn roots_built_on_several_threads_decode_as_one_thread_builds_them() {
    let records = bodies();
    let parallel = with_root_threads(true, || decode_inline(&records));
    let serial = with_root_threads(false, || decode_inline(&records));
    assert_eq!(parallel.ir().geometry.bodies.len(), 24);
    assert_eq!(parallel, serial);
}

#[test]
fn a_serial_decode_builds_every_root_on_its_own_thread() {
    let records = bodies();
    let mut roots = 0;
    let here = roots_built_on_this_thread(|| {
        serially(|| roots = decode_inline(&records).ir().geometry.bodies.len());
    });
    assert_eq!(roots, 24);
    assert!(here >= roots, "{here} of {roots} roots");
}
