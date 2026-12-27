// SPDX-License-Identifier: Apache-2.0
//! What the cleaning of a read file reports.

use crate::test_support::{boxed, DIALECT, SIDES};
use crate::{MeshLossCode, ReadFile};

#[test]
fn a_facet_without_a_vertex_is_reported() {
    let mut mesh = boxed(&SIDES);
    mesh.triangles.push([0, 1, 99]);
    let mut file = ReadFile::new(DIALECT);
    file.meshes.push(mesh);
    let file = file.cleaned();
    assert_eq!(file.meshes[0].triangles.len(), 12);
    let skipped = MeshLossCode::SourceFacetSkipped.note("").code;
    assert!(file.losses.iter().any(|loss| loss.code == skipped));
}
