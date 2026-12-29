// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save of a Silhouette Split of a solid body.

use crate::test_support::design_facts::{sole_operation, wire};

#[test]
fn a_solid_silhouette_split_keeps_its_pieces_as_bodies() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/silhouette_split_solid.f3d"
    ));
    let ir = wire(result.ir());
    let split = sole_operation(&ir, "split", &result.report().losses);
    assert_eq!(split["mode"]["tools"]["kind"], "silhouette", "{split}");
    let kept = &split["mode"]["kept"];
    assert_eq!(kept["kind"], "all", "{split}");
    assert_eq!(kept["value"]["form"], "bodies", "{split}");
}
