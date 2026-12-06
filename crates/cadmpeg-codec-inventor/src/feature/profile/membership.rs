// SPDX-License-Identifier: Apache-2.0
//! Selected profile membership for persistent curve names.

use crate::feature::maps::{ProfileRead, RegionRead};
use crate::sketch::read::ReadSketch;

use super::ProfileIndex;

impl ProfileIndex<'_> {
    /// Every associative curve name of `sketch` that `profile` selects,
    /// ascending.
    pub(in crate::feature) fn curve_names(
        &self,
        token: &str,
        ordinal: u32,
        sketch: &ReadSketch,
        profile: &ProfileRead,
    ) -> Vec<i64> {
        let mut names = self
            .curves
            .keys()
            .filter(|(key_token, key_ordinal, _)| *key_token == token && *key_ordinal == ordinal)
            .map(|(_, _, name)| *name)
            .filter(|name| self.contains_curve_name(token, ordinal, sketch, profile, *name))
            .collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        names
    }

    pub(in crate::feature) fn contains_curve_name(
        &self,
        token: &str,
        ordinal: u32,
        sketch: &ReadSketch,
        profile: &ProfileRead,
        name: i64,
    ) -> bool {
        let Some(id) = self
            .curves
            .get(&(token, ordinal, name))
            .and_then(Option::as_deref)
        else {
            return false;
        };
        let Some(entity) = self.by_id.get(id) else {
            return false;
        };
        if entity.sketch != sketch.id || entity.construction {
            return false;
        }
        contains_entity(profile, &sketch.id, id)
    }
}

fn contains_entity(
    profile: &ProfileRead,
    sketch_id: &cadmpeg_ir::design::ids::SketchId,
    entity: &str,
) -> bool {
    let ProfileRead::Regions { sketch, regions } = profile else {
        return false;
    };
    sketch == sketch_id
        && regions.iter().any(|region| match region {
            RegionRead::Loops { outer, holes, .. } => std::iter::once(outer)
                .chain(holes)
                .flatten()
                .any(|of| of.as_str() == entity),
            RegionRead::Trimmed { outer, holes } => std::iter::once(outer)
                .chain(holes)
                .flatten()
                .any(|piece| piece.entity.as_str() == entity),
        })
}

#[cfg(test)]
mod tests;
