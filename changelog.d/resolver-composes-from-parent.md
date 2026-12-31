### Changed

- `EvaluationResolver::resolve_with_parent` composes a state directly from its immediate parent when the session keeps no states: the parent's records are copied once, and no arena is indexed.
