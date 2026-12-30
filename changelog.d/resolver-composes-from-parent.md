### Changed

- `EvaluationResolver::resolve_with_parent` composes a state directly from its immediate parent when the session keeps no states: each record is copied once, and the whole state is not indexed.
