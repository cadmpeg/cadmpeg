// SPDX-License-Identifier: Apache-2.0

#[test]
fn work_plane_validator_admits_only_a_constructed_plane_entity() {
    use crate::test_support::origin_types::{other_type_row, plane_entity_row, plane_row};
    const META: &str = "f3d:Design/MetaStream.dat";
    crate::test_support::with_decode_context(|service_ctx| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let valid = |entity: Option<u32>, types| {
            let mut scope = crate::test_support::work_plane::scope_referencing(&[73]);
            scope.record_index = 407;
            scope.with_work_plane_transform(
                [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ]
                .try_into()
                .unwrap(),
            );
            scope.work_plane_frame_mut().unwrap().work_plane_entity = entity;
            let native = cadmpeg_f3d_native::native::F3dNative {
                design_types: vec![types],
                ..Default::default()
            };
            let ctx = super::super::Ctx::new(
                &ir,
                &native,
                service_ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let registrations =
                crate::design::decode::operands::work_constructions::stream_registrations(
                    &native.design_types,
                    "Design/BulkStream.dat",
                );
            super::super::work_geometry::valid_work_plane_construction(
                &ctx,
                &scope,
                "f3d:Design/BulkStream.dat",
                Some(&registrations),
                &[],
            )
        };
        assert!(valid(Some(406), plane_entity_row(META, 406)));
        assert!(valid(None, other_type_row(META, 406)));
        assert!(valid(Some(405), plane_entity_row(META, 405)));
        assert!(!valid(Some(405), plane_entity_row(META, 406)));
        assert!(valid(Some(406), plane_row(META, 406)));
        let mut unknown = plane_row(META, 406);
        unknown.set_version(2);
        assert!(!valid(Some(406), unknown));
        assert!(!valid(Some(406), other_type_row(META, 406)));
    });
}
