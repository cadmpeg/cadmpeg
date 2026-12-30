use crate::design::components::paths::LocalOccurrencePaths;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

pub(crate) fn bind_occurrences(scopes: &mut [DesignParameterScope], paths: &LocalOccurrencePaths) {
    for scope in scopes.iter_mut() {
        let Some(captured) = &mut scope.captured_positions else {
            continue;
        };
        let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id)
            .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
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

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::ids::OccurrenceId;
    use cadmpeg_ir::products::Occurrence;
    use cadmpeg_ir::transform::Transform;

    const OUTER: &str = "11111111-2222-4333-8444-555555555555";
    const OTHER: &str = "66666666-7777-4888-9999-aaaaaaaaaaaa";
    const INNER: &str = "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff";
    const MOVED: [[f64; 4]; 4] = [
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 1.0, 0.0, -3.0],
        [0.0, 0.0, 1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    fn binding(keys: &[&str], sources: &[(&str, Option<usize>)]) -> Option<OccurrenceId> {
        let stream = "f3d:Design/BulkStream.dat";
        let references = sources
            .iter()
            .enumerate()
            .map(|(ordinal, (key, _))| {
                json::from_value::<cadmpeg_f3d_native::records::xref::XrefReference>(
                    cadmpeg_core::json!({
                        "id": format!("f3d:xref:reference#{ordinal}"), "ordinal": ordinal,
                        "from": "root.f3d", "relative_path": "part.f3d",
                        "neutron_role": "same-role", "neutron_data": "",
                        "placement_source": {
                            "stream": stream, "carrier_record_index": 100 + ordinal,
                            "occurrence_guid": key
                        }
                    }),
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        let mut occurrences = references
            .iter()
            .enumerate()
            .map(|(ordinal, reference)| {
                let mut occurrence = Occurrence::new(
                    OccurrenceId::mint(format!("f3d:model:occurrence#synthetic-{ordinal}"))
                        .unwrap(),
                    crate::xref::document_definition_id("part.f3d"),
                    Some(if ordinal == 1 {
                        Transform::from_matrix(MOVED).unwrap()
                    } else {
                        Transform::identity()
                    }),
                );
                occurrence.native_ref = cadmpeg_ir::native::native_record_id(reference.id.clone());
                occurrence
            })
            .collect::<Vec<_>>();
        let parents = sources
            .iter()
            .map(|(_, parent)| *parent)
            .collect::<Vec<_>>();
        let definitions = crate::tree::owned_by(&mut occurrences, &parents);
        let original = occurrences.clone();
        let paths = LocalOccurrencePaths::new(&[], &references, &definitions, &occurrences, &[]);
        let (mut bytes, mut scope, mut types) =
            crate::test_support::position::fixture(&[Some(MOVED)]);
        crate::test_support::position::append_identity_locator_path(
            &mut bytes, &mut types, 6, keys,
        );
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let captured = crate::test_support::with_decode_context(|ctx| {
            crate::design::decode::scopes::position::decode(
                ctx, &bytes, &records, &scope, &types, None,
            )
            .unwrap()
            .unwrap()
            .0
        });
        let matrix = captured.rows[0].matrix;
        scope.captured_positions = Some(Box::new(captured));
        bind_occurrences(std::slice::from_mut(&mut scope), &paths);
        let captured = scope.captured_positions.as_ref().unwrap();
        assert_eq!(captured.rows[0].target.value, 700);
        assert_eq!(captured.rows[0].matrix, matrix);
        assert_eq!(occurrences, original);
        captured.rows[0].occurrence.clone()
    }

    #[test]
    fn a_captured_row_names_the_one_occurrence_of_its_path() {
        assert_eq!(
            binding(&[OUTER], &[(OUTER, None)]),
            Some(OccurrenceId::mint("f3d:model:occurrence#synthetic-0").unwrap())
        );
    }

    #[test]
    fn two_matches_stay_native_even_when_only_one_pose_equals_the_row_matrix() {
        assert_eq!(binding(&[OUTER], &[(OUTER, None), (OUTER, None)]), None);
    }

    #[test]
    fn the_complete_nested_path_selects_one_of_two_leaf_keys() {
        let sources = [
            (OUTER, None),
            (OTHER, None),
            (INNER, Some(0)),
            (INNER, Some(1)),
        ];
        assert_eq!(
            binding(&[OUTER, INNER], &sources),
            Some(OccurrenceId::mint("f3d:model:occurrence#synthetic-2").unwrap())
        );
        assert_eq!(binding(&[INNER], &sources), None);
        assert_eq!(binding(&[OUTER, OTHER], &sources), None);
    }
}
