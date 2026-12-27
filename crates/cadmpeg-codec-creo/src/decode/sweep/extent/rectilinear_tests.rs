// SPDX-License-Identifier: Apache-2.0
//! Tests: rectilinear sweep extent carrier reconciliation.

use crate::decode::operation::ExtrudeExtent;
use crate::decode::sweep::extent::{
    generated_rectilinear_plane_extent, rectilinear_extent_from_section_plane,
    RectilinearPlaneFamily, RectilinearPlaneStation,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::NonZeroLength;

const STATION_TOLERANCE: f64 = 1e-9;

fn expected_extent() -> (ExtrudeExtent, [f64; 3]) {
    (
        ExtrudeExtent::OneSided(NonZeroLength::new(42.0).expect("nonzero length fixture")),
        [0.0, -1.0, 0.0],
    )
}

fn section() -> crate::feature::definitions::FeatureSection3d {
    crate::feature::definitions::FeatureSection3d {
        sketch_plane_entity_id: Some(30),
        sketch_plane_flip: Some(crate::feature::definitions::BinaryFlag::Clear),
        reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![29]),
        orientation: crate::feature::definitions::FeatureSectionOrientation {
            section_flip: Some(crate::feature::definitions::BinaryFlag::Set),
            ..Default::default()
        },
        ..crate::test_support::blank_section()
    }
}

fn blind(length: f64) -> NonZeroLength {
    NonZeroLength::new(length).expect("nonzero length fixture")
}

fn rectilinear_family(stations: &[(f64, bool)]) -> RectilinearPlaneFamily {
    RectilinearPlaneFamily {
        normal: cadmpeg_ir::units::UnitVector3::Y_AXIS,
        stations: stations
            .iter()
            .map(|(coordinate, reversed)| RectilinearPlaneStation {
                coordinate: cadmpeg_ir::scalar::FiniteReal::new(*coordinate)
                    .expect("finite station fixture"),
                reversed: *reversed,
            })
            .collect(),
    }
}

fn generated_fixture(
    axial_stations: &[(u32, f64, bool)],
    section_origin: f64,
) -> (
    crate::container::ContainerScan<'static>,
    CadIr,
    crate::feature::definitions::FeatureSection3d,
) {
    let row = |id, reversed| crate::surface::SurfaceRow {
        id,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 7,
        reversed,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: usize::try_from(id).expect("fixture index fits usize"),
    };
    let plane = |id, origin, normal| Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                origin,
                normal,
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    };
    let mut scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    for (id, coordinate, reversed) in axial_stations {
        scan.surfaces.rows.push(row(*id, *reversed));
        ir.geometry.surfaces.push(plane(
            *id,
            Point3::new(0.0, *coordinate, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        ));
    }
    scan.surfaces.rows.extend([row(33, true), row(34, true)]);
    ir.geometry.surfaces.extend([
        plane(33, Point3::new(-4.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
        plane(34, Point3::new(4.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
    ]);
    scan.planes
        .local_systems
        .push(crate::surface::PlaneLocalSystem {
            surface_id: 30,
            body: Vec::new(),
            slots: [
                1.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
                0.0,
                section_origin,
                0.0,
            ]
            .map(Some),
            layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
            classification: crate::surface::LocalSystemClassification::Simple,
            row_offset: 0,
            offset: 0,
        });
    let section = crate::feature::definitions::FeatureSection3d {
        sketch_plane_entity_id: Some(30),
        sketch_plane_flip: Some(crate::feature::definitions::BinaryFlag::Clear),
        reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![29]),
        orientation: crate::feature::definitions::FeatureSectionOrientation {
            section_flip: Some(crate::feature::definitions::BinaryFlag::Clear),
            ..Default::default()
        },
        ..crate::test_support::blank_section()
    };
    (scan, ir, section)
}

#[test]
fn rectilinear_section_offsets_select_all_extent_forms() {
    assert_eq!(
        rectilinear_extent_from_section_plane(
            &rectilinear_family(&[(0.0, false), (8.0, true)]),
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            false,
            STATION_TOLERANCE,
        ),
        Some((ExtrudeExtent::OneSided(blind(8.0)), [0.0, 1.0, 0.0],))
    );
    assert_eq!(
        rectilinear_extent_from_section_plane(
            &rectilinear_family(&[(-6.0, false), (8.0, true)]),
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            false,
            STATION_TOLERANCE,
        ),
        Some((
            ExtrudeExtent::TwoSided {
                first: blind(8.0),
                second: blind(6.0),
            },
            [0.0, 1.0, 0.0],
        ))
    );
    assert_eq!(
        rectilinear_extent_from_section_plane(
            &rectilinear_family(&[(-7.0, false), (7.0, true)]),
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            false,
            STATION_TOLERANCE,
        ),
        Some((ExtrudeExtent::Symmetric(blind(14.0)), [0.0, 1.0, 0.0],))
    );
    assert_eq!(
        rectilinear_extent_from_section_plane(
            &rectilinear_family(&[(-6.0, false), (3.0, false), (8.0, true)]),
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            false,
            STATION_TOLERANCE,
        ),
        Some((
            ExtrudeExtent::TwoSided {
                first: blind(8.0),
                second: blind(6.0),
            },
            [0.0, 1.0, 0.0],
        ))
    );
}

#[test]
fn generated_rectilinear_extent_uses_unique_section_origin() {
    {
        let (scan, ir, section) = generated_fixture(&[(31, -6.0, false), (32, 8.0, true)], 0.0);
        assert_eq!(
            generated_rectilinear_plane_extent(
                &scan,
                &ir,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                Some(&section)
            )
            .expect("admitted extent"),
            Some((
                ExtrudeExtent::TwoSided {
                    first: blind(8.0),
                    second: blind(6.0),
                },
                [0.0, 1.0, 0.0],
            ))
        );

        let (scan, ir, section) = generated_fixture(&[(31, -7.0, false), (32, 7.0, true)], 0.0);
        assert_eq!(
            generated_rectilinear_plane_extent(
                &scan,
                &ir,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                Some(&section)
            )
            .expect("admitted extent"),
            Some((ExtrudeExtent::Symmetric(blind(14.0)), [0.0, 1.0, 0.0],))
        );
    };
}

#[test]
fn generated_rectilinear_extent_needs_every_plane_of_the_feature() {
    let extent = |stations: &[_]| {
        let (scan, mut ir, section) = generated_fixture(stations, 0.0);
        if let Some(cap) = ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id.as_str().ends_with("#35"))
        {
            cap.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        }
        generated_rectilinear_plane_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            7,
            Some(&section),
        )
        .expect("admitted extent")
    };
    let known = [(31, 0.0, false), (32, 3.0, true)];
    assert_eq!(
        extent(&known),
        Some((ExtrudeExtent::OneSided(blind(3.0)), [0.0, 1.0, 0.0]))
    );
    assert_eq!(extent(&[known[0], known[1], (35, 8.0, true)]), None);
}

#[test]
fn generated_rectilinear_extent_rejects_ambiguous_or_missing_section_flags() {
    {
        let (mut scan, ir, section) = generated_fixture(&[(31, -6.0, false), (32, 8.0, true)], 0.0);
        scan.planes
            .local_systems
            .push(crate::surface::PlaneLocalSystem {
                surface_id: 30,
                body: Vec::new(),
                slots: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0].map(Some),
                layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
                classification: crate::surface::LocalSystemClassification::Simple,
                row_offset: 1,
                offset: 1,
            });
        assert!(generated_rectilinear_plane_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            7,
            Some(&section)
        )
        .expect("admitted extent")
        .is_none());

        let (scan, ir, mut section) = generated_fixture(&[(31, -6.0, false), (32, 8.0, true)], 0.0);
        section.orientation.section_flip = None;
        assert!(generated_rectilinear_plane_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            7,
            Some(&section)
        )
        .expect("admitted extent")
        .is_none());
    };
}

#[test]
fn rectilinear_extent_reconciles_native_and_transferred_planes() {
    {
        let row = |id, reversed| crate::surface::SurfaceRow {
            id,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id: 7,
            reversed,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: usize::try_from(id).expect("fixture index fits usize"),
        };
        let plane = |id, origin, normal| Surface {
            id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    origin,
                    normal,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        };
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows.extend([
            row(37, false),
            row(31, false),
            row(32, true),
            row(33, true),
            row(34, true),
            row(36, false),
            row(35, true),
        ]);
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.extend([
            Surface {
                id: SurfaceId::mint("creo:visibgeom:surface#37".to_string())
                    .expect("identity grammar"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                source_object: None,
            },
            plane(31, Point3::new(0.0, 6.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
            plane(32, Point3::new(0.0, 48.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
            plane(33, Point3::new(4.0, 48.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
            plane(
                34,
                Point3::new(-4.0, 48.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            ),
            plane(36, Point3::new(0.0, 30.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
            plane(35, Point3::new(0.0, 48.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
        ]);
        assert_eq!(
            generated_rectilinear_plane_extent(
                &scan,
                &ir,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                Some(&section())
            )
            .expect("admitted extent"),
            None
        );
        scan.surfaces.rows.retain(|row| row.id != 37);
        assert_eq!(
            generated_rectilinear_plane_extent(
                &scan,
                &ir,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                Some(&section())
            )
            .expect("admitted extent"),
            Some(expected_extent())
        );

        scan.planes
            .local_systems
            .push(crate::surface::PlaneLocalSystem {
                surface_id: 32,
                body: Vec::new(),
                slots: [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 48.0, 0.0].map(Some),
                layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
                classification: crate::surface::LocalSystemClassification::Simple,
                row_offset: 0,
                offset: 0,
            });
        assert_eq!(
            generated_rectilinear_plane_extent(
                &scan,
                &ir,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                Some(&section())
            )
            .expect("admitted extent"),
            Some(expected_extent())
        );

        let mut local_only = ir.clone();
        local_only
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| {
                surface.id
                    == SurfaceId::mint("creo:visibgeom:surface#32".to_string())
                        .expect("identity grammar")
            })
            .expect("plane surface")
            .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        assert_eq!(
            generated_rectilinear_plane_extent(
                &scan,
                &local_only,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                Some(&section())
            )
            .expect("admitted extent"),
            Some(expected_extent())
        );

        scan.planes.local_systems[0].slots[10] = Some(49.0);
        assert!(generated_rectilinear_plane_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            7,
            Some(&section())
        )
        .expect("admitted extent")
        .is_none());
    };
}
