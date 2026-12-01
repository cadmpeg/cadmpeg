// SPDX-License-Identifier: Apache-2.0
//! The copy of a record that the feature arena holds. Conversion reads it;
//! `design` does not.

use std::collections::BTreeMap;

use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::{
    Feature, FeatureContent, FeatureDefinition, FeatureOperation, PrincipalPlane as ArenaPlane,
    SketchFeatureBinding, UnresolvedFamily,
};

use super::{Operation, PrincipalPlane, Record};

impl Record {
    /// The feature arena's copy. The arena carries the operations the decoder
    /// admits from design objects and no other.
    pub(crate) fn arena(&self) -> Option<Feature> {
        let operation = match &self.operation {
            Operation::Sketch(sketch) => FeatureOperation::Sketch {
                sketch: SketchFeatureBinding::Planar(Some(sketch.id.clone())),
            },
            Operation::Origin { plane } => FeatureOperation::DatumPrincipalPlane {
                plane: match plane {
                    PrincipalPlane::Xy => ArenaPlane::Top,
                    PrincipalPlane::Yz => ArenaPlane::Right,
                    PrincipalPlane::Zx => ArenaPlane::Front,
                },
            },
            Operation::Plane => FeatureOperation::Unresolved {
                family: UnresolvedFamily::DatumPlane,
            },
            _ => return None,
        };
        Some(Feature {
            product_definition: None,
            id: self.id.clone(),
            ordinal: self.ordinal,
            name: None,
            suppressed: None,
            dependencies: self.parents.iter().cloned().collect(),
            source_properties: BTreeMap::new(),
            source_tag: Some(self.class.clone()),
            source_text: None,
            source_content: FeatureContent::default(),
            evaluation: FeatureEvaluation::from_definition(FeatureDefinition::Operation(operation)),
            native_ref: Some(self.native_ref.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::features::FeatureId;
    use cadmpeg_ir::sketches::SketchId;

    use super::*;
    use crate::sketch::record::SketchRecord;

    fn arena(operation: Operation) -> Option<Feature> {
        Record {
            id: FeatureId::mint("catia:outer:feature#child").unwrap(),
            native_ref: "catia:outer:design-object#child".to_owned(),
            ordinal: 7,
            class: "class".to_owned(),
            operation,
            owner: None,
            parents: vec![FeatureId::mint("catia:outer:feature#parent").unwrap()],
        }
        .arena()
    }

    #[test]
    fn the_arena_copies_the_operations_the_decoder_admits() {
        let sketch = SketchId::mint("catia:outer:sketch#1").unwrap();
        let feature = FeatureId::mint("catia:outer:feature#child").unwrap();
        for (operation, copy) in [
            (
                Operation::Sketch(Box::new(SketchRecord {
                    id: sketch.clone(),
                    feature,
                    native_ref: "catia:outer:design-object#child".to_owned(),
                    frame: None,
                })),
                FeatureOperation::Sketch {
                    sketch: SketchFeatureBinding::Planar(Some(sketch)),
                },
            ),
            (
                Operation::Origin {
                    plane: PrincipalPlane::Zx,
                },
                FeatureOperation::DatumPrincipalPlane {
                    plane: ArenaPlane::Front,
                },
            ),
            (
                Operation::Plane,
                FeatureOperation::Unresolved {
                    family: UnresolvedFamily::DatumPlane,
                },
            ),
        ] {
            let feature = arena(operation).unwrap();
            assert_eq!(
                feature.evaluation.definition(),
                &FeatureDefinition::Operation(copy)
            );
            assert_eq!(feature.ordinal, 7);
            assert_eq!(feature.source_tag.as_deref(), Some("class"));
            assert_eq!(
                feature.native_ref.as_deref(),
                Some("catia:outer:design-object#child")
            );
            assert_eq!(
                feature.dependencies[0].as_str(),
                "catia:outer:feature#parent"
            );
        }
        assert!(arena(Operation::Shell).is_none());
    }
}
