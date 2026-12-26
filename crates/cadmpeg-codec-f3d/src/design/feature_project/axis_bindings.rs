use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::ids::{self, native_stream};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::parameters::{DesignParameter, DesignParameterOwner};

pub(in crate::design) enum AxisBinding<'a> {
    OutsideAxis,
    Unresolved,
    Bound(&'a DesignParameterOwner),
}

pub(in crate::design) struct AxisBindings<'a> {
    owners: FastMap<(&'a str, u32), Option<&'a DesignParameterOwner>>,
    parameters: FastMap<(&'a str, u32), usize>,
    scopes: FastMap<(&'a str, u32), Option<&'a DesignParameterScope>>,
}
impl<'a> AxisBindings<'a> {
    pub(in crate::design) fn new(
        native: &'a [DesignParameter],
        owners: &'a [DesignParameterOwner],
        scopes: &'a [DesignParameterScope],
    ) -> Self {
        let axes = scopes
            .iter()
            .filter(|s| s.kind() == DesignFeatureKind::WorkAxis)
            .filter_map(|s| native_stream(&s.id).map(|stream| (stream, s.record_index)))
            .collect::<FastSet<_>>();
        let mut scope_records = FastMap::default();
        for scope in scopes {
            if let Some(stream) = native_stream(&scope.id) {
                scope_records
                    .entry((stream, scope.record_index))
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(scope));
            }
        }
        let owner_keys = owners
            .iter()
            .filter_map(|owner| {
                let stream = native_stream(owner.id())?;
                axes.contains(&(stream, owner.scope_record_index()))
                    .then_some((stream, owner.record_index()))
            })
            .collect::<FastSet<_>>();
        let mut unique = FastMap::default();
        for owner in owners {
            if let Some(stream) = native_stream(owner.id()) {
                let key = (stream, owner.record_index());
                if owner_keys.contains(&key) {
                    unique
                        .entry(key)
                        .and_modify(|entry| *entry = None)
                        .or_insert(Some(owner));
                }
            }
        }
        let mut parameters = FastMap::default();
        for parameter in native {
            let stream = native_stream(&parameter.id).unwrap_or(ids::DEFAULT_STREAM);
            *parameters
                .entry((stream, parameter.record_index))
                .or_insert(0usize) += 1;
        }
        Self {
            owners: unique,
            parameters,
            scopes: scope_records,
        }
    }
    pub(in crate::design) fn owner(
        &self,
        stream: &str,
        index: u32,
        parameter: u32,
    ) -> AxisBinding<'a> {
        let key = (stream, index);
        if !self.owners.contains_key(&key) {
            return AxisBinding::OutsideAxis;
        }
        match self.owners.get(&key).copied().flatten().filter(|owner| {
            owner.parameter_record_index() == parameter
                && self.parameters.get(&(stream, parameter)) == Some(&1)
                && self
                    .scopes
                    .get(&(stream, owner.scope_record_index()))
                    .copied()
                    .flatten()
                    .is_some_and(|scope| scope.names_owner(owner))
        }) {
            Some(owner) => AxisBinding::Bound(owner),
            None => AxisBinding::Unresolved,
        }
    }
}
