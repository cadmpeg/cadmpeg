// SPDX-License-Identifier: Apache-2.0
//! Sketch profile fixtures for counted partial-curve selections.

use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchFrame, SketchGeometry};
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

pub(crate) fn line(start: (f64, f64), end: (f64, f64)) -> SketchGeometry {
    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
}

/// The placement of the Sketch of the fixtures.
pub(crate) fn sketch_placement() -> DesignSketchPlacement {
    DesignSketchPlacement {
        id: "f3d:Design/BulkStream.dat:placement#20".into(),
        scope_record_index: Some(7),
        entity_id: crate::records::identity::DesignEntityId::from_parts("0", 42),
        display_name: None,
        visibility: None,
        class_tag: "277".to_owned().try_into().unwrap(),
        record_index: 20,
        paired_class_tag: "277".to_owned().try_into().unwrap(),
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
    }
}

/// The fixture whose counted members carry a primary curve identity, traversal
/// direction flag, and `[ordinal, count]` piece words.
pub(crate) fn fixture_with_pieces(
    geometry: Vec<SketchGeometry>,
    profile_entities: &[&[usize]],
    members: &[(u32, bool, [u32; 2])],
) -> (
    Sketch,
    Vec<SketchEntity>,
    Vec<SketchCurveIdentity>,
    DesignParameterScope,
) {
    let sketch_id = crate::record_ids::neutral_sketch_id(&sketch_placement());
    let mut entities = Vec::new();
    let mut curves = Vec::new();
    for (index, geometry) in geometry.into_iter().enumerate() {
        let primary = u32::try_from(index + 1).unwrap();
        entities.push(SketchEntity::new(
            crate::ids::neutral_sketch_curve_id(&sketch_id, u64::from(primary), 0),
            sketch_id.clone(),
            geometry,
        ));
        curves.push(SketchCurveIdentity {
            id: format!("f3d:Design/BulkStream.dat:curve#{primary}"),
            record_index: primary,
            owner_reference: Some(42),
            geometry_group: None,
            class_tag: "300".to_owned().try_into().unwrap(),
            byte_offset: 0,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(u64::from(primary)).unwrap(),
            secondary_id: 0,
            geometry: None,
            planar_z_noise: None,
            tail_marker: None,
            construction: None,
            fixed: None,
        });
    }
    let profiles = profile_entities
        .iter()
        .map(|indices| {
            indices
                .iter()
                .map(|index| SketchEntityUse {
                    entity: entities[*index].id().clone(),
                    reversed: false,
                })
                .collect()
        })
        .collect();
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: SketchFrame::new(
            Point3::new(0.0, 0.0, 10.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles,
        native_ref: None,
    };
    let members = members
        .iter()
        .map(|(primary, reversed, [ordinal, count])| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": primary,
                "curve_primary_id_offset": 4,
                "incidence_words": [0, 0, 0, u32::from(*reversed), ordinal, count, 0, 0],
                "incidence_words_offset": 8,
            })
        })
        .collect::<Vec<_>>();
    let operand: DesignSketchProfileOperand = json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 100, "byte_offset": 10,
        "class_tag": "301", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20, "entity_id": "0_42", "entity_suffix": 42,
        "entity_reference_offset": 100, "paired_class_tag": "259", "paired_byte_offset": 200,
        "region_selection": {
            "record_index": 103, "byte_offset": 300, "class_tag": "302", "region_count_offset": 336,
            "regions": [{"member_count_offset": 340, "members": members}],
            "companion_class_tag": "260", "companion_byte_offset": 700,
        }
    }))
    .unwrap();
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#10",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: Some(operand),
            ..DesignExtrudeScope::default()
        })),
        10,
    );
    (sketch, entities, curves, scope)
}
