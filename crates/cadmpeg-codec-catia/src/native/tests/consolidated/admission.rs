use crate::test_support::test_b2::{
    b2_cylinder_stream, b2_fixed_owner_boundary_cycle_stream, b2_implicit_axis_cylinder_stream,
    b2_range_origin_cylinder_stream, b2_wide_cylinder_stream,
    b2_width_coded_owner_with_allocation_stream,
};
use cadmpeg_core::serde_erase::json;

#[test]
fn a_consolidated_cylinder_survives_its_wire_form() {
    for bytes in [
        b2_cylinder_stream(),
        b2_implicit_axis_cylinder_stream(),
        b2_range_origin_cylinder_stream(),
        b2_wide_cylinder_stream(),
    ] {
        let native = crate::native::CatiaNative::decode(&bytes);
        assert!(!native.consolidated_cylinders.is_empty());
        for cylinder in &native.consolidated_cylinders {
            let valid = json::to_value(cylinder).expect("cylinder wire");
            assert_eq!(
                json::from_value::<crate::native::CatiaConsolidatedCylinder>(valid.clone())
                    .expect("admitted chart"),
                *cylinder
            );
            let mut invalid = valid;
            invalid["surface"]["axis"] = invalid["surface"]["ref_direction"].clone();
            assert!(json::from_value::<crate::native::CatiaConsolidatedCylinder>(invalid).is_err());
        }
    }
}

#[test]
fn fixed_nine_wire_rejects_nested_metadata_instead_of_dropping_it() {
    let fixtures = [
        b2_width_coded_owner_with_allocation_stream().0,
        crate::test_support::test_b2::b2_owner_chart_stream(0x28),
        b2_fixed_owner_boundary_cycle_stream().0,
    ];
    for (bytes, field) in
        fixtures
            .into_iter()
            .zip(["identity_targets", "owner_chart", "boundary_cycle"])
    {
        let native = crate::native::CatiaNative::decode(&bytes);
        let packet = &native.consolidated_owner_packets[0];
        let valid = json::to_value(packet).expect("fixed-nine wire");
        assert!(valid.get(field).is_some(), "fixture carries {field}");
        assert!(
            json::from_value::<crate::native::CatiaConsolidatedOwnerPacket>(valid.clone()).is_ok()
        );
        for remove_top in [true, false] {
            let mut invalid = valid.clone();
            let nested = invalid[field].clone();
            invalid["payload"][field] = nested;
            if remove_top {
                invalid
                    .as_object_mut()
                    .expect("packet object")
                    .remove(field);
            }
            let error = json::from_value::<crate::native::CatiaConsolidatedOwnerPacket>(invalid)
                .expect_err("nested metadata is refused");
            assert!(error.to_string().contains("packet level"));
        }
    }
}
