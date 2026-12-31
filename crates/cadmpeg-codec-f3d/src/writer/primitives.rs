// SPDX-License-Identifier: Apache-2.0
//! Byte and predicate helpers shared by the source-less generator and the
//! edit-and-patch engine.

use std::collections::{BTreeMap, BTreeSet};

use crate::design::configurations::{Configuration, OwnFeature, OwnParameter, ParameterCell};
use cadmpeg_asm::units::LEN_TO_MM;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::topology::Sense;
use serde::Serialize;

pub(super) fn f3d_native(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
) -> Result<Option<F3dNative>, CodecError> {
    ir.native
        .own(token)
        .map(|namespace| F3dNative::load_inner(ctx, namespace))
        .transpose()
        .map_err(Into::into)
}

/// The parameter range of an edge record on `curve`: a line's parameter is a
/// length, every other curve's parameter has no unit.
pub(super) fn native_edge_range(range: [f64; 2], curve: &CurveGeometry) -> [f64; 2] {
    match curve {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => {
            range.map(|parameter| parameter / LEN_TO_MM)
        }
        _ => range,
    }
}

/// What a configuration that states no override of a feature or a parameter
/// resolves it to: the feature's own state, and the parameter's own
/// expression and value (cadir-v11.md §5.11, Resolution).
pub(super) struct Bases<'a> {
    pub(super) features: &'a BTreeMap<FeatureId, OwnFeature>,
    pub(super) parameters: &'a BTreeMap<ParameterId, OwnParameter>,
}

impl Bases<'_> {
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

pub(super) fn evaluation(computed: bool) -> &'static str {
    if computed {
        r#"{"kind":"active","outputs":[]}"#
    } else {
        r#"{"kind":"suppressed"}"#
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Difference {
    pub(super) field: String,
    pub(super) stated: Option<String>,
    pub(super) read: Option<String>,
}

impl Difference {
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

pub(super) fn same_row(left: &Configuration, right: &Configuration, bases: &Bases<'_>) -> bool {
    left.name == right.name && differences(left, right, bases).is_empty()
}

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
        desired.reversed()
    } else {
        desired
    }
}

pub(super) fn native_bool(value: bool) -> u8 {
    if value {
        0x0a
    } else {
        0x0b
    }
}

/// The twelve stored doubles of a sketch line or arc are four vectors. A line
/// stores start, extent, direction and normal. An arc stores center, normal and
/// reference direction, then radius, start angle and end angle.
fn vector_scalars([a, b, c, d]: [[f64; 3]; 4]) -> [f64; 12] {
    [
        a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2], d[0], d[1], d[2],
    ]
}

/// The first `N` of those vectors.
pub(crate) fn scalar_vectors<const N: usize>(scalars: &[f64]) -> Option<[[f64; 3]; N]> {
    let mut vectors = [[0.0; 3]; N];
    let mut stored = scalars.chunks_exact(3);
    for vector in &mut vectors {
        vector.copy_from_slice(stored.next()?);
    }
    Some(vectors)
}

pub(super) fn sketch_line_scalars(
    start: [f64; 3],
    delta: [f64; 3],
    direction: [f64; 3],
    normal: [f64; 3],
) -> [f64; 12] {
    vector_scalars([start, delta, direction, normal])
}

pub(super) fn sketch_arc_scalars(
    center: [f64; 3],
    normal: [f64; 3],
    reference: [f64; 3],
    radius: f64,
    start_angle: f64,
    end_angle: f64,
) -> [f64; 12] {
    vector_scalars([center, normal, reference, [radius, start_angle, end_angle]])
}

/// The twelve stored doubles of a sketch line or arc (f3d.md §3.1): a line as
/// start, extent, direction and normal, an arc as center, normal, reference
/// direction, radius and angles.
pub(super) fn sketch_curve_scalars(geometry: &SketchCurveGeometry) -> Option<[f64; 12]> {
    match geometry {
        SketchCurveGeometry::Line {
            start,
            end,
            direction,
            normal,
        } => {
            let (start, end) = (start.get(), end.get());
            let (direction, normal) = (direction.as_raw(), normal.as_raw());
            Some(sketch_line_scalars(
                [
                    start.x / LEN_TO_MM,
                    start.y / LEN_TO_MM,
                    start.z / LEN_TO_MM,
                ],
                [
                    (end.x - start.x) / LEN_TO_MM,
                    (end.y - start.y) / LEN_TO_MM,
                    (end.z - start.z) / LEN_TO_MM,
                ],
                [direction.x, direction.y, direction.z],
                [normal.x, normal.y, normal.z],
            ))
        }
        SketchCurveGeometry::Arc {
            center,
            normal,
            reference_direction,
            radius,
            start_angle,
            end_angle,
        } => {
            let (center, normal) = (center.as_raw(), normal.as_raw());
            let reference = reference_direction.as_raw();
            Some(sketch_arc_scalars(
                [
                    center.x / LEN_TO_MM,
                    center.y / LEN_TO_MM,
                    center.z / LEN_TO_MM,
                ],
                [normal.x, normal.y, normal.z],
                [reference.x, reference.y, reference.z],
                radius.get() / LEN_TO_MM,
                start_angle.get(),
                end_angle.get(),
            ))
        }
        _ => None,
    }
}

pub(super) fn plane_record_fields(
    origin: [f64; 3],
    normal: [f64; 3],
    u_axis: [f64; 3],
    u_scale: f64,
) -> ([f64; 3], [f64; 3], [f64; 3]) {
    (
        origin.map(|v| v / LEN_TO_MM),
        normal,
        u_axis.map(|v| v * u_scale),
    )
}

pub(super) fn sphere_record_fields(
    center: [f64; 3],
    axis: [f64; 3],
    ref_direction: [f64; 3],
    radius: f64,
) -> ([f64; 3], f64, [f64; 3], [f64; 3]) {
    (
        center.map(|v| v / LEN_TO_MM),
        radius / LEN_TO_MM,
        ref_direction,
        axis,
    )
}

pub(super) fn torus_record_fields(
    center: [f64; 3],
    axis: [f64; 3],
    ref_direction: [f64; 3],
    major_radius: f64,
    minor_radius: f64,
) -> ([f64; 3], [f64; 3], f64, f64, [f64; 3]) {
    (
        center.map(|v| v / LEN_TO_MM),
        axis,
        major_radius / LEN_TO_MM,
        minor_radius / LEN_TO_MM,
        ref_direction,
    )
}

pub(super) fn cone_record_fields(
    origin: [f64; 3],
    axis: [f64; 3],
    ref_direction: [f64; 3],
    radius: f64,
    ratio: f64,
    half_angle: f64,
    [sine_sign, cosine_sign]: [f64; 2],
) -> ([f64; 3], [f64; 3], [f64; 3], f64, f64, f64, f64) {
    let scaled_radius = radius / LEN_TO_MM;
    let native_axis = if half_angle > 0.0 && sine_sign * cosine_sign < 0.0 {
        axis.map(|v| -v)
    } else {
        axis
    };
    (
        origin.map(|v| v / LEN_TO_MM),
        native_axis,
        ref_direction.map(|v| v * scaled_radius),
        ratio,
        sine_sign * half_angle.sin(),
        cosine_sign * half_angle.cos(),
        scaled_radius,
    )
}

pub(super) fn reversed_curve_ids(
    edges: &[cadmpeg_ir::topology::Edge],
    edge_sense: impl Fn(&cadmpeg_ir::topology::Edge) -> cadmpeg_ir::topology::Sense,
) -> std::collections::HashSet<&cadmpeg_ir::ids::CurveId> {
    let mut reversed = std::collections::HashSet::new();
    let mut forward = std::collections::HashSet::new();
    for edge in edges {
        let Some(curve) = edge.curve() else {
            continue;
        };
        if edge_sense(edge) == cadmpeg_ir::topology::Sense::Reversed {
            reversed.insert(curve);
        } else {
            forward.insert(curve);
        }
    }
    reversed.retain(|curve| !forward.contains(curve));
    reversed
}
