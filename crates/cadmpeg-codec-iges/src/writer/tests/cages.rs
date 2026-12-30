// SPDX-License-Identifier: Apache-2.0
//! A cage body is left out with its cage, and the loss that names the cage
//! names the body (§5.6).

use crate::test_support::decode;
use crate::test_support::test_solids_and_structure::explicit_non_manifold_open_shell_file;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_test_support::cages::{assert_cage_body_dropped, push_cage_body};
use cadmpeg_test_support::losses::charged;

use crate::{IgesCodec, IgesVersion};

#[test]
fn a_cage_body_is_left_out_with_its_cage() {
    let mut ir = super::partial::tetrahedron();
    let cage = push_cage_body(&mut ir, "iges");

    let mut bytes = Vec::new();
    let report = IgesCodec
        .plan(EncodeInput::new(&ir, None))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("the write succeeds");
    assert_cage_body_dropped(&report, &cage, "186_manifold_solid_brep", 1);
    let round_trip = decode(bytes);
    assert_eq!(round_trip.ir().geometry.bodies.len(), 1);
}

#[test]
fn a_cage_body_keeps_the_sheet_beside_it_at_every_target() {
    let mut ir = decode(explicit_non_manifold_open_shell_file()).ir().clone();
    push_cage_body(&mut ir, "iges");
    for version in IgesVersion::ALL {
        let (written, _) =
            super::synthesis_and_dispositions(&ir, version).expect("the write succeeds");
        for omitted in ["iges/writer.face-omitted", "iges/writer.body-omitted"] {
            assert!(
                charged(&written.losses, omitted).is_empty(),
                "{version:?}: {:#?}",
                written.losses
            );
        }
        let read = decode(written.bytes);
        assert_eq!(read.ir().geometry.faces.len(), 3, "{version:?}");
    }
}
