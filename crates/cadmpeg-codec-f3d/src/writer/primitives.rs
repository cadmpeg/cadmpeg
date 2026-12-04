// SPDX-License-Identifier: Apache-2.0
//! Byte and predicate helpers shared by the source-less generator and the
//! edit-and-patch engine.

use std::collections::{BTreeMap, BTreeSet};

use crate::design::configurations::{Configuration, OwnFeature, OwnParameter, ParameterCell};
use crate::native::F3dNative;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::topology::Sense;
use serde::Serialize;

pub(super) fn f3d_native(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<Option<F3dNative>, CodecError> {
    ir.native
        .namespace("f3d")
        .map(|namespace| F3dNative::load_inner(ctx, namespace))
        .transpose()
        .map_err(Into::into)
}

/// What a configuration that states no override of a feature or a parameter
/// resolves it to: the feature's own state, and the parameter's own
/// expression and value (cadir-v11.md §5.11, Resolution).
pub(super) struct Bases<'a> {
    pub(super) features: &'a BTreeMap<FeatureId, OwnFeature>,
    pub(super) parameters: &'a BTreeMap<ParameterId, OwnParameter>,
}

impl Bases<'_> {
    /// Whether `configuration` computes `feature`: its own state, else the
    /// base.
    pub(super) fn computed(
        &self,
        configuration: &Configuration,
        feature: &FeatureId,
    ) -> Option<bool> {
        configuration
            .features
            .get(feature)
            .copied()
            .or_else(|| self.features.get(feature).map(OwnFeature::computed))
    }

    /// The expression and the value of `parameter` in `configuration`: its
    /// own, else the base.
    pub(super) fn cell<'s>(
        &'s self,
        configuration: &'s Configuration,
        parameter: &ParameterId,
    ) -> Option<&'s ParameterCell> {
        configuration
            .parameters
            .get(parameter)
            .or_else(|| Some(&self.parameters.get(parameter)?.cell))
    }
}

/// The evaluation of a feature that is computed, or that is suppressed, as a
/// loss shows it.
pub(super) fn evaluation(computed: bool) -> &'static str {
    if computed {
        r#"{"kind":"active","outputs":[]}"#
    } else {
        r#"{"kind":"suppressed"}"#
    }
}

/// A field of a configuration that the written file reads back otherwise.
#[derive(Debug, PartialEq)]
pub(super) struct Difference {
    pub(super) field: String,
    pub(super) stated: Option<String>,
    pub(super) read: Option<String>,
}

impl Difference {
    /// The field `field`, whose values `stated` and `read` serialize.
    pub(super) fn of<T: Serialize>(field: String, stated: Option<&T>, read: Option<&T>) -> Self {
        let shown = |value: Option<&T>| value.and_then(|value| serde_json::to_string(value).ok());
        Self {
            field,
            stated: shown(stated),
            read: shown(read),
        }
    }
}

impl std::fmt::Display for Difference {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown = |value: &Option<String>| value.clone().unwrap_or_else(|| "absent".into());
        write!(
            formatter,
            "{} stated {}, reads back {}",
            self.field,
            shown(&self.stated),
            shown(&self.read)
        )
    }
}

/// The keys whose values `left` and `right` state otherwise.
fn differing<'k, K: Ord, V: PartialEq>(
    left: &'k BTreeMap<K, V>,
    right: &'k BTreeMap<K, V>,
) -> impl Iterator<Item = &'k K> {
    left.keys()
        .chain(right.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|key| left.get(*key) != right.get(*key))
}

/// The fields that a table row states, other than its name, which `read`
/// states otherwise than `stated`: properties, parameter expressions and
/// values, and whether each feature is computed. A configuration that states
/// no override of a feature or a parameter resolves it to its base in
/// `bases`.
pub(super) fn differences(
    stated: &Configuration,
    read: &Configuration,
    bases: &Bases<'_>,
) -> Vec<Difference> {
    let mut fields = Vec::new();
    fields.extend(differing(&stated.properties, &read.properties).map(|key| {
        Difference::of(
            format!("properties.{key}"),
            stated.properties.get(key),
            read.properties.get(key),
        )
    }));
    let parameters = stated
        .parameters
        .keys()
        .chain(read.parameters.keys())
        .collect::<BTreeSet<_>>();
    let cells = parameters
        .into_iter()
        .map(|parameter| {
            (
                parameter,
                bases.cell(stated, parameter),
                bases.cell(read, parameter),
            )
        })
        .collect::<Vec<_>>();
    for (parameter, left, right) in &cells {
        let expression = |cell: Option<&'_ ParameterCell>| cell.map(|cell| cell.expression.clone());
        let (left, right) = (expression(*left), expression(*right));
        if left != right {
            fields.push(Difference::of(
                format!("parameter_overrides.{parameter}"),
                left.as_ref(),
                right.as_ref(),
            ));
        }
    }
    for (parameter, left, right) in &cells {
        let value = |cell: Option<&'_ ParameterCell>| cell.and_then(|cell| cell.value.clone());
        let (left, right) = (value(*left), value(*right));
        if left != right {
            fields.push(Difference::of(
                format!("parameter_values.{parameter}"),
                left.as_ref(),
                right.as_ref(),
            ));
        }
    }
    let features = stated
        .features
        .keys()
        .chain(read.features.keys())
        .collect::<BTreeSet<_>>();
    for feature in features {
        let (left, right) = (
            bases.computed(stated, feature),
            bases.computed(read, feature),
        );
        if left != right {
            let shown = |computed: Option<bool>| computed.map(|it| evaluation(it).to_owned());
            fields.push(Difference {
                field: format!("feature_states.{feature}"),
                stated: shown(left),
                read: shown(right),
            });
        }
    }
    fields
}

/// Whether `left` and `right` state the same table row: the same name and
/// no [`differences`].
pub(super) fn same_row(left: &Configuration, right: &Configuration, bases: &Bases<'_>) -> bool {
    left.name == right.name && differences(left, right, bases).is_empty()
}

/// Whether `configurations` are the rows `decoded`: the same ids, positions,
/// activity and documents, and the same rows
/// ([`same_row`]).
pub(super) fn projects(
    configurations: &[Configuration],
    decoded: &[Configuration],
    bases: &Bases<'_>,
) -> bool {
    let identity = |configuration: &Configuration| {
        (
            configuration.id.clone(),
            configuration.ordinal,
            configuration.active,
            configuration.document.clone(),
        )
    };
    configurations.len() == decoded.len()
        && configurations
            .iter()
            .zip(decoded)
            .all(|(left, right)| identity(left) == identity(right) && same_row(left, right, bases))
}

pub(super) fn normalized_face_sense_to_native(desired: Sense, carrier_flipped: bool) -> Sense {
    if carrier_flipped {
        match desired {
            Sense::Forward => Sense::Reversed,
            Sense::Reversed => Sense::Forward,
        }
    } else {
        desired
    }
}

/// Zero-fill `bytes` to `length`, or truncate it when it is longer.
pub(crate) fn zero_fill_to(bytes: &mut Vec<u8>, length: usize) {
    if let Some(additional) = length.checked_sub(bytes.len()) {
        for _ in 0..additional {
            bytes.push(0);
        }
    } else {
        bytes.truncate(length);
    }
}

pub(super) fn native_bool(value: bool) -> u8 {
    if value {
        0x0a
    } else {
        0x0b
    }
}

pub(super) fn unique_knot_count(knots: &[f64]) -> usize {
    knots
        .iter()
        .enumerate()
        .filter(|(index, value)| *index == 0 || knots[*index - 1] != **value)
        .count()
}

#[cfg(test)]
mod tests;
