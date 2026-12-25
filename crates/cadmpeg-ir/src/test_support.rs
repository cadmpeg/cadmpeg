// SPDX-License-Identifier: Apache-2.0
//! Shared IR fixture builders for `#[cfg(test)]` suites.

use crate::design::construction::{Construction, ConstructionKind};
use crate::design::dimension::ParameterRef;
use crate::design::expr::{Neutral, Node, UnaryOp};
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use crate::design::ids::{FeatureId, ParameterId};
use crate::design::options::NativeOptions;
use crate::design::parameter::{DesignParameter, ParameterDefinition};
use crate::document::Topology;
use crate::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use crate::ids::{ProductDefinitionId, UnknownId};
use crate::pmi::{FitZone, LimitsAndFits};
use crate::process::technology::Technology;
use crate::report::check::{Check, Finding};
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;

pub(crate) fn make_first_face_surface_unknown(
    ir: &mut crate::CadIr,
    record: Option<UnknownId>,
) -> String {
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

pub(crate) fn renamed_topology(topology: Topology, from: &str, to: &str) -> Topology {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let mut map = IdentityMap::new(|id: &str| Ok(id.replacen(from, to, 1)));
    let renamed = topology.rewrite_identities(&ctx, &mut map).unwrap();
    map.finish().unwrap();
    ctx.finish_session().unwrap();
    renamed
}

pub(crate) fn negations(depth: usize) -> Neutral<ParameterRef> {
    Neutral(
        (1..depth).fold(Node::Boolean(true), |operand, _| Node::Unary {
            op: UnaryOp::Not,
            operand: Box::new(operand),
        }),
    )
}

pub(crate) fn designation(form_variance: &str, zone: FitZone) -> LimitsAndFits {
    LimitsAndFits {
        form_variance: cadmpeg_core::text::NonBlankString::new(form_variance).unwrap(),
        zone,
        grade: cadmpeg_core::text::NonBlankString::new("7").unwrap(),
        source: None,
    }
}

pub(crate) fn findings_under(
    ir: &crate::CadIr,
    policy: &DecodePolicy,
    check: Check,
) -> Result<Vec<Finding>, CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy).unwrap();
    let report = crate::validate::validate_neutral_for_decode(&ctx, ir);
    ctx.finish_session().unwrap();
    Ok(report?
        .findings
        .into_iter()
        .filter(|finding| finding.check == check)
        .collect())
}

pub(crate) fn unsolved_construction<K: ConstructionKind>() -> Construction<K> {
    Construction {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: std::collections::BTreeMap::new(),
    }
}

pub(crate) fn empty_technology() -> Technology {
    Technology {
        feeds: std::collections::BTreeMap::new(),
        spindle: None,
        spindle_direction: None,
        coolant: None,
        stepover: None,
        stepdown: None,
        stock_to_leave_radial: None,
        stock_to_leave_axial: None,
        tolerance: None,
        cut_mode: None,
        stepdown_rule: None,
        stepover_rule: None,
        multiple_depths: None,
        finishing_stepdown: None,
        finishing_stepover: None,
        compensation: None,
        repeat_final_pass: None,
        closed_pass_overlap: None,
        corners: None,
        roughing_passes: None,
        finishing_passes: None,
        pass_transition: None,
        reduce_feed: None,
        pass_angle: None,
        roughing_pass_count: None,
        tabs: None,
        chamfer: None,
        jet_cut: None,
        rest: None,
        helix_rise: None,
        thread_hand: None,
        thread_depth: None,
        thread_infeed_angle: None,
        angular_stepover: None,
        axial_offset: None,
        intermediate_stepdown: None,
        stepdown_count: None,
        bottom_up: None,
        turning_side: None,
    }
}

pub(crate) mod admissibility;
pub(crate) mod depth;
pub(crate) mod edit;
pub(crate) mod evaluation_cycles;
pub(crate) mod evaluation_work;
pub(crate) mod nurbs;
pub(crate) mod round_trip;
pub(crate) mod sweep;
pub(crate) mod wire;

pub(crate) fn with_depth_limit<T>(
    depth: u64,
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &[],
        |policy| policy.limits.max_recursion_depth = depth,
        run,
    )
}

pub(crate) fn driven_parameter(id: ParameterId, scope: ProductDefinitionId) -> DesignParameter {
    DesignParameter {
        id,
        scope,
        owner: None,
        position: None,
        name: None,
        kind: None,
        unit: None,
        definition: ParameterDefinition::Driven,
        value: None,
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    }
}

pub(crate) fn bare_feature(id: FeatureId, operation: FeatureOperation) -> Feature {
    Feature {
        unstated: None,
        id,
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    }
}

pub(crate) fn root_file_source() -> crate::document::SourceMeta {
    crate::document::SourceMeta::classified(
        cadmpeg_core::dialect::DialectLayers::of(cadmpeg_core::dialect::DialectMatch::admitted(
            cadmpeg_core::dialect_id!("test:root"),
        )),
        std::collections::BTreeMap::new(),
    )
}

pub(crate) fn on_a_default_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> T {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(work)
        .unwrap()
        .join()
        .unwrap()
}

pub(crate) fn xy_plane_at(origin: crate::math::Point3) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        crate::geometry::analytic::PlaneSurface::try_new(
            origin,
            crate::math::Vector3::new(0.0, 0.0, 1.0),
            crate::math::Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid plane fixture"),
    )
}

pub(crate) fn xy_circle(radius: f64) -> crate::geometry::SolvedCurveGeometry {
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

pub(crate) fn xy_ellipse(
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

pub(crate) fn translate(x: f64, y: f64, z: f64) -> crate::transform::Transform {
    crate::transform::Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, y],
        [0.0, 0.0, 1.0, z],
    ])
    .expect("finite translation")
}

pub(crate) fn quarter_turn_z(x: f64, y: f64, z: f64) -> crate::transform::Transform {
    crate::transform::Transform::affine([
        [0.0, -1.0, 0.0, x],
        [1.0, 0.0, 0.0, y],
        [0.0, 0.0, 1.0, z],
    ])
    .expect("finite quarter turn")
}

pub(crate) fn scale_xyz(x: f64, y: f64, z: f64) -> crate::transform::Transform {
    crate::transform::Transform::affine([
        [x, 0.0, 0.0, 0.0],
        [0.0, y, 0.0, 0.0],
        [0.0, 0.0, z, 0.0],
    ])
    .expect("finite scale")
}
