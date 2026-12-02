use crate::design::components::paths::LocalOccurrencePaths;
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::features::tree::{CapturedComponentPosition, CapturedPositionTransform};
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::transform::Transform;

const DESIGN_LENGTH_TO_MILLIMETRE: f64 = 10.0;

pub(crate) fn project(scope: &DesignParameterScope) -> Option<FeatureDefinition> {
    let captured = scope.captured_positions.as_ref()?;
    let native_scope = cadmpeg_ir::ids::NativeId::mint(scope.id.clone()).ok()?;
    let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
    let positions = captured
        .rows
        .iter()
        .enumerate()
        .map(|(ordinal, position)| {
            let affine = if let Some(matrix) = &position.matrix {
                let values = matrix.value.map(cadmpeg_ir::scalar::FiniteReal::get);
                if values[12..] == [0.0, 0.0, 0.0, 1.0] {
                    let mut rows =
                        std::array::from_fn(|r| std::array::from_fn(|c| values[r * 4 + c]));
                    for row in &mut rows {
                        row[3] *= DESIGN_LENGTH_TO_MILLIMETRE;
                    }
                    Transform::affine(rows)
                } else {
                    None
                }
            } else {
                Some(Transform::identity())
            };
            let transform = match affine {
                Some(transform) => CapturedPositionTransform::Affine { transform },
                None => CapturedPositionTransform::Native {
                    scope: native_scope.clone(),
                    row: ordinal,
                },
            };
            let selector = cadmpeg_ir::ids::NativeId::mint(format!(
                "{stream}:design-record#{}",
                position.target.value
            ))
            .ok()?;
            Some(CapturedComponentPosition {
                selector,
                occurrence: None,
                transform,
            })
        })
        .collect::<Option<Vec<_>>>();
    let positions = positions?;
    Some(FeatureDefinition::Operation(
        FeatureOperation::CapturedComponentPositions { positions },
    ))
}

pub(crate) fn bind_occurrences(scopes: &mut [DesignParameterScope], paths: &LocalOccurrencePaths) {
    for scope in scopes.iter_mut() {
        let Some(captured) = &mut scope.captured_positions else {
            continue;
        };
        let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
        let bindings = captured
            .paths
            .iter()
            .map(|path| {
                if !path.occurrence_lists().is_empty() {
                    return None;
                }
                let keys = path
                    .occurrence_guids()
                    .iter()
                    .map(|key| key.value.as_str().to_ascii_lowercase())
                    .collect::<Vec<_>>();
                let (id, consumed) = paths.resolve(stream, &keys)?;
                (consumed == keys.len()).then_some(id)
            })
            .collect::<Vec<_>>();
        for row in &mut captured.rows {
            row.occurrence = row
                .path_index
                .and_then(|index| bindings.get(index))
                .cloned()
                .flatten();
        }
    }
}

pub(crate) fn arena(features: &mut [Feature], scopes: &[DesignParameterScope]) {
    let captured_scopes = scopes
        .iter()
        .filter_map(|scope| Some((scope.id.as_str(), scope.captured_positions.as_ref()?)))
        .collect::<std::collections::BTreeMap<_, _>>();
    for feature in features {
        let Some(captured) = feature
            .native_ref
            .as_deref()
            .and_then(|id| captured_scopes.get(id))
        else {
            continue;
        };
        let mut definition = feature.evaluation.definition().clone();
        let FeatureDefinition::Operation(FeatureOperation::CapturedComponentPositions {
            positions,
        }) = &mut definition
        else {
            continue;
        };
        for (position, row) in positions.iter_mut().zip(&captured.rows) {
            position.occurrence.clone_from(&row.occurrence);
        }
        feature.evaluation.set_definition(definition);
    }
}

#[cfg(test)]
mod tests;
