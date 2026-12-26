// SPDX-License-Identifier: Apache-2.0

use super::{
    neutral_parameter, raw_parameter, reference, reference_list, test_feature, test_label,
    test_property,
};
use crate::design::{ParameterValue, ReadParameter};
use crate::feature::{
    FeatureInventory, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty,
    PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily, ProjectedSketches, CHAMFER_CLASS_ID,
};
use crate::test_support::split::index_list;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::scalar::{Angle, Length};

fn chamfer_properties(form: u16) -> Vec<PmDcFeatureProperty> {
    vec![
        test_property(
            1,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::EdgeCollection,
                items: reference_list(&[3]),
            },
        ),
        test_property(
            2,
            PmDcFeaturePropertyKind::EdgeItem {
                index_references: index_list(&[1]),
                index_reference_value: -1,
                value: 0,
            },
        ),
        test_property(
            3,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items: reference_list(&[5]),
            },
        ),
        test_property(
            4,
            PmDcFeaturePropertyKind::FaceItem {
                index_references: index_list(&[2]),
            },
        ),
        test_property(
            5,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Chamfer,
                type_value: 2,
                value: form,
            },
        ),
        test_property(
            6,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: true,
            },
        ),
        test_property(
            7,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(&[9]),
            },
        ),
        test_property(
            8,
            PmDcFeaturePropertyKind::SurfaceBody {
                body: reference(30),
            },
        ),
    ]
}

fn chamfer_source(ordinal: u32) -> PmDcFeature {
    test_feature(
        ordinal,
        12,
        &[
            (0, 1),
            (1, 3),
            (2, 40),
            (3, 41),
            (4, 5),
            (5, 6),
            (10, 42),
            (11, 7),
        ],
    )
}

fn dimensions(
    raw: &[crate::design::PmDcParameter; 3],
    second: f64,
    angle: f64,
) -> Vec<ReadParameter> {
    vec![
        neutral_parameter(
            &raw[0],
            ParameterValue::Length(Length::new(2.0).expect("length")),
        ),
        neutral_parameter(
            &raw[1],
            ParameterValue::Length(Length::new(second).expect("length")),
        ),
        neutral_parameter(
            &raw[2],
            ParameterValue::Angle(Angle::new(angle).expect("angle")),
        ),
    ]
}

#[test]
fn unresolved_chamfer_dimensions_remain_in_loss_count_after_ordinal_filtering() {
    let raw = [raw_parameter(40), raw_parameter(41), raw_parameter(42)];
    let design = crate::design::DesignInventory {
        parameters: raw.to_vec(),
        expressions: Vec::new(),
        units: Vec::new(),
        parameter_tables: Vec::new(),
        model_roots: Vec::new(),
        brep_segments: Vec::new(),
        issues: Vec::new(),
        opaque_base_units: std::collections::HashMap::default(),
        assembly: crate::design::AssemblyDesignRecords::default(),
        display_units: crate::design::DocumentDisplayUnits::default(),
    };
    let sketch = crate::sketch::SketchInventory {
        projection_links: Vec::new(),
        edge_items: Vec::new(),
        selector_sources: Vec::new(),
        sketches: Vec::new(),
        entities: Vec::new(),
        transforms: Vec::new(),
        directions: Vec::new(),
        constraints: Vec::new(),
        text_members: Vec::new(),
        patterns: Vec::new(),
        block_definitions: Vec::new(),
        block_folders: Vec::new(),
        issues: Vec::new(),
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    for (form, second, duplicate, expected_count, expected_features) in [
        (1, 2.0, false, 1, 1),
        (2, 3.0, false, 1, 1),
        (2, 2.0, false, 0, 1),
        (1, 2.0, true, 2, 0),
    ] {
        let mut inventory = FeatureInventory {
            record_types: std::collections::HashMap::new(),
            features: vec![chamfer_source(100)],
            pattern_features: Vec::new(),
            terminators: Vec::new(),
            properties: chamfer_properties(form),
            dimensions: Vec::new(),
            labels: vec![test_label(100, 1, CHAMFER_CLASS_ID, &[])],
            entity_style_links: Vec::new(),
            kernel_entity_links: Vec::new(),
            work_planes: Vec::new(),
            issues: Vec::new(),
            edge_inputs: crate::feature::edge_selection::EdgeInventory::default(),
            ..Default::default()
        };
        if duplicate {
            inventory.features.push(chamfer_source(101));
            inventory
                .labels
                .push(test_label(101, 1, CHAMFER_CLASS_ID, &[]));
        }
        let neutral = dimensions(&raw, second, 0.5);
        let projected = crate::feature::project(
            &ctx,
            &inventory,
            &design,
            &sketch,
            &crate::sketch::spatial::Inventory::default(),
            &neutral,
            &ProjectedSketches {
                sketches: &[],
                entities: &[],
                open_sketches: &[],
                open_entities: &[],
                profile_bodies: &[],
                result_model: None,
                result_states: None,
            },
        )
        .expect("feature projection");
        assert_eq!(projected.unresolved_features, expected_count);
        assert_eq!(projected.nodes.len(), expected_features);
        assert_eq!(projected.results.len(), expected_features);
    }
}
