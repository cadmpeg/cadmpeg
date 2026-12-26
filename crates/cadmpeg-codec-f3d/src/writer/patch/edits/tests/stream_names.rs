// SPDX-License-Identifier: Apache-2.0
//! The edits of a Design stream are keyed by the archive name of the stream.

use super::super::{
    validate_body_member_edits, validate_construction_recipe_edits, validate_design_type_edits,
    validate_entity_header_edits, validate_persistent_reference_edits, validate_sketch_curve_edits,
    validate_sketch_point_edits, validate_sketch_relation_edits, PatchNatives,
};
use crate::test_support::native_fixture::{decode_full, f3d_native};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh_and_protein;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::identity::RecordedValue;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;
use cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition;

const ESCAPED_FOLDER: &str = "Fusion Asset: 100%[Active]";

fn design_native_in(folder: &str) -> F3dNative {
    let generated = crate::manifest::GENERATED_DESIGN_ASSET_FOLDER;
    let source = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let native =
        cadmpeg_f3d_native::native::native_to_json_string(&f3d_native(decode_full(&source).ir()))
            .unwrap()
            .replace(
                &cadmpeg_f3d_native::ids::native_scope(generated),
                &cadmpeg_f3d_native::ids::native_scope(folder),
            )
            .replace(generated, folder);
    cadmpeg_f3d_native::native::native_from_json_str(&native).unwrap()
}

#[test]
fn design_edits_are_keyed_by_the_archive_name_of_the_stream() {
    let baseline = design_native_in(ESCAPED_FOLDER);
    let mut target = baseline.clone();
    target.persistent_references[0].value += 1;
    let recipe = &mut target.construction_recipes[0];
    recipe.record_index = recipe.record_index.map(|index| RecordedValue {
        value: 777,
        ..index
    });
    target.design_body_members[0].flags ^= 1;
    target
        .design_entity_headers
        .iter_mut()
        .find_map(|header| header.sketch_references_mut())
        .expect("a sketch entity header")
        .record_reference = Some(585);
    target
        .design_types
        .iter_mut()
        .find(|design_type| design_type.entities.values().copied().eq([33, 44]))
        .expect("the relation design type")
        .set_version(9);
    let point = &mut target.sketch_points[0];
    let mut coordinates = point.coordinates();
    coordinates.u += 12.5;
    point.try_set_coordinates(coordinates).unwrap();
    let curve = &mut target.sketch_curve_identities[0];
    let Some(SketchCurveGeometry::Arc {
        center,
        normal,
        reference_direction,
        ..
    }) = &curve.geometry
    else {
        panic!("the generated sketch curve is an arc")
    };
    curve.geometry = Some(
        SketchCurveGeometry::arc(
            center.get(),
            *normal.as_raw(),
            *reference_direction.as_raw(),
            35.0,
            0.25,
            2.75,
        )
        .expect("edited arc"),
    );
    let relation = &mut target.sketch_relations[0];
    relation.definition =
        SketchRelationDefinition::new(0x40, relation.definition.pattern().cloned())
            .expect("valid relation definition");

    let natives = PatchNatives {
        baseline: Some(&baseline),
        target: Some(&target),
    };
    macro_rules! assert_keys {
        ($($validate:ident),+ $(,)?) => {
            let keys = [$((
                stringify!($validate),
                $validate(natives).unwrap().into_keys().collect::<Vec<_>>(),
            )),+];
            for (family, streams) in keys {
                assert_eq!(streams.len(), 1, "{family}: {streams:?}");
                assert!(streams[0].starts_with(ESCAPED_FOLDER), "{family}: {streams:?}");
            }
        };
    }
    assert_keys!(
        validate_persistent_reference_edits,
        validate_construction_recipe_edits,
        validate_body_member_edits,
        validate_entity_header_edits,
        validate_design_type_edits,
        validate_sketch_point_edits,
        validate_sketch_curve_edits,
        validate_sketch_relation_edits,
    );
}
