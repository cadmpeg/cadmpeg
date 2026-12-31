// SPDX-License-Identifier: Apache-2.0
//! Native inventory records, source metadata attributes, summary loss notes,
//! and parameter expression encoding for `OpenSCAD` decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::text::{CodecId, NonBlankString};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{
    Expression, ExpressionDialect, Neutral, Node, UnaryOp as IrUnaryOp,
};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::units::Unit;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, NonNegativeReal};
use serde::Serialize;

use crate::ast::{CallArg, CallStmt, Expr, ParsedDocument};
use crate::eval::{EvalEnv, Mat4, Value};
use crate::loss::OpenScadLossCode;

#[derive(Serialize)]
pub(crate) struct NativeModuleRecord {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) params: Vec<String>,
    pub(crate) body_statements: usize,
}

#[derive(Serialize)]
pub(crate) struct NativeFunctionRecord {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) params: Vec<String>,
    pub(crate) expression: String,
}

#[derive(Serialize)]
pub(crate) struct NativeIncludeRecord {
    pub(crate) id: String,
    pub(crate) directive: &'static str,
    pub(crate) path: String,
}

#[derive(Serialize)]
pub(crate) struct NativeControlRecord {
    pub(crate) id: String,
    pub(crate) kind: &'static str,
    pub(crate) body_statements: usize,
    pub(crate) has_else: bool,
}

#[derive(Default)]
pub(crate) struct LowerCounts {
    pub(crate) primitives: usize,
    pub(crate) booleans: usize,
    pub(crate) transforms: usize,
    pub(crate) extrudes: usize,
    pub(crate) polyhedrons: usize,
    pub(crate) tessellations: usize,
    pub(crate) total_triangles: usize,
    pub(crate) native_ops: usize,
    pub(crate) procedural_unevaluated: usize,
    pub(crate) pending_ops: usize,
    pub(crate) nonrigid_transforms: usize,
    pub(crate) mesh_noncanonical: usize,
    pub(crate) disabled_calls: usize,
    pub(crate) capped: bool,
}

pub(crate) fn populate_parse_attributes(
    parsed: &ParsedDocument,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.kind"),
        parsed.kind.tag().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.units"),
        "mm".to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.token_count"),
        parsed.stats.token_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.statement_count"),
        parsed.stats.statement_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.assign_count"),
        parsed.stats.assign_count.to_string(),
    );
    if parsed.stats.special_assign_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("openscad.special_assign_count"),
            parsed.stats.special_assign_count.to_string(),
        );
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.module_decl_count"),
        parsed.stats.module_decl_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.function_decl_count"),
        parsed.stats.function_decl_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.include_count"),
        parsed.stats.include_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.use_count"),
        parsed.stats.use_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.call_count"),
        parsed.stats.call_count.to_string(),
    );
    if parsed.stats.control_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("openscad.control_count"),
            parsed.stats.control_count.to_string(),
        );
    }
    if parsed.stats.noncanonical_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("openscad.noncanonical_count"),
            parsed.stats.noncanonical_count.to_string(),
        );
    }
}

pub(crate) fn populate_lower_attributes(
    counts: &LowerCounts,
    param_count: usize,
    feature_count: usize,
    external_count: usize,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.parameter_count"),
        param_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.feature_count"),
        feature_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.primitive_count"),
        counts.primitives.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.boolean_count"),
        counts.booleans.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.transform_count"),
        counts.transforms.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.extrude_count"),
        counts.extrudes.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.polyhedron_count"),
        counts.polyhedrons.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("openscad.tessellation_count"),
        counts.tessellations.to_string(),
    );
    if external_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("openscad.external_ref_count"),
            external_count.to_string(),
        );
    }
}

pub(crate) fn emit_summary_losses(
    counts: &LowerCounts,
    external_count: usize,
    losses: &mut Vec<LossNote>,
) {
    if counts.primitives > 0 || counts.tessellations > 0 || counts.extrudes > 0 {
        losses.push(OpenScadLossCode::UnitsAssumed.note(
            "OpenSCAD documents carry dimensionless coordinates; lowered geometry assumes millimeters",
        ));
    }
    if external_count > 0 {
        losses.push(OpenScadLossCode::ExternalUnresolved.note(format!(
            "{external_count} external include, use, or import reference(s) recorded as external assets and not resolved"
        )));
    }
    if counts.procedural_unevaluated > 0 {
        losses.push(OpenScadLossCode::ProceduralUnevaluated.note(format!(
            "{} procedural declaration(s), control-flow statement(s), or user module call(s) were not evaluated",
            counts.procedural_unevaluated
        )));
    }
    if counts.pending_ops > 0 || counts.nonrigid_transforms > 0 {
        losses.push(OpenScadLossCode::OperationPending.note(format!(
            "{} CSG/2D/extrude/modifier operation(s) and {} non-rigid transform(s) retained structurally without exact B-rep evaluation",
            counts.pending_ops, counts.nonrigid_transforms
        )));
    }
    if counts.mesh_noncanonical > 0 {
        losses.push(OpenScadLossCode::MeshNoncanonical.note(format!(
            "{} polyhedron mesh(es) skipped or partially triangulated due to unevaluated, degenerate, or out-of-range geometry",
            counts.mesh_noncanonical
        )));
    }
    if counts.capped {
        losses.push(OpenScadLossCode::BodyScanCapped.note(
            "stopped lowering OpenSCAD parameters, features, or mesh triangles after resource ceiling",
        ));
    }
}

pub(crate) fn build_parameter_expression(
    expr: &Expr,
    raw_expr: &str,
    evaluated: Option<&Value>,
) -> Expression {
    // Emit a Neutral expression for exact scalar literals; keep OpenSCAD source text
    // for compound or symbolic expressions so authored intent is preserved verbatim.
    match expr {
        Expr::Number(n) => {
            if let Some(node) = neutral_number_node(*n) {
                return Expression::Neutral(Neutral(node));
            }
        }
        Expr::Unary {
            op: crate::ast::UnaryOp::Neg,
            operand,
        } => {
            if let Expr::Number(n) = operand.as_ref() {
                if let Some(node) = neutral_number_node(-*n) {
                    return Expression::Neutral(Neutral(node));
                }
            }
        }
        Expr::Bool(b) => return Expression::Neutral(Neutral(Node::Boolean(*b))),
        Expr::String(s) => return Expression::Neutral(Neutral(Node::Text(s.clone()))),
        _ => {}
    }
    let dialect = ExpressionDialect::Native(cadmpeg_core::nonblank_const!("openscad"));
    if !raw_expr.trim().is_empty() {
        Expression::source(dialect, raw_expr, [], [])
    } else if let Some(Value::Number(n)) = evaluated {
        if let Some(node) = neutral_number_node(*n) {
            return Expression::Neutral(Neutral(node));
        }
        Expression::unread(dialect)
    } else {
        Expression::unread(dialect)
    }
}

fn neutral_number_node(value: f64) -> Option<Node<cadmpeg_ir::design::dimension::ParameterRef>> {
    if !value.is_finite() {
        return None;
    }
    if value < 0.0 {
        let mag = NonNegativeReal::new(-value)?;
        Some(Node::Unary {
            op: IrUnaryOp::Negate,
            operand: Box::new(Node::Number {
                value: mag,
                unit: Unit::default(),
            }),
        })
    } else {
        let mag = NonNegativeReal::new(if value == 0.0 { 0.0 } else { value })?;
        Some(Node::Number {
            value: mag,
            unit: Unit::default(),
        })
    }
}

pub(crate) fn codec_name_for(name: &str) -> CodecName {
    let codec = CodecId::new("openscad");
    codec
        .and_then(|cid| CodecName::new(&cid, name))
        .unwrap_or_else(|| cadmpeg_ir::codec_name!("openscad:op"))
}

pub(crate) fn value_to_native_option(val: &Value) -> Option<NativeOption> {
    match val {
        Value::Bool(b) => Some(NativeOption::Bool(Dimension::Literal(*b))),
        Value::Number(n) => {
            FiniteReal::new(*n).map(|fr| NativeOption::Real(Dimension::Literal(fr)))
        }
        Value::String(s) => Some(NativeOption::text(s)),
        Value::Vector(items) => {
            if items.len() == 3 {
                if let [Some(x), Some(y), Some(z)] =
                    [items[0].as_f64(), items[1].as_f64(), items[2].as_f64()]
                {
                    if let Some(pt) = FinitePoint3::new(Point3::new(x, y, z)) {
                        return Some(NativeOption::Point(pt));
                    }
                }
            }
            let mut list = Vec::with_capacity(items.len());
            for item in items {
                list.push(value_to_native_option(item)?);
            }
            Some(NativeOption::List(list))
        }
        Value::Range { .. } | Value::Undef | Value::Function(_) => None,
    }
}

pub(crate) fn collect_evaluated_native_args(
    env: &EvalEnv,
    args: &[CallArg],
    opts: &mut NativeOptions,
) {
    let Some(codec) = CodecId::new("openscad") else {
        return;
    };
    for (idx, arg) in args.iter().enumerate() {
        let key_name = match &arg.name {
            Some(name) => format!("arg.{name}"),
            None => format!("arg.{idx}"),
        };
        let Some(key) = CodecName::new(&codec, &key_name) else {
            continue;
        };
        if let Some(val) = env.eval(&arg.value) {
            if let Some(opt) = value_to_native_option(&val) {
                opts.insert(key, opt);
            }
        }
    }
}

pub(crate) fn collect_tessellation_hint_args(
    env: &EvalEnv,
    args: &[CallArg],
    opts: &mut NativeOptions,
) {
    let Some(codec) = CodecId::new("openscad") else {
        return;
    };
    for arg in args {
        let Some(name) = arg.name.as_deref() else {
            continue;
        };
        if !matches!(name, "$fn" | "$fa" | "$fs") {
            continue;
        }
        if let (Some(key), Some(val)) = (CodecName::new(&codec, name), env.eval(&arg.value)) {
            if let Some(opt) = value_to_native_option(&val) {
                opts.insert(key, opt);
            }
        }
    }
}

pub(crate) fn add_modifier_options(call: &CallStmt, opts: &mut NativeOptions) {
    if call.modifiers.any() {
        let list = call
            .modifiers
            .as_tags()
            .into_iter()
            .map(NativeOption::text)
            .collect();
        opts.insert(
            cadmpeg_ir::codec_name!("openscad:modifiers"),
            NativeOption::List(list),
        );
    }
}

pub(crate) fn record_matrix_option(xform: &Mat4, opts: &mut NativeOptions) {
    let mut flat = Vec::with_capacity(16);
    for row in &xform.rows {
        for &cell in row {
            let Some(fr) = FiniteReal::new(cell) else {
                return;
            };
            flat.push(NativeOption::Real(Dimension::Literal(fr)));
        }
    }
    opts.insert(
        cadmpeg_ir::codec_name!("openscad:multmatrix"),
        NativeOption::List(flat),
    );
}

pub(crate) fn mesh_name(prefix: &str, idx: usize) -> Option<NonBlankString> {
    NonBlankString::new(format!("{prefix}_{idx}"))
}

pub(crate) fn uri_basename(uri: &str) -> Option<NonBlankString> {
    let base = uri.rsplit(['/', '\\']).next().unwrap_or(uri).trim();
    NonBlankString::new(base.to_owned())
}

pub(crate) fn media_type_for_path(path: &str) -> &'static str {
    let ext = path
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "scad" | "csg" => "text/x-openscad",
        "stl" => "model/stl",
        "off" | "3mf" | "amf" => "application/octet-stream",
        "svg" => "image/svg+xml",
        "dxf" => "image/vnd.dxf",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}
