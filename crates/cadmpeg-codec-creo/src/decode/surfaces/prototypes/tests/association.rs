use crate::decode::surfaces::prototypes::first_instance_surface_row;
use crate::test_support::surface_row;

#[test]
fn prototype_uses_the_preceding_same_family_row() {
    let rows = [
        surface_row(10, crate::surface::SurfaceKind::Plane, 1, 100),
        surface_row(20, crate::surface::SurfaceKind::Plane, 1, 200),
    ];

    assert_eq!(
        first_instance_surface_row(&rows, 100, 300, 150, crate::surface::SurfaceKind::Plane)
            .map(|row| row.id),
        Some(10)
    );
}

#[test]
fn prototype_before_frame_rows_uses_the_following_same_family_row() {
    let rows = [surface_row(10, crate::surface::SurfaceKind::Plane, 1, 100)];

    assert_eq!(
        first_instance_surface_row(&rows, 100, 300, 50, crate::surface::SurfaceKind::Plane)
            .map(|row| row.id),
        Some(10)
    );
}

#[test]
fn prototype_after_a_different_family_uses_the_following_family_row() {
    let rows = [
        surface_row(10, crate::surface::SurfaceKind::Cylinder, 1, 100),
        surface_row(20, crate::surface::SurfaceKind::Plane, 1, 200),
    ];

    assert_eq!(
        first_instance_surface_row(&rows, 100, 300, 150, crate::surface::SurfaceKind::Plane),
        Some(&rows[1])
    );
}
