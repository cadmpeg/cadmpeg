// SPDX-License-Identifier: Apache-2.0
//! The construction scope that the persistent identity of a datum entity names.

use std::collections::HashMap;

use crate::ids::native_stream;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// The records of the `WorkPlane` scopes by the identities that name them, in
/// each Design stream.
pub(crate) struct EntityScopes {
    work_planes: HashMap<String, HashMap<u32, u32>>,
}

impl EntityScopes {
    pub(crate) fn new(scopes: &[DesignParameterScope]) -> Self {
        let mut work_planes = HashMap::<String, HashMap<u32, u32>>::new();
        let mut unbound = Vec::new();
        for scope in scopes
            .iter()
            .filter(|scope| scope.kind() == DesignFeatureKind::WorkPlane)
        {
            let Some(stream) = native_stream(&scope.id) else {
                continue;
            };
            let entity = scope
                .work_plane_frame()
                .and_then(|frame| frame.work_plane_entity);
            match entity {
                Some(entity) => {
                    work_planes
                        .entry(stream.to_owned())
                        .or_default()
                        .insert(entity, scope.record_index);
                }
                None => unbound.push((stream, scope.record_index)),
            }
        }
        for (stream, record) in unbound {
            if let Some(before) = record.checked_sub(1) {
                work_planes
                    .entry(stream.to_owned())
                    .or_default()
                    .entry(before)
                    .or_insert(record);
            }
        }
        Self { work_planes }
    }

    /// The record of the `WorkPlane` scope that `identity` names in `stream`:
    /// the scope whose entity it is, or else the scope at the record after it
    /// whose entity is unknown.
    pub(crate) fn work_plane(&self, stream: &str, identity: u64) -> Option<u32> {
        let identity = u32::try_from(identity).ok()?;
        self.work_planes.get(stream)?.get(&identity).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::EntityScopes;
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

    const STREAM: &str = "f3d:Design/BulkStream.dat";

    fn work_plane(stream: &str, record: u32, entity: Option<u32>) -> DesignParameterScope {
        let mut plane = DesignParameterScope::empty(
            &format!("{stream}:design-parameter-scope#{record}"),
            DesignFeatureKind::WorkPlane,
            record,
        );
        plane.with_work_plane_transform(
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
        );
        plane.work_plane_frame_mut().unwrap().work_plane_entity = entity;
        plane
    }

    #[test]
    fn an_identity_names_the_scope_that_its_entity_references() {
        // The entity 41 stands directly before the scope of the entity 40.
        let scopes = EntityScopes::new(&[
            work_plane(STREAM, 42, Some(40)),
            work_plane(STREAM, 43, Some(41)),
        ]);
        assert_eq!(scopes.work_plane(STREAM, 40), Some(42));
        assert_eq!(scopes.work_plane(STREAM, 41), Some(43));
        assert_eq!(scopes.work_plane(STREAM, 42), None);
    }

    #[test]
    fn an_identity_names_the_next_scope_only_where_the_entity_of_the_scope_is_unknown() {
        assert_eq!(
            EntityScopes::new(&[work_plane(STREAM, 42, None)]).work_plane(STREAM, 41),
            Some(42)
        );
        assert_eq!(
            EntityScopes::new(&[work_plane(STREAM, 42, Some(30))]).work_plane(STREAM, 41),
            None
        );
        for scopes in [
            [
                work_plane(STREAM, 42, None),
                work_plane(STREAM, 45, Some(41)),
            ],
            [
                work_plane(STREAM, 45, Some(41)),
                work_plane(STREAM, 42, None),
            ],
        ] {
            assert_eq!(EntityScopes::new(&scopes).work_plane(STREAM, 41), Some(45));
        }
    }

    #[test]
    fn an_identity_names_a_scope_of_its_own_stream_and_kind() {
        let sketch = DesignParameterScope::empty(
            &format!("{STREAM}:design-parameter-scope#52"),
            DesignFeatureKind::Sketch,
            52,
        );
        let scopes = EntityScopes::new(&[work_plane(STREAM, 42, Some(40)), sketch]);
        assert_eq!(scopes.work_plane("f3d:Other/BulkStream.dat", 40), None);
        assert_eq!(scopes.work_plane(STREAM, 51), None);
        assert_eq!(scopes.work_plane(STREAM, u64::MAX), None);
    }
}
