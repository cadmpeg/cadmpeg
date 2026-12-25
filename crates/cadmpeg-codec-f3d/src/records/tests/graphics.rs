// SPDX-License-Identifier: Apache-2.0

#[test]
fn xref_placement_requires_a_proper_rigid_transform() {
    use crate::records::xref::XrefPlacementTransform;

    let identity = cadmpeg_ir::transform::Transform::identity().rows();
    assert!(XrefPlacementTransform::try_from(identity).is_ok());

    let mut reflected = identity;
    reflected[0][0] = -1.0;
    assert!(XrefPlacementTransform::try_from(reflected).is_err());

    let mut scaled = identity;
    scaled[0][0] = 2.0;
    assert!(XrefPlacementTransform::try_from(scaled).is_err());

    let mut non_affine = identity;
    non_affine[3][0] = 1.0;
    assert!(XrefPlacementTransform::try_from(non_affine).is_err());
}
