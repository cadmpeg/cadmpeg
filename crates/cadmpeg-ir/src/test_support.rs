// SPDX-License-Identifier: Apache-2.0
//! Shared IR fixture builders for `#[cfg(test)]` suites.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use crate::brep::Topology;
use crate::design::construction::{Construction, ConstructionKind};
use crate::design::dimension::{Dimension, ParameterRef};
use crate::design::expr::{Neutral, Node, UnaryOp};
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use crate::design::ids::{FeatureId, ParameterId};
use crate::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use crate::design::parameter::{FitZone, LimitsAndFits};
use crate::design::units::ValueKind;
use crate::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use crate::ids::{ProductDefinitionId, UnknownId};
use crate::process::technology::Technology;
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

pub fn make_first_face_surface_unknown(ir: &mut crate::CadIr, record: Option<UnknownId>) -> String {
    let face = &ir.geometry.faces[0];
    let surface_id = face.surface.as_str().to_owned();
    for s in &mut ir.geometry.surfaces {
        if s.id.as_str() == surface_id {
            s.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record });
            break;
        }
    }
    surface_id
}

pub fn renamed_topology(topology: Topology, from: &str, to: &str) -> Topology {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let mut map = IdentityMap::new(|id: &str| Ok(id.replacen(from, to, 1)));
    let renamed = topology.rewrite_identities(&ctx, &mut map).unwrap();
    map.finish().unwrap();
    ctx.finish_session().unwrap();
    renamed
}

pub fn negations(depth: usize) -> Neutral<ParameterRef> {
    Neutral(
        (1..depth).fold(Node::Boolean(true), |operand, _| Node::Unary {
            op: UnaryOp::Not,
            operand: Box::new(operand),
        }),
    )
}

pub fn designation(form_variance: &str, zone: FitZone) -> LimitsAndFits {
    LimitsAndFits::new(
        cadmpeg_core::text::NonBlankString::new(form_variance).unwrap(),
        zone,
        cadmpeg_core::text::NonBlankString::new("7").unwrap(),
    )
}

pub fn unsolved_construction<K: ConstructionKind>() -> Construction<K> {
    Construction {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: std::collections::BTreeMap::new(),
    }
}

pub fn empty_technology() -> Technology {
    Technology::new()
}

pub mod admissibility;
pub mod changes;
pub mod codec;
pub use crate::synthesized_backend;
pub mod depth;
pub mod design;
pub mod design_root;
pub mod document_read;
pub mod edit;
pub mod evaluation_cycles;
pub mod evaluation_work;
pub mod give_up;
pub mod give_up_paths;
pub mod integration;
pub mod nurbs;
pub mod pmi;
pub mod presentation;
pub mod process;
pub mod round_trip;
pub mod scope_records;
pub mod stand_ins;
#[cfg(test)]
pub(crate) mod sweep;
pub mod topology;
pub mod vertex_tolerance;
pub mod wire;

pub fn with_depth_limit<T>(
    depth: u64,
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &[],
        |policy| policy.limits.max_recursion_depth = depth,
        run,
    )
}

pub fn driven_parameter(id: ParameterId, scope: ProductDefinitionId) -> DesignParameter {
    DesignParameter::new(id, scope, ParameterDefinition::Driven)
}

/// Suppresses the feature `id` of `ir` through a Boolean parameter that states
/// true, not through a literal.
pub fn suppress_by_parameter(ir: &mut crate::CadIr, id: &FeatureId) {
    let parameter = ParameterId::try_from("test:design:parameter#suppression").expect("id");
    let scope = ProductDefinitionId::try_from("test:model:definition#suppression").expect("id");
    ir.design.parameters.push(DesignParameter {
        name: cadmpeg_core::text::NonBlankString::new("suppression"),
        kind: Some(ValueKind::Boolean),
        value: Some(ParameterValue::Boolean(true)),
        ..driven_parameter(parameter.clone(), scope)
    });
    let feature = ir.design.features.iter_mut().find(|item| item.id == *id);
    feature.expect("feature").suppressed = Some(Dimension::Parameter(parameter));
}

pub fn bare_feature(id: FeatureId, operation: FeatureOperation) -> Feature {
    Feature::new(id, FeatureDefinition::new(operation))
}

pub fn root_file_source() -> crate::provenance::SourceMeta {
    crate::provenance::SourceMeta::classified(
        cadmpeg_core::dialect::DialectLayers::of(cadmpeg_core::dialect::DialectMatch::admitted(
            cadmpeg_core::dialect_id!("test:root"),
        )),
        std::collections::BTreeMap::new(),
    )
}

pub fn on_a_default_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(work)
        .unwrap()
        .join()
        .unwrap()
}

pub fn xy_plane_at(origin: crate::math::Point3) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        crate::geometry::analytic::PlaneSurface::try_new(
            origin,
            crate::math::Vector3::new(0.0, 0.0, 1.0),
            crate::math::Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid plane fixture"),
    )
}

pub fn xy_circle(radius: f64) -> crate::geometry::SolvedCurveGeometry {
    crate::geometry::SolvedCurveGeometry::Circle(
        crate::geometry::analytic::CircleCurve::try_new(
            crate::math::Point3::new(0.0, 0.0, 0.0),
            crate::math::Vector3::new(0.0, 0.0, 1.0),
            crate::math::Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid circle fixture"),
    )
}

pub fn xy_ellipse(
    origin: crate::math::Point3,
    major: f64,
    minor: f64,
) -> crate::geometry::SolvedCurveGeometry {
    crate::geometry::SolvedCurveGeometry::Ellipse(
        crate::geometry::analytic::EllipseCurve::try_new(
            origin,
            crate::math::Vector3::new(0.0, 0.0, 1.0),
            crate::math::Vector3::new(1.0, 0.0, 0.0),
            major,
            minor,
        )
        .expect("valid ellipse fixture"),
    )
}

pub fn translate(x: f64, y: f64, z: f64) -> crate::transform::Transform {
    crate::transform::Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, y],
        [0.0, 0.0, 1.0, z],
    ])
    .expect("finite translation")
}

pub fn quarter_turn_z(x: f64, y: f64, z: f64) -> crate::transform::Transform {
    crate::transform::Transform::affine([
        [0.0, -1.0, 0.0, x],
        [1.0, 0.0, 0.0, y],
        [0.0, 0.0, 1.0, z],
    ])
    .expect("finite quarter turn")
}

pub fn z_helix_frame(
    center: crate::math::Point3,
    radius: f64,
    rise: f64,
    handedness: f64,
) -> crate::geometry::helix::HelixFrame {
    crate::geometry::helix::HelixFrame {
        center,
        major: crate::math::Vector3::new(radius, 0.0, 0.0),
        minor: crate::math::Vector3::new(0.0, radius * handedness, 0.0),
        pitch: crate::math::Vector3::new(0.0, 0.0, rise),
        axis: crate::math::Vector3::new(0.0, 0.0, 1.0),
    }
}
