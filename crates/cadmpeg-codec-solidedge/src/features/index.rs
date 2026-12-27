// SPDX-License-Identifier: Apache-2.0
//! Feature lookup by source object identifier.

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::document::CadIr;

use crate::feature_list::feature_id;

pub(crate) struct FeatureIndex {
    positions: BTreeMap<FeatureId, usize>,
}

impl FeatureIndex {
    pub(crate) fn of(ir: &CadIr) -> Self {
        let mut positions = BTreeMap::new();
        for (at, feature) in ir.design.features.iter().enumerate() {
            positions.entry(feature.id.clone()).or_insert(at);
        }
        Self { positions }
    }

    pub(crate) fn get_mut<'f>(&self, ir: &'f mut CadIr, object: u32) -> Option<&'f mut Feature> {
        let id = feature_id(object);
        let feature = ir.design.features.get_mut(*self.positions.get(&id)?)?;
        (feature.id == id).then_some(feature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::feature::{FeatureDefinition, FeatureOperation, OperationFamily};

    fn feature(object: u32) -> Feature {
        Feature::new(
            feature_id(object),
            FeatureDefinition::new(FeatureOperation::unresolved(OperationFamily::Extrude)),
        )
    }

    #[test]
    fn a_stale_position_never_returns_another_feature() {
        let mut ir = CadIr::empty();
        ir.design.features.extend([feature(1), feature(2)]);
        let index = FeatureIndex::of(&ir);
        assert_eq!(
            index.get_mut(&mut ir, 1).map(|f| f.id.clone()),
            Some(feature_id(1))
        );
        ir.design.features.swap(0, 1);
        assert!(index.get_mut(&mut ir, 1).is_none());
        assert!(index.get_mut(&mut ir, 2).is_none());
        ir.design.features.clear();
        assert!(index.get_mut(&mut ir, 1).is_none());
    }
}
