// SPDX-License-Identifier: Apache-2.0
//! Decode tests of a checked-valid offset surface at signed-zero distance.

use std::io::Cursor;

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SurfaceGeometry;

use crate::test_support::parasolid::{triangle_sheet, Triangle};
use crate::SldprtCodec;

#[test]
fn valid_zero_offsets_keep_the_support_parameterization() {
    for distance in [0.0, -0.0] {
        let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0; 3]).on_surface(180)]);
        nodes.offset_surface(180, 200, distance).plane(
            200,
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        );
        let file = crate::test_support::container::sldprt_with_body(&nodes.stream_body());
        let options = DecodeOptions {
            policy: DecodePolicy::service(),
            ..DecodeOptions::default()
        };
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(file), &options)
            .unwrap();
        let geometry = &decoded.ir().geometry;
        let [face] = geometry.faces.as_slice() else {
            panic!("one face for distance {distance}");
        };
        let surface = geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .expect("the face's surface");
        let SurfaceGeometry::Procedural { construction, .. } = &surface.geometry else {
            panic!("an offset construction for distance {distance}");
        };
        let procedural = geometry
            .procedural_surfaces
            .iter()
            .find(|procedural| &procedural.id == construction)
            .expect("the construction");
        let ProceduralSurfaceDefinition::Offset(offset) = procedural.definition() else {
            panic!("an offset for distance {distance}");
        };
        assert_eq!(offset.distance().get(), 0.0);
        let index = cadmpeg_ir::index::ModelIndex::build(decoded.ir());
        let point = |id: &cadmpeg_ir::ids::SurfaceId| {
            cadmpeg_ir::eval::model_surface_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &index,
                id,
                0.25,
                0.75,
            )
        };
        assert_eq!(point(&surface.id), point(offset.support()));
    }
}
