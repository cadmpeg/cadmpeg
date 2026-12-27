// SPDX-License-Identifier: Apache-2.0
//! What the cleaning of a read file reports.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::test_support::{boxed, DIALECT, NAMESPACES, SIDES};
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

#[test]
fn a_document_holds_the_losses_of_its_file() {
    let mut file = ReadFile::new(DIALECT);
    file.meshes.push(boxed(&SIDES));
    file.assume_millimetres("OFF");
    file.losses
        .push(MeshLossCode::SourceMaterialOmitted.note("the colors are not transferred"));
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(b"", &arena, &DecodePolicy::default()).expect("admit input");
    let decoded = crate::decode(&ctx, root, file, &NAMESPACES).expect("state the mesh");
    for code in [
        MeshLossCode::SourceUnitAssumed,
        MeshLossCode::SourceMaterialOmitted,
    ] {
        let code = code.note("").code;
        assert!(decoded.body.losses.iter().any(|loss| loss.code == code));
    }
}
