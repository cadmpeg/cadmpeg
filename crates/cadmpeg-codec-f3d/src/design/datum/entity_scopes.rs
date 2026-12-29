// SPDX-License-Identifier: Apache-2.0
//! The construction scope that the persistent identity of a datum entity names.

use std::collections::HashMap;

use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// The records of scopes by the identities that name them, in each Design
/// stream.
type Named = HashMap<String, HashMap<u32, u32>>;

/// The `WorkPlane`, `WorkAxis`, and `WorkPoint` scopes by the identities that name them.
pub(crate) struct EntityScopes {
    planes: Named,
    axes: Named,
    points: Named,
}

impl EntityScopes {
    pub(crate) fn new(scopes: &[DesignParameterScope]) -> Self {
        Self {
            planes: named(scopes, &DesignFeatureKind::WorkPlane, |scope| {
                scope.work_plane_frame()?.work_plane_entity
            }),
            axes: named(scopes, &DesignFeatureKind::WorkAxis, |scope| {
                scope.work_axis_construction()?.axis_entity
            }),
            points: named(scopes, &DesignFeatureKind::WorkPoint, |_| None),
        }
    }

    /// The record of the `WorkPlane` scope that `identity` names in `stream`:
    /// the scope whose entity it is, or else the scope at the record after it
    /// whose entity is unknown.
    pub(crate) fn work_plane(&self, stream: &str, identity: u64) -> Option<u32> {
        record(&self.planes, stream, identity)
    }

    /// The record of the `WorkAxis` scope that `identity` names in `stream`, as
    /// [`Self::work_plane`] gives it.
    pub(crate) fn work_axis(&self, stream: &str, identity: u64) -> Option<u32> {
        record(&self.axes, stream, identity)
    }

    /// The record of the `WorkPoint` scope that `identity` names in `stream`, as
    /// [`Self::work_plane`] gives it.
    pub(crate) fn work_point(&self, stream: &str, identity: u64) -> Option<u32> {
        record(&self.points, stream, identity)
    }
}

fn record(named: &Named, stream: &str, identity: u64) -> Option<u32> {
    let identity = u32::try_from(identity).ok()?;
    named.get(stream)?.get(&identity).copied()
}

/// The scopes of `kind` by the identities that name them, where `entity` gives
/// the entity of a scope.
fn named(
    scopes: &[DesignParameterScope],
    kind: &DesignFeatureKind,
    entity: impl Fn(&DesignParameterScope) -> Option<u32>,
) -> Named {
    let mut named = Named::new();
    let mut unbound = Vec::new();
    for scope in scopes.iter().filter(|scope| scope.kind() == *kind) {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        match entity(scope) {
            Some(entity) => {
                named
                    .entry(stream.to_owned())
                    .or_default()
                    .insert(entity, scope.record_index);
            }
            None => unbound.push((stream, scope.record_index)),
        }
    }
    for (stream, record) in unbound {
        if let Some(before) = record.checked_sub(1) {
            named
                .entry(stream.to_owned())
                .or_default()
                .entry(before)
                .or_insert(record);
        }
    }
    named
}

#[cfg(test)]
mod tests {
    use super::EntityScopes;
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayload,
    };
    use cadmpeg_f3d_native::records::feature::work_axes::DesignWorkAxisConstruction;

    const STREAM: &str = "f3d:Design/BulkStream.dat";

    fn work_plane(stream: &str, record: u32, entity: Option<u32>) -> DesignParameterScope {
        let mut plane = DesignParameterScope::try_empty(
            &format!("{stream}:design-parameter-scope#{record}"),
            DesignFeatureKind::WorkPlane,
            record,
        )
        .unwrap();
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
    fn an_axis_identity_names_the_work_axis_that_references_it() {
        let work_axis = |record: u32, axis_entity: Option<u32>| {
            DesignParameterScope::try_empty(
                &format!("{STREAM}:design-parameter-scope#{record}"),
                DesignScopePayload::WorkAxis(Some(DesignWorkAxisConstruction {
                    axis_entity,
                    ..Default::default()
                })),
                record,
            )
            .unwrap()
        };
        let scopes = EntityScopes::new(&[
            work_axis(42, Some(40)),
            work_axis(52, None),
            work_plane(STREAM, 62, Some(61)),
        ]);
        assert_eq!(scopes.work_axis(STREAM, 40), Some(42));
        assert_eq!(scopes.work_axis(STREAM, 41), None);
        assert_eq!(scopes.work_axis(STREAM, 51), Some(52));
        assert_eq!(scopes.work_axis(STREAM, 61), None);
        assert_eq!(scopes.work_plane(STREAM, 40), None);
    }

    #[test]
    fn an_identity_names_a_scope_of_its_own_stream_and_kind() {
        let sketch = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#52"),
            DesignFeatureKind::Sketch,
            52,
        )
        .unwrap();
        let scopes = EntityScopes::new(&[work_plane(STREAM, 42, Some(40)), sketch]);
        assert_eq!(scopes.work_plane("f3d:Other/BulkStream.dat", 40), None);
        assert_eq!(scopes.work_plane(STREAM, 51), None);
        assert_eq!(scopes.work_plane(STREAM, u64::MAX), None);
    }
}
