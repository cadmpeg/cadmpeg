// SPDX-License-Identifier: Apache-2.0

#[test]
fn boundary_edges_have_a_named_shell_loss() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    let bytes = crate::test_support::container::sldprt_with_body(
        &crate::test_support::parasolid::triangle_body(),
    );
    let decoded = crate::SldprtCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode triangle");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "topology.shell-edge-unpaired"));
}
