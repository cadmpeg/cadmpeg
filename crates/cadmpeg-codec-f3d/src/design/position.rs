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
