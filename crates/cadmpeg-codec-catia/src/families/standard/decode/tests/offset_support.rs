// SPDX-License-Identifier: Apache-2.0

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{IncreasingParameterInterval, UnitVector3};
use cadmpeg_ir::AnnotationBuilder;

use crate::families::b5::transfer::{
    ResolvedExtrusionDirectrix, ResolvedExtrusionSupport, ResolvedExtrusionSurface,
    ResolvedOffsetSupport,
};
use crate::families::standard::decode::standard_offset_support;

#[test]
fn two_offsets_of_one_extrusion_share_its_surface() {
    let range = IncreasingParameterInterval::new([0.0, 1.0]).expect("a range");
    let extrusion = ResolvedExtrusionSurface {
        surface_object_id: 7,
        directrix_object_id: 8,
        directrix_parameter_range: range,
        direction: UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("an axis"),
        parameter_bounds: [range, range],
        directrix: ResolvedExtrusionDirectrix::SurfaceCurve {
            support: ResolvedExtrusionSupport {
                surface_object_id: 9,
                surface: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            },
            curve: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        },
    };
    crate::test_support::with_entity_limit(u64::MAX, |ctx| {
        let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
        let mut ir = CadIr::empty();
        let mut annotations = AnnotationBuilder::new();
        let (mut surfaces, mut supports) = (Vec::new(), HashMap::new());
        let (mut definitions, mut directrices) = (HashMap::new(), HashSet::new());
        let ids = [(); 2].map(|()| {
            standard_offset_support(
                &mut ir,
                &mut annotations,
                (&mut surfaces, &mut supports),
                (&mut definitions, &mut directrices),
                (
                    7,
                    ResolvedOffsetSupport::Extrusion(Box::new(extrusion.clone())),
                ),
                &mut admission,
            )
            .expect("a support surface")
        });
        assert_eq!(ids[0], ids[1]);
        assert_eq!(surfaces.len(), 1);
        assert_eq!(ir.geometry.procedural_surfaces.len(), 1);
    });
}
