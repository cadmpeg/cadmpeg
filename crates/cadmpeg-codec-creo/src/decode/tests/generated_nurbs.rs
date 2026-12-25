// SPDX-License-Identifier: Apache-2.0
//! Tests: generated nurbs.

use crate::decode::operation::ExtrudeExtent;
use crate::decode::section::SectionGeometry;
use crate::decode::sketch::geometry::section_line_geometry;
use crate::decode::sweep::extent::generated_nurbs_translation_extent;
use crate::decode::sweep::extent::nurbs_translation_span;
use crate::test_support::feature_segment;
use crate::test_support::model_surface;
use crate::test_support::plane_geometry;
use crate::test_support::surface_row;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::NonZeroLength;
use std::collections::BTreeMap;

#[test]
fn generated_nurbs_translations_define_a_blind_extrusion() {
    {
        let translated_surface = |last_z| {
            NurbsSurface::from_lanes(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 2.0)],
                        vec![Point3::new(1.0, 1.0, 0.0), Point3::new(1.0, 1.0, 2.0)],
                        vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 0.0, last_z)],
                    ],
                    None,
                ),
                false,
            )
            .expect("valid translated surface")
        };
        let span = nurbs_translation_span(&translated_surface(2.0)).expect("admitted extent");
        assert_eq!(span.vector, [0.0, 0.0, 2.0]);
        assert_eq!(
            span.starts,
            vec![[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0]]
        );
        assert!(nurbs_translation_span(&translated_surface(3.0)).is_none());

        let row = |id, kind: crate::surface::SurfaceKind| {
            surface_row(
                id,
                kind,
                7,
                usize::try_from(id).expect("fixture index fits usize"),
            )
        };
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows.extend([
            row(
                31,
                crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
            ),
            row(32, crate::surface::SurfaceKind::Plane),
            row(33, crate::surface::SurfaceKind::Plane),
            row(
                34,
                crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
            ),
            row(35, crate::surface::SurfaceKind::Plane),
        ]);
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.extend([
            Surface {
                id: SurfaceId::mint("creo:visibgeom:surface#31".to_string())
                    .expect("identity grammar"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                    translated_surface(2.0),
                )),
                source_object: None,
            },
            model_surface(
                32,
                plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ),
            model_surface(
                33,
                plane_geometry([0.0, 0.0, 2.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
            ),
            Surface {
                id: SurfaceId::mint("creo:visibgeom:surface#34".to_string())
                    .expect("identity grammar"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                source_object: None,
            },
            Surface {
                id: SurfaceId::mint("creo:visibgeom:surface#35".to_string())
                    .expect("identity grammar"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                source_object: None,
            },
        ]);
        assert_eq!(
            generated_nurbs_translation_extent(
                &scan,
                &ir,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                None
            )
            .expect("admitted extent"),
            Some((
                ExtrudeExtent::OneSided(NonZeroLength::new(2.0).expect("nonzero length fixture")),
                [0.0, 0.0, 1.0],
            ))
        );

        let ambiguous = NurbsSurface::from_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                translated_surface(2.0).v_degree(),
                translated_surface(2.0).v_knots().to_vec(),
                false,
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                translated_surface(2.0).pole_grid().raw_points()[..2].to_vec(),
                None,
            ),
            false,
        )
        .expect("valid ambiguous translation surface");
        assert!(nurbs_translation_span(&ambiguous).is_none());
    };
}

#[test]
fn section_line_requires_two_solved_points() {
    let segment = feature_segment(
        crate::feature::definitions::FeatureSegmentKind::Line([7, 9]),
        12,
        40,
    );
    let mut points = BTreeMap::from([(7, [2.0, 3.0])]);
    assert!(section_line_geometry(&points, &segment).is_none());
    points.insert(9, [5.0, 8.0]);
    assert_eq!(
        section_line_geometry(&points, &segment),
        Some(
            SectionGeometry::line(
                cadmpeg_ir::math::Point2::new(2.0, 3.0),
                cadmpeg_ir::math::Point2::new(5.0, 8.0)
            )
            .expect("valid test fixture")
        )
    );
    points.insert(9, [2.0, 3.0]);
    assert!(section_line_geometry(&points, &segment).is_none());
    points.insert(9, [2.0 + 1e-13, 3.0]);
    assert!(section_line_geometry(&points, &segment).is_none());
    points.insert(9, [2.0 + 1.0e-10, 3.0]);
    assert!(section_line_geometry(&points, &segment).is_some());
}
