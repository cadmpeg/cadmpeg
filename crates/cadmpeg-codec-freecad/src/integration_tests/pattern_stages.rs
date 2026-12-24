// SPDX-License-Identifier: Apache-2.0
//! The stage parameters of CC0 recipe hole grids, each a `MultiTransform` of
//! two linear patterns whose `Length` is bound to their `Occurrences`.

use std::io::Cursor;
use std::path::Path;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{CompositeStage, PatternLayout, Spacing};
use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::assert_valid_document;
use crate::FcstdCodec;

#[test]
fn a_recipe_grid_binds_each_stage_to_its_parameters() {
    for (file, counts, offset) in [("0.21.2-F05a", [3, 2], false), ("1.0.2-F05b", [4, 2], true)] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/freecad_fcstd/fixtures/recipes")
            .join(format!("{file}.FCStd"));
        let bytes = std::fs::read(path).expect("CC0 recipe");
        let decoded = FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("recipe decode");
        let ir = decoded.ir();
        assert_valid_document(ir);
        let losses = &decoded.report().losses;
        assert!(
            losses.iter().all(|loss| {
                loss.code.local_code() != "parameter.stage-not-transferred"
                    && !loss.message.contains("composite stage")
            }),
            "{file}: {losses:?}"
        );
        let (owner, layout) = ir
            .design
            .features
            .iter()
            .find_map(|feature| match &feature.definition.operation {
                FeatureOperation::Pattern(pattern) => Some((&feature.id, &pattern.layout)),
                _ => None,
            })
            .expect("multi-transform");
        let PatternLayout::Composite(stages) = layout else {
            panic!("{file}: composite")
        };
        assert_eq!(stages.len(), 2, "{file}");
        let parameter = |id: &str| {
            ir.design
                .parameters
                .iter()
                .find(|parameter| parameter.id.as_str() == id)
                .unwrap_or_else(|| panic!("{file}: {id}"))
        };
        for ((stage, object), count) in stages
            .iter()
            .zip(["LinearPattern", "LinearPatternY"])
            .zip(counts)
        {
            let CompositeStage::Linear(linear) = stage else {
                panic!("{file}: linear stage")
            };
            let Spacing::Span {
                count: Some(Dimension::Parameter(occurrences)),
                span: Some(Dimension::Parameter(length)),
            } = &linear.first.run.spacing
            else {
                panic!("{file}: {:?}", linear.first.run.spacing)
            };
            let prefix = format!("fcstd:design:parameter#{object}");
            assert_eq!(occurrences.as_str(), format!("{prefix}:Occurrences"));
            assert_eq!(length.as_str(), format!("{prefix}:Length"));
            for id in [occurrences, length] {
                assert_eq!(
                    parameter(id.as_str()).owner,
                    Some(ParameterOwner::Feature(owner.clone())),
                    "{file}"
                );
            }
            assert_eq!(
                parameter(occurrences.as_str()).value,
                Some(ParameterValue::Integer(count))
            );
            let definition = json::to_value(&parameter(length.as_str()).definition)
                .unwrap()
                .to_string();
            assert!(definition.contains(occurrences.as_str()), "{definition}");
            // FreeCAD 0.21.2 stores no Offset.
            assert_eq!(
                ir.design
                    .parameters
                    .iter()
                    .any(|parameter| parameter.id.as_str() == format!("{prefix}:Offset")),
                offset,
                "{file}"
            );
        }
    }
}
