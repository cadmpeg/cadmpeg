// SPDX-License-Identifier: Apache-2.0
//! `OpenSCAD` `.csg` and `.scad` document decoding into [`cadmpeg_ir::CadIr`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::{CodecId, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetId};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{
    Expression, ExpressionDialect, Neutral, Node, UnaryOp as IrUnaryOp,
};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::{Limit, RadialDimension, Span, ToolDisposition};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDirection, ExtrudeOrigin, Primitive, PrimitiveShape, Revolve,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, SolidOutput, SymmetricMeasure,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picked, SetSelection};
use cadmpeg_ir::design::units::{Quantity, Unit, ValueKind};
use cadmpeg_ir::ids::{ProductDefinitionId, TessellationId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Fraction;
use cadmpeg_ir::scalar::{
    Angle, FinitePoint3, FiniteReal, Length, NonNegativeLength, NonNegativeReal, PositiveLength,
};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};
use serde::Serialize;

use crate::ast::{
    BuiltinKind, CallArg, CallStmt, ControlKind, Expr, FormalParam, ParsedDocument, Stmt,
};
use crate::dialect;
use crate::eval::{parse_color_arg, EvalBudget, EvalEnv, FunctionDef, Mat4, Value, MAX_EVAL_DEPTH};
use crate::loss::OpenScadLossCode;
use crate::parser::{self, MAX_PARSE_WORK};
use crate::sketch::{self, Region2D};

/// Maximum `DesignParameter` records lowered per document.
// resource-cap: MAX_LOWERED_PARAMS = 2
const MAX_LOWERED_PARAMS: usize = 50_000;

/// Maximum `Feature` records lowered per document.
// resource-cap: MAX_LOWERED_FEATURES = 2
const MAX_LOWERED_FEATURES: usize = 100_000;

/// Maximum `polyhedron` tessellations lowered per document.
// resource-cap: MAX_LOWERED_MESHES = 2
const MAX_LOWERED_MESHES: usize = 10_000;

/// Maximum total triangles emitted across all `polyhedron` tessellations.
// resource-cap: MAX_LOWERED_TRIANGLES = 2
const MAX_LOWERED_TRIANGLES: usize = 2_000_000;

/// Maximum CSG lowering recursion depth.
// resource-cap: MAX_LOWER_DEPTH = 2
const MAX_LOWER_DEPTH: usize = 64;

/// Maximum expanded procedural statement nodes per document.
// resource-cap: MAX_EXPANDED_NODES = 2
const MAX_EXPANDED_NODES: usize = 50_000;

/// Maximum native inventory records per native arena.
// resource-cap: MAX_NATIVE_RECORDS = 2
const MAX_NATIVE_RECORDS: usize = 50_000;

/// Tolerance for deciding whether cylinder base and top radii are equal.
const RADIUS_EQ_TOL: f64 = 1e-12;

/// Tolerance for zero-twist / unit-scale / full-turn extrude checks.
const EXTRUDE_TOL: f64 = 1e-9;

#[derive(Clone)]
struct ModuleDef {
    params: Vec<FormalParam>,
    body: Vec<Stmt>,
}

#[derive(Clone)]
struct ChildFrame {
    stmts: Vec<Stmt>,
    env: EvalEnv,
}

#[derive(Serialize)]
struct NativeModuleRecord {
    id: String,
    name: String,
    params: Vec<String>,
    body_statements: usize,
}

#[derive(Serialize)]
struct NativeFunctionRecord {
    id: String,
    name: String,
    params: Vec<String>,
    expression: String,
}

#[derive(Serialize)]
struct NativeIncludeRecord {
    id: String,
    directive: &'static str,
    path: String,
}

#[derive(Serialize)]
struct NativeControlRecord {
    id: String,
    kind: &'static str,
    body_statements: usize,
    has_else: bool,
}

#[derive(Default)]
struct LowerCounts {
    primitives: usize,
    booleans: usize,
    transforms: usize,
    extrudes: usize,
    polyhedrons: usize,
    tessellations: usize,
    total_triangles: usize,
    native_ops: usize,
    procedural_unevaluated: usize,
    pending_ops: usize,
    nonrigid_transforms: usize,
    mesh_noncanonical: usize,
    disabled_calls: usize,
    unread_opacities: usize,
    capped: bool,
}

struct Lowerer<'a> {
    ir: &'a mut CadIr,
    root_def: ProductDefinitionId,
    env: EvalEnv,
    eval_budget: EvalBudget,
    modules: BTreeMap<String, ModuleDef>,
    child_stack: Vec<ChildFrame>,
    expanded_nodes: usize,
    members: Vec<Member>,
    next_feature: usize,
    next_sketch: usize,
    next_mesh: usize,
    external_paths: BTreeSet<String>,
    native_modules: Vec<NativeModuleRecord>,
    native_functions: Vec<NativeFunctionRecord>,
    native_includes: Vec<NativeIncludeRecord>,
    native_controls: Vec<NativeControlRecord>,
    counts: LowerCounts,
    losses: Vec<LossNote>,
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let work_bytes = root
        .window()
        .len()
        .checked_mul(4)
        .ok_or_else(|| CodecError::Malformed("OpenSCAD input length overflow".to_owned()))?;
    let work = WorkBudget::new(MAX_PARSE_WORK.max(work_bytes));
    let parsed = parser::parse(ctx, root, &work)?;
    let declared = parser::declared_entries(&parsed);

    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    populate_parse_attributes(&parsed, &mut attributes);

    let mut ir = CadIr::empty();
    let mut losses = parsed.losses.clone();
    if !ctx.container_only() {
        let root_def = ProductDefinitionId::mint("openscad:model:product-definition#root")
            .map_err(|err| CodecError::Malformed(format!("invalid root product id: {err}")))?;

        let mut lowerer = Lowerer {
            ir: &mut ir,
            root_def: root_def.clone(),
            env: EvalEnv::new(),
            eval_budget: EvalBudget::default(),
            modules: BTreeMap::new(),
            child_stack: Vec::new(),
            expanded_nodes: 0,
            members: Vec::new(),
            next_feature: 0,
            next_sketch: 0,
            next_mesh: 0,
            external_paths: BTreeSet::new(),
            native_modules: Vec::new(),
            native_functions: Vec::new(),
            native_includes: Vec::new(),
            native_controls: Vec::new(),
            counts: LowerCounts::default(),
            losses: Vec::new(),
        };

        lowerer.lower_document(&parsed.statements)?;
        let external_count = lowerer.emit_external_assets()?;
        let has_design = !lowerer.members.is_empty() || !lowerer.ir.design.parameters.is_empty();
        let has_model =
            has_design || !lowerer.ir.model.tessellations.is_empty() || external_count > 0;

        if has_design {
            if lowerer.members.is_empty() {
                lowerer.ir.scope_entry(&root_def);
            } else {
                let container_id = ContainerId::mint("openscad:design:container#root")
                    .map_err(|err| CodecError::Malformed(format!("invalid container id: {err}")))?;
                lowerer.ir.add_scope_timeline_members(
                    &root_def,
                    container_id,
                    Some("OpenSCAD".to_owned()),
                    lowerer.members,
                    Vec::new(),
                    None,
                );
            }
        }

        if has_model {
            let mut def = ProductDefinition::root(root_def, ExternalDocument::default());
            def.kind = Some(ProductDefinitionKind::Part);
            lowerer.ir.model.product_definitions.push(def);
        }

        // Persist typed native records for declarations, directives, and control flow.
        let has_native = !lowerer.native_modules.is_empty()
            || !lowerer.native_functions.is_empty()
            || !lowerer.native_includes.is_empty()
            || !lowerer.native_controls.is_empty();
        if has_native {
            let namespace = lowerer.ir.native.own_mut(token);
            if !lowerer.native_modules.is_empty() {
                namespace.set_arena(ctx, "modules", &lowerer.native_modules)?;
            }
            if !lowerer.native_functions.is_empty() {
                namespace.set_arena(ctx, "functions", &lowerer.native_functions)?;
            }
            if !lowerer.native_includes.is_empty() {
                namespace.set_arena(ctx, "includes", &lowerer.native_includes)?;
            }
            if !lowerer.native_controls.is_empty() {
                namespace.set_arena(ctx, "controls", &lowerer.native_controls)?;
            }
        }

        populate_lower_attributes(
            &lowerer.counts,
            lowerer.ir.design.parameters.len(),
            lowerer.ir.design.features.len(),
            external_count,
            &mut attributes,
        );

        losses.extend(lowerer.losses);
        emit_summary_losses(&lowerer.counts, external_count, &mut losses);
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(parsed.kind, declared),
        attributes,
    ));
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(
        ctx.depth(),
        ir.has_transferred_geometry(),
    ));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn populate_parse_attributes(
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

fn populate_lower_attributes(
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

fn emit_summary_losses(counts: &LowerCounts, external_count: usize, losses: &mut Vec<LossNote>) {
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
    if counts.unread_opacities > 0 {
        losses.push(OpenScadLossCode::AppearanceOpacityUnread.note(format!(
            "{} color call(s) state an opacity outside 0 to 1; their colors are taken as opaque",
            counts.unread_opacities
        )));
    }
    if counts.capped {
        losses.push(OpenScadLossCode::BodyScanCapped.note(
            "stopped lowering OpenSCAD parameters, features, or mesh triangles after resource ceiling",
        ));
    }
}

fn checked_inc(counter: &mut usize, context: &'static str) -> Result<(), CodecError> {
    let next = (*counter)
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{context} overflow")))?;
    *counter = next;
    Ok(())
}

impl Lowerer<'_> {
    fn lower_document(&mut self, stmts: &[Stmt]) -> Result<(), CodecError> {
        // First pass: collect top-level assignments (last assignment per name wins
        // under OpenSCAD's scope semantics) and declarations/directives.
        let mut param_order: Vec<String> = Vec::new();
        let mut param_defs: BTreeMap<String, (&Expr, &str)> = BTreeMap::new();

        for stmt in stmts {
            match stmt {
                Stmt::Assign {
                    name,
                    value,
                    raw_expr,
                    ..
                } => {
                    if !param_defs.contains_key(name) {
                        param_order.push(name.clone());
                    }
                    param_defs.insert(name.clone(), (value, raw_expr.as_str()));
                }
                Stmt::Include { path, .. } => {
                    self.record_external_path(path);
                    self.push_native_include("include", path);
                }
                Stmt::Use { path, .. } => {
                    self.record_external_path(path);
                    self.push_native_include("use", path);
                }
                Stmt::ModuleDecl {
                    name, params, body, ..
                } => {
                    self.modules.insert(
                        name.clone(),
                        ModuleDef {
                            params: params.clone(),
                            body: body.clone(),
                        },
                    );
                    if self.native_modules.len() < MAX_NATIVE_RECORDS {
                        let idx = self.native_modules.len();
                        self.native_modules.push(NativeModuleRecord {
                            id: format!("openscad:native:module#m{idx}"),
                            name: name.clone(),
                            params: params.iter().map(|p| p.name.clone()).collect(),
                            body_statements: body.len(),
                        });
                    }
                }
                Stmt::FunctionDecl {
                    name,
                    params,
                    body,
                    raw_body,
                    ..
                } => {
                    self.env.register_function(
                        name.clone(),
                        FunctionDef {
                            params: params.clone(),
                            body: body.clone(),
                        },
                    );
                    if self.native_functions.len() < MAX_NATIVE_RECORDS {
                        let idx = self.native_functions.len();
                        self.native_functions.push(NativeFunctionRecord {
                            id: format!("openscad:native:function#fn{idx}"),
                            name: name.clone(),
                            params: params.iter().map(|p| p.name.clone()).collect(),
                            expression: raw_body.clone(),
                        });
                    }
                }
                Stmt::Call(_) | Stmt::Control { .. } | Stmt::Block { .. } => {}
            }
        }

        // Evaluate and lower top-level parameters into CADIR `design.parameters`.
        for (idx, name) in param_order.iter().enumerate() {
            if idx >= MAX_LOWERED_PARAMS {
                self.counts.capped = true;
                break;
            }
            let Some((expr, raw_expr)) = param_defs.get(name) else {
                continue;
            };
            let evaluated = match self.env.eval_checked(expr, &mut self.eval_budget) {
                Ok(val) => {
                    self.env.insert_global(name.clone(), val.clone());
                    Some(val)
                }
                Err(_) => {
                    checked_inc(
                        &mut self.counts.procedural_unevaluated,
                        "OpenSCAD procedural counter",
                    )?;
                    None
                }
            };
            self.emit_parameter(idx, name, expr, raw_expr, evaluated.as_ref());
        }

        // Second pass: lower CSG statement tree in document order.
        for stmt in stmts {
            match stmt {
                Stmt::Include { .. }
                | Stmt::Use { .. }
                | Stmt::Assign { .. }
                | Stmt::ModuleDecl { .. }
                | Stmt::FunctionDecl { .. } => {}
                Stmt::Call(_) | Stmt::Control { .. } | Stmt::Block { .. } => {
                    let _emitted = self.lower_stmt(stmt, Mat4::IDENTITY, None, 0)?;
                }
            }
        }
        Ok(())
    }

    fn emit_parameter(
        &mut self,
        idx: usize,
        name: &str,
        expr: &Expr,
        raw_expr: &str,
        evaluated: Option<&Value>,
    ) {
        let Some(nb_name) = NonBlankString::new(name) else {
            return;
        };
        let Ok(param_id) = ParameterId::mint(format!("openscad:design:parameter#p{idx}")) else {
            return;
        };
        let position = u32::try_from(idx).ok();

        let (kind, value, mut native_options) = match evaluated {
            Some(Value::Number(n)) => match FiniteReal::new(*n) {
                Some(fr) => (
                    Some(ValueKind::Quantity(Quantity::REAL)),
                    Some(ParameterValue::Number(fr)),
                    NativeOptions::new(),
                ),
                None => (None, None, NativeOptions::new()),
            },
            Some(Value::Bool(b)) => (
                Some(ValueKind::Boolean),
                Some(ParameterValue::Boolean(*b)),
                NativeOptions::new(),
            ),
            Some(Value::String(s)) => (
                Some(ValueKind::Text),
                Some(ParameterValue::Text(s.clone())),
                NativeOptions::new(),
            ),
            Some(Value::Vector(items)) => {
                let mut opts = NativeOptions::new();
                if let Some(list_opt) = value_to_native_option(&Value::Vector(items.clone())) {
                    opts.insert(cadmpeg_ir::codec_name!("openscad:vector"), list_opt);
                }
                (None, None, opts)
            }
            Some(Value::Range { .. } | Value::Undef) | None => (None, None, NativeOptions::new()),
        };

        if name.starts_with('$') {
            native_options.insert(
                cadmpeg_ir::codec_name!("openscad:special_var"),
                NativeOption::Bool(Dimension::Literal(true)),
            );
        }

        let definition =
            ParameterDefinition::Expression(build_parameter_expression(expr, raw_expr, evaluated));

        self.ir.design.parameters.push(DesignParameter {
            position,
            name: Some(nb_name),
            kind,
            value,
            native_options,
            ..DesignParameter::new(param_id, self.root_def.clone(), definition)
        });
    }

    fn charge_expanded_node(&mut self) -> bool {
        let Some(next) = self.expanded_nodes.checked_add(1) else {
            self.counts.capped = true;
            return false;
        };
        if next > MAX_EXPANDED_NODES {
            self.counts.capped = true;
            return false;
        }
        self.expanded_nodes = next;
        true
    }

    fn lower_scoped_block(
        &mut self,
        stmts: &[Stmt],
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
    ) -> Result<Vec<FeatureId>, CodecError> {
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("OpenSCAD lowering depth overflow".to_owned()))?;
        if next_depth >= MAX_LOWER_DEPTH {
            self.counts.capped = true;
            return Ok(Vec::new());
        }
        let saved_env = self.env.clone();
        // Collect local assignments in the block (last assignment wins per name).
        let mut local_order: Vec<String> = Vec::new();
        let mut local_defs: BTreeMap<String, &Expr> = BTreeMap::new();
        for stmt in stmts {
            if let Stmt::Assign { name, value, .. } = stmt {
                if !local_defs.contains_key(name) {
                    local_order.push(name.clone());
                }
                local_defs.insert(name.clone(), value);
            }
        }
        for name in local_order {
            if let Some(expr) = local_defs.get(&name) {
                match self.env.eval_checked(expr, &mut self.eval_budget) {
                    Ok(val) => self.env.insert_scoped(name, val),
                    Err(_) => {
                        checked_inc(
                            &mut self.counts.procedural_unevaluated,
                            "OpenSCAD procedural counter",
                        )?;
                    }
                }
            }
        }
        let mut out = Vec::new();
        for child in stmts {
            match child {
                Stmt::Assign { .. } | Stmt::ModuleDecl { .. } | Stmt::FunctionDecl { .. } => {}
                _ => {
                    out.extend(self.lower_stmt(child, xform, color, next_depth)?);
                }
            }
        }
        self.env = saved_env;
        Ok(out)
    }

    fn lower_control_fallback(
        &mut self,
        kind: ControlKind,
        body: &[Stmt],
        else_body: Option<&[Stmt]>,
    ) -> Result<Vec<FeatureId>, CodecError> {
        checked_inc(
            &mut self.counts.procedural_unevaluated,
            "OpenSCAD procedural counter",
        )?;
        if self.native_controls.len() < MAX_NATIVE_RECORDS {
            let idx = self.native_controls.len();
            self.native_controls.push(NativeControlRecord {
                id: format!("openscad:native:control#c{idx}"),
                kind: kind.keyword(),
                body_statements: body.len(),
                has_else: else_body.is_some(),
            });
        }
        let mut opts = NativeOptions::new();
        opts.insert(
            cadmpeg_ir::codec_name!("openscad:control"),
            NativeOption::text(kind.keyword()),
        );
        if let Ok(count) = u64::try_from(body.len()) {
            opts.insert(
                cadmpeg_ir::codec_name!("openscad:body_statements"),
                NativeOption::unsigned(count),
            );
        }
        let fid = self.push_feature(
            Some(kind.keyword().to_owned()),
            FeatureOperation::Native {
                kind: codec_name_for(kind.keyword()),
                marker: None,
                geometry: None,
                native_options: opts,
                source_settings: NativeOptions::new(),
            },
            None,
        )?;
        Ok(fid.into_iter().collect())
    }

    fn lower_for_control(
        &mut self,
        bindings: &[CallArg],
        body: &[Stmt],
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
    ) -> Result<Option<Vec<FeatureId>>, CodecError> {
        // Evaluate all loop iterables first so failures fall back cleanly without partial emission.
        let mut evaluated_bindings: Vec<(String, Vec<Value>)> = Vec::with_capacity(bindings.len());
        let mut total_iters = 1usize;
        for binding in bindings {
            let Some(name) = &binding.name else {
                return Ok(None);
            };
            let Ok(iterable) = self.env.eval_checked(&binding.value, &mut self.eval_budget) else {
                return Ok(None);
            };
            let Ok(items) = iterable.to_iter_values(&mut self.eval_budget) else {
                return Ok(None);
            };
            let Some(product) = total_iters.checked_mul(items.len()) else {
                self.counts.capped = true;
                return Ok(None);
            };
            if product > MAX_EXPANDED_NODES {
                self.counts.capped = true;
                return Ok(None);
            }
            total_iters = product;
            evaluated_bindings.push((name.clone(), items));
        }

        let mut out = Vec::new();
        self.expand_for_bindings(&evaluated_bindings, body, xform, color, depth, &mut out)?;
        Ok(Some(out))
    }

    fn expand_for_bindings(
        &mut self,
        bindings: &[(String, Vec<Value>)],
        body: &[Stmt],
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
        out: &mut Vec<FeatureId>,
    ) -> Result<(), CodecError> {
        let Some(((name, items), rest)) = bindings.split_first() else {
            if !self.charge_expanded_node() {
                return Ok(());
            }
            out.extend(self.lower_scoped_block(body, xform, color, depth)?);
            return Ok(());
        };
        let saved_env = self.env.clone();
        for item in items {
            if self.counts.capped {
                break;
            }
            self.env.insert_scoped(name.clone(), item.clone());
            self.expand_for_bindings(rest, body, xform, color, depth, out)?;
        }
        self.env = saved_env;
        Ok(())
    }

    fn lower_stmt(
        &mut self,
        stmt: &Stmt,
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
    ) -> Result<Vec<FeatureId>, CodecError> {
        if depth >= MAX_LOWER_DEPTH || self.next_feature >= MAX_LOWERED_FEATURES {
            self.counts.capped = true;
            return Ok(Vec::new());
        }
        if !self.charge_expanded_node() {
            return Ok(Vec::new());
        }
        match stmt {
            Stmt::Include { path, .. } => {
                self.record_external_path(path);
                self.push_native_include("include", path);
                Ok(Vec::new())
            }
            Stmt::Use { path, .. } => {
                self.record_external_path(path);
                self.push_native_include("use", path);
                Ok(Vec::new())
            }
            Stmt::Assign { .. } => Ok(Vec::new()),
            Stmt::ModuleDecl { .. } | Stmt::FunctionDecl { .. } => {
                checked_inc(
                    &mut self.counts.procedural_unevaluated,
                    "OpenSCAD procedural counter",
                )?;
                Ok(Vec::new())
            }
            Stmt::Block { statements, .. } => {
                self.lower_scoped_block(statements, xform, color, depth)
            }
            Stmt::Control {
                kind,
                header_args,
                body,
                else_body,
                ..
            } => match kind {
                ControlKind::If => {
                    if header_args.len() == 1 && header_args[0].name.is_none() {
                        if let Ok(cond) = self
                            .env
                            .eval_checked(&header_args[0].value, &mut self.eval_budget)
                        {
                            return if cond.truthy() {
                                self.lower_scoped_block(body, xform, color, depth)
                            } else if let Some(eb) = else_body {
                                self.lower_scoped_block(eb, xform, color, depth)
                            } else {
                                Ok(Vec::new())
                            };
                        }
                    }
                    self.lower_control_fallback(*kind, body, else_body.as_deref())
                }
                ControlKind::For => {
                    if let Some(emitted) =
                        self.lower_for_control(header_args, body, xform, color, depth)?
                    {
                        Ok(emitted)
                    } else {
                        self.lower_control_fallback(*kind, body, else_body.as_deref())
                    }
                }
                ControlKind::Let | ControlKind::AssignLegacy => {
                    let saved_env = self.env.clone();
                    let mut ok = true;
                    for binding in header_args {
                        let Some(name) = &binding.name else {
                            ok = false;
                            break;
                        };
                        match self.env.eval_checked(&binding.value, &mut self.eval_budget) {
                            Ok(val) => self.env.insert_scoped(name.clone(), val),
                            Err(_) => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok {
                        let res = self.lower_scoped_block(body, xform, color, depth);
                        self.env = saved_env;
                        res
                    } else {
                        self.env = saved_env;
                        self.lower_control_fallback(*kind, body, else_body.as_deref())
                    }
                }
                ControlKind::IntersectionFor => {
                    self.lower_control_fallback(*kind, body, else_body.as_deref())
                }
            },
            Stmt::Call(call) => self.lower_call(call, xform, color, depth),
        }
    }

    fn lower_call(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
    ) -> Result<Vec<FeatureId>, CodecError> {
        if call.modifiers.is_disabled() {
            checked_inc(
                &mut self.counts.disabled_calls,
                "OpenSCAD disabled call counter",
            )?;
            return Ok(Vec::new());
        }
        let Some(builtin) = BuiltinKind::from_name(&call.name) else {
            // User-defined module invocation.
            if let Some(mod_def) = self.modules.get(&call.name).cloned() {
                if depth < MAX_LOWER_DEPTH && self.child_stack.len() < MAX_EVAL_DEPTH {
                    if let Ok(mut callee_env) = self.env.bind_call_params(
                        &mod_def.params,
                        &call.args,
                        0,
                        &mut self.eval_budget,
                    ) {
                        if let Ok(child_count) = u32::try_from(call.children.len()) {
                            callee_env.insert_scoped(
                                "$children".to_owned(),
                                Value::Number(f64::from(child_count)),
                            );
                        }
                        let caller_env = std::mem::replace(&mut self.env, callee_env);
                        self.child_stack.push(ChildFrame {
                            stmts: call.children.clone(),
                            env: caller_env.clone(),
                        });
                        let res = self.lower_scoped_block(&mod_def.body, xform, color, depth);
                        self.child_stack.pop();
                        self.env = caller_env;
                        return res;
                    }
                }
            }
            checked_inc(
                &mut self.counts.procedural_unevaluated,
                "OpenSCAD procedural counter",
            )?;
            let mut opts = NativeOptions::new();
            opts.insert(
                cadmpeg_ir::codec_name!("openscad:module"),
                NativeOption::text(&call.name),
            );
            collect_evaluated_native_args(&self.env, &call.args, &mut opts);
            let fid = self.push_feature(
                Some(call.name.clone()),
                FeatureOperation::Native {
                    kind: cadmpeg_ir::codec_name!("openscad:module_call"),
                    marker: None,
                    geometry: None,
                    native_options: opts,
                    source_settings: NativeOptions::new(),
                },
                None,
            )?;
            return Ok(fid.into_iter().collect());
        };

        match builtin {
            BuiltinKind::Group => self.lower_scoped_block(&call.children, xform, color, depth),
            BuiltinKind::Translate
            | BuiltinKind::Rotate
            | BuiltinKind::Scale
            | BuiltinKind::Mirror
            | BuiltinKind::Multmatrix => {
                checked_inc(&mut self.counts.transforms, "OpenSCAD transform counter")?;
                if let Some(step) = self.eval_transform(builtin, &call.args) {
                    if let Some(composed) = xform.mul(&step) {
                        return self.lower_scoped_block(&call.children, composed, color, depth);
                    }
                }
                checked_inc(
                    &mut self.counts.procedural_unevaluated,
                    "OpenSCAD procedural counter",
                )?;
                self.lower_native_op(call, xform, color, depth)
            }
            BuiltinKind::Color => {
                checked_inc(&mut self.counts.transforms, "OpenSCAD transform counter")?;
                let next_color = self.eval_color(&call.args).or(color);
                self.lower_scoped_block(&call.children, xform, next_color, depth)
            }
            BuiltinKind::Cube => self.lower_cube(call, xform),
            BuiltinKind::Sphere => self.lower_sphere(call, xform),
            BuiltinKind::Cylinder => self.lower_cylinder(call, xform),
            BuiltinKind::Polyhedron => self.lower_polyhedron(call, xform, color),
            BuiltinKind::Union => self.lower_boolean(call, BooleanOp::Join, xform, color, depth),
            BuiltinKind::Difference => {
                self.lower_boolean(call, BooleanOp::Cut, xform, color, depth)
            }
            BuiltinKind::Intersection => {
                self.lower_boolean(call, BooleanOp::Intersect, xform, color, depth)
            }
            BuiltinKind::LinearExtrude => {
                if let Some(fids) = self.try_lower_linear_extrude(call, xform, depth)? {
                    return Ok(fids);
                }
                checked_inc(&mut self.counts.extrudes, "OpenSCAD extrude counter")?;
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                self.lower_native_op(call, xform, color, depth)
            }
            BuiltinKind::RotateExtrude => {
                if let Some(fids) = self.try_lower_rotate_extrude(call, xform, depth)? {
                    return Ok(fids);
                }
                checked_inc(&mut self.counts.extrudes, "OpenSCAD extrude counter")?;
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                self.lower_native_op(call, xform, color, depth)
            }
            BuiltinKind::Import => {
                if let Some(path) = self.eval_import_path(&call.args) {
                    self.record_external_path(&path);
                }
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                self.lower_native_op(call, xform, color, depth)
            }
            BuiltinKind::Square
            | BuiltinKind::Circle
            | BuiltinKind::Polygon
            | BuiltinKind::Text
            | BuiltinKind::Surface
            | BuiltinKind::Resize
            | BuiltinKind::Offset
            | BuiltinKind::Render
            | BuiltinKind::Hull
            | BuiltinKind::Minkowski
            | BuiltinKind::Projection => {
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                self.lower_native_op(call, xform, color, depth)
            }
            BuiltinKind::Children => self.lower_children_call(call, xform, color, depth),
            BuiltinKind::Echo | BuiltinKind::Assert => {
                checked_inc(
                    &mut self.counts.procedural_unevaluated,
                    "OpenSCAD procedural counter",
                )?;
                Ok(Vec::new())
            }
        }
    }

    fn lower_children_call(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
    ) -> Result<Vec<FeatureId>, CodecError> {
        let Some(frame) = self.child_stack.pop() else {
            return Ok(Vec::new());
        };
        let selected: Option<Vec<usize>> = if call.args.is_empty() {
            Some((0..frame.stmts.len()).collect())
        } else if call.args.len() == 1 && call.args[0].name.is_none() {
            match self
                .env
                .eval_checked(&call.args[0].value, &mut self.eval_budget)
            {
                Ok(Value::Number(n)) if n.is_finite() && n >= 0.0 && n.fract() == 0.0 => {
                    format!("{n:.0}").parse::<usize>().ok().map(|i| vec![i])
                }
                Ok(val) => val
                    .to_iter_values(&mut self.eval_budget)
                    .ok()
                    .and_then(|v| {
                        let mut idxs = Vec::with_capacity(v.len());
                        for item in v {
                            let n = item.as_f64()?;
                            if n < 0.0 || n.fract() != 0.0 {
                                return None;
                            }
                            idxs.push(format!("{n:.0}").parse::<usize>().ok()?);
                        }
                        Some(idxs)
                    }),
                Err(_) => None,
            }
        } else {
            None
        };

        let Some(indices) = selected else {
            self.child_stack.push(frame);
            checked_inc(
                &mut self.counts.procedural_unevaluated,
                "OpenSCAD procedural counter",
            )?;
            return Ok(Vec::new());
        };

        let module_env = self.env.clone();
        let child_env = frame.env.with_dynamic_from(&module_env);
        self.env = child_env;
        let mut out = Vec::new();
        for idx in indices {
            if let Some(child_stmt) = frame.stmts.get(idx) {
                out.extend(self.lower_stmt(child_stmt, xform, color, depth)?);
            }
        }
        self.env = module_env;
        self.child_stack.push(frame);
        Ok(out)
    }

    fn lower_cube(&mut self, call: &CallStmt, xform: Mat4) -> Result<Vec<FeatureId>, CodecError> {
        let size_val = self
            .arg_value(&call.args, "size", 0)
            .and_then(|v| v.as_vec3_uniform())
            .unwrap_or([1.0, 1.0, 1.0]);
        let center = self
            .arg_value(&call.args, "center", 1)
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if !size_val.iter().all(|s| s.is_finite() && *s > 0.0) {
            checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
            return self.lower_native_leaf(call, xform);
        }

        let effective = if center {
            Mat4::translate([-size_val[0] * 0.5, -size_val[1] * 0.5, -size_val[2] * 0.5])
                .and_then(|shift| xform.mul(&shift))
                .unwrap_or(xform)
        } else {
            xform
        };

        let mut opts = NativeOptions::new();
        let (placement, dims) =
            if let Some((pl, resolved_dims)) = effective.resolve_box_transform(size_val) {
                (pl, resolved_dims)
            } else {
                (
                    self.resolve_primitive_placement(&effective, &mut opts)?,
                    size_val,
                )
            };
        let (Some(sx), Some(sy), Some(sz)) = (
            PositiveLength::new(dims[0]),
            PositiveLength::new(dims[1]),
            PositiveLength::new(dims[2]),
        ) else {
            checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
            return self.lower_native_leaf(call, xform);
        };
        add_modifier_options(call, &mut opts);

        checked_inc(&mut self.counts.primitives, "OpenSCAD primitive counter")?;
        let shape = PrimitiveShape::Box {
            size: [
                Some(Dimension::Literal(sx)),
                Some(Dimension::Literal(sy)),
                Some(Dimension::Literal(sz)),
            ],
        };
        let op = FeatureOperation::Primitive(Box::new(Primitive {
            placement,
            native_options: opts,
            ..Primitive::new(
                shape,
                SolidOutput {
                    body: Some(BodyForm::Solid),
                    boolean: Some(Boolean::NewBody),
                    ..SolidOutput::new()
                },
            )
        }));
        let fid = self.push_feature(Some("cube".to_owned()), op, None)?;
        Ok(fid.into_iter().collect())
    }

    fn lower_sphere(&mut self, call: &CallStmt, xform: Mat4) -> Result<Vec<FeatureId>, CodecError> {
        let radius = if let Some(d) = self
            .named_arg_value(&call.args, "d")
            .and_then(|v| v.as_f64())
        {
            d * 0.5
        } else {
            self.arg_value(&call.args, "r", 0)
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0)
        };

        if !radius.is_finite() || radius <= 0.0 {
            checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
            return self.lower_native_leaf(call, xform);
        }

        let mut opts = NativeOptions::new();
        let (placement, resolved_r) =
            if let Some((pl, scaled_r)) = xform.resolve_sphere_transform(radius) {
                (pl, scaled_r)
            } else {
                (self.resolve_primitive_placement(&xform, &mut opts)?, radius)
            };
        let Some(pos_r) = PositiveLength::new(resolved_r) else {
            checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
            return self.lower_native_leaf(call, xform);
        };
        collect_tessellation_hint_args(&self.env, &call.args, &mut opts);
        add_modifier_options(call, &mut opts);

        checked_inc(&mut self.counts.primitives, "OpenSCAD primitive counter")?;
        let shape = PrimitiveShape::Sphere {
            radius: Some(RadialDimension::Radius(Dimension::Literal(pos_r))),
            latitudes: None,
            longitude: None,
        };
        let op = FeatureOperation::Primitive(Box::new(Primitive {
            placement,
            native_options: opts,
            ..Primitive::new(
                shape,
                SolidOutput {
                    body: Some(BodyForm::Solid),
                    boolean: Some(Boolean::NewBody),
                    ..SolidOutput::new()
                },
            )
        }));
        let fid = self.push_feature(Some("sphere".to_owned()), op, None)?;
        Ok(fid.into_iter().collect())
    }

    fn lower_cylinder(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
    ) -> Result<Vec<FeatureId>, CodecError> {
        let h = self
            .arg_value(&call.args, "h", 0)
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);

        let (r1, r2) = if let Some(d1) = self
            .named_arg_value(&call.args, "d1")
            .and_then(|v| v.as_f64())
        {
            let d2 = self
                .named_arg_value(&call.args, "d2")
                .and_then(|v| v.as_f64())
                .unwrap_or(d1);
            (d1 * 0.5, d2 * 0.5)
        } else if let Some(d) = self
            .named_arg_value(&call.args, "d")
            .and_then(|v| v.as_f64())
        {
            (d * 0.5, d * 0.5)
        } else if let Some(r1) = self
            .named_arg_value(&call.args, "r1")
            .and_then(|v| v.as_f64())
        {
            let r2 = self
                .named_arg_value(&call.args, "r2")
                .and_then(|v| v.as_f64())
                .unwrap_or(r1);
            (r1, r2)
        } else if let Some(r) = self
            .named_arg_value(&call.args, "r")
            .and_then(|v| v.as_f64())
        {
            (r, r)
        } else {
            let p1 = self
                .positional_arg_value(&call.args, 1)
                .and_then(|v| v.as_f64());
            let p2 = self
                .positional_arg_value(&call.args, 2)
                .and_then(|v| v.as_f64());
            match (p1, p2) {
                (Some(a), Some(b)) => (a, b),
                (Some(a), None) => (a, a),
                _ => (1.0, 1.0),
            }
        };

        let center = self
            .named_arg_value(&call.args, "center")
            .or_else(|| self.positional_arg_value(&call.args, 3))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if !h.is_finite() || h <= 0.0 || !r1.is_finite() || !r2.is_finite() {
            checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
            return self.lower_native_leaf(call, xform);
        }

        let effective = if center {
            Mat4::translate([0.0, 0.0, -h * 0.5])
                .and_then(|shift| xform.mul(&shift))
                .unwrap_or(xform)
        } else {
            xform
        };

        let mut opts = NativeOptions::new();
        let (placement, rh, rr1, rr2) =
            if let Some((pl, nh, nr1, nr2)) = effective.resolve_cylinder_transform(h, r1, r2) {
                (pl, nh, nr1, nr2)
            } else {
                (
                    self.resolve_primitive_placement(&effective, &mut opts)?,
                    h,
                    r1,
                    r2,
                )
            };

        let Some(pos_h) = PositiveLength::new(rh) else {
            checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
            return self.lower_native_leaf(call, xform);
        };

        let shape = if (rr1 - rr2).abs() <= RADIUS_EQ_TOL {
            let Some(pos_r) = PositiveLength::new(rr1) else {
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                return self.lower_native_leaf(call, xform);
            };
            PrimitiveShape::Cylinder {
                radius: Some(RadialDimension::Radius(Dimension::Literal(pos_r))),
                height: Some(Dimension::Literal(pos_h)),
                angle: None,
            }
        } else {
            let (Some(nr1), Some(nr2)) = (NonNegativeLength::new(rr1), NonNegativeLength::new(rr2))
            else {
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                return self.lower_native_leaf(call, xform);
            };
            if rr1 <= 0.0 && rr2 <= 0.0 {
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                return self.lower_native_leaf(call, xform);
            }
            PrimitiveShape::Cone {
                radii: [
                    Some(RadialDimension::Radius(Dimension::Literal(nr1))),
                    Some(RadialDimension::Radius(Dimension::Literal(nr2))),
                ],
                height: Some(Dimension::Literal(pos_h)),
                angle: None,
            }
        };

        collect_tessellation_hint_args(&self.env, &call.args, &mut opts);
        add_modifier_options(call, &mut opts);

        checked_inc(&mut self.counts.primitives, "OpenSCAD primitive counter")?;
        let op = FeatureOperation::Primitive(Box::new(Primitive {
            placement,
            native_options: opts,
            ..Primitive::new(
                shape,
                SolidOutput {
                    body: Some(BodyForm::Solid),
                    boolean: Some(Boolean::NewBody),
                    ..SolidOutput::new()
                },
            )
        }));
        let fid = self.push_feature(Some("cylinder".to_owned()), op, None)?;
        Ok(fid.into_iter().collect())
    }

    fn try_lower_linear_extrude(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        depth: usize,
    ) -> Result<Option<Vec<FeatureId>>, CodecError> {
        let Some(height) = self
            .arg_value(&call.args, "height", 0)
            .and_then(|v| v.as_f64())
        else {
            return Ok(None);
        };
        let Some(pos_h) = PositiveLength::new(height) else {
            return Ok(None);
        };
        if let Some(twist) = self.named_arg_value(&call.args, "twist") {
            let Some(t) = twist.as_f64() else {
                return Ok(None);
            };
            if t.abs() > EXTRUDE_TOL {
                return Ok(None);
            }
        }
        if let Some(scale) = self.named_arg_value(&call.args, "scale") {
            let Some(sv) = scale.as_vec2_uniform() else {
                return Ok(None);
            };
            if (sv[0] - 1.0).abs() > EXTRUDE_TOL || (sv[1] - 1.0).abs() > EXTRUDE_TOL {
                return Ok(None);
            }
        }
        let center = match self.named_arg_value(&call.args, "center") {
            Some(v) => match v.as_bool() {
                Some(b) => b,
                None => return Ok(None),
            },
            None => false,
        };
        let Some(plane_frame) = sketch::make_extrude_plane_frame(&xform) else {
            return Ok(None);
        };

        let mut regions = Vec::new();
        if !self.collect_2d_regions_block(&call.children, Mat4::IDENTITY, depth, &mut regions)
            || regions.is_empty()
            || !sketch::regions_are_disjoint(&regions)
        {
            return Ok(None);
        }

        let Some((picks, _sketch_fid)) = self.emit_sketch_feature(
            Some("linear_extrude_sketch".to_owned()),
            plane_frame,
            &regions,
        )?
        else {
            return Ok(None);
        };

        let profile = OrderedSelection::named(Anchor::Input, picks).map_err(|err| {
            CodecError::Malformed(format!("invalid linear_extrude profile selection: {err}"))
        })?;
        let span = if center {
            Span::symmetric(
                Dimension::Literal(Length::from(pos_h)),
                SymmetricMeasure::Total,
            )
        } else {
            Span::one_side(Limit::Amount(Dimension::Literal(Length::from(pos_h))))
        };
        let mut opts = NativeOptions::new();
        add_modifier_options(call, &mut opts);

        checked_inc(&mut self.counts.extrudes, "OpenSCAD extrude counter")?;
        let extrude = FeatureOperation::Extrude(Box::new(Extrude {
            direction: Some(ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(false)),
            }),
            origin: Some(ExtrudeOrigin::ProfilePlane),
            span: Some(span),
            native_options: opts,
            ..Extrude::new(
                profile,
                SolidOutput {
                    body: Some(BodyForm::Solid),
                    boolean: Some(Boolean::NewBody),
                    ..SolidOutput::new()
                },
            )
        }));
        let fid = self.push_feature(Some("linear_extrude".to_owned()), extrude, None)?;
        Ok(Some(fid.into_iter().collect()))
    }

    fn try_lower_rotate_extrude(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        depth: usize,
    ) -> Result<Option<Vec<FeatureId>>, CodecError> {
        let angle_deg = match self.named_arg_value(&call.args, "angle") {
            Some(v) => match v.as_f64() {
                Some(a) => a,
                None => return Ok(None),
            },
            None => 360.0,
        };
        if !angle_deg.is_finite() || angle_deg <= EXTRUDE_TOL || angle_deg > 360.0 + EXTRUDE_TOL {
            return Ok(None);
        }
        if let Some(twist) = self.named_arg_value(&call.args, "twist") {
            let Some(t) = twist.as_f64() else {
                return Ok(None);
            };
            if t.abs() > EXTRUDE_TOL {
                return Ok(None);
            }
        }
        let clamped_deg = angle_deg.min(360.0);
        let Some(angle_rad) = Angle::new(clamped_deg.to_radians()) else {
            return Ok(None);
        };
        let Some(plane_frame) = sketch::make_revolve_plane_frame(&xform) else {
            return Ok(None);
        };
        let Some(axis) = sketch::make_revolve_axis(&xform) else {
            return Ok(None);
        };

        let mut regions = Vec::new();
        if !self.collect_2d_regions_block(&call.children, Mat4::IDENTITY, depth, &mut regions)
            || regions.is_empty()
            || !sketch::regions_are_disjoint(&regions)
            || !sketch::regions_are_positive_x(&regions)
        {
            return Ok(None);
        }

        let Some((picks, _sketch_fid)) = self.emit_sketch_feature(
            Some("rotate_extrude_sketch".to_owned()),
            plane_frame,
            &regions,
        )?
        else {
            return Ok(None);
        };

        let profile = OrderedSelection::named(Anchor::Input, picks).map_err(|err| {
            CodecError::Malformed(format!("invalid rotate_extrude profile selection: {err}"))
        })?;
        let mut opts = NativeOptions::new();
        collect_tessellation_hint_args(&self.env, &call.args, &mut opts);
        add_modifier_options(call, &mut opts);

        checked_inc(&mut self.counts.extrudes, "OpenSCAD extrude counter")?;
        let revolve = FeatureOperation::Revolve(Box::new(Revolve {
            axis: Some(axis),
            span: Some(Span::one_side(Limit::Amount(Dimension::Literal(angle_rad)))),
            native_options: opts,
            ..Revolve::new(
                profile,
                SolidOutput {
                    body: Some(BodyForm::Solid),
                    boolean: Some(Boolean::NewBody),
                    ..SolidOutput::new()
                },
            )
        }));
        let fid = self.push_feature(Some("rotate_extrude".to_owned()), revolve, None)?;
        Ok(Some(fid.into_iter().collect()))
    }

    fn emit_sketch_feature(
        &mut self,
        name: Option<String>,
        plane_frame: cadmpeg_ir::design::construction::Construction<
            cadmpeg_ir::design::construction::kinds::Frame,
        >,
        regions: &[Region2D],
    ) -> Result<Option<(Vec<Picked>, FeatureId)>, CodecError> {
        if self.next_feature >= MAX_LOWERED_FEATURES {
            self.counts.capped = true;
            return Ok(None);
        }
        let sketch_idx = self.next_sketch;
        let feat_idx = self.next_feature;
        let sketch_id = SketchId::mint(format!("openscad:design:sketch#s{sketch_idx}"))
            .map_err(|err| CodecError::Malformed(format!("invalid sketch id: {err}")))?;
        let feat_id = FeatureId::mint(format!("openscad:design:feature#f{feat_idx}"))
            .map_err(|err| CodecError::Malformed(format!("invalid feature id: {err}")))?;
        let entity_prefix = format!("openscad:design:sketch-entity#s{sketch_idx}");

        let Some((sketch_rec, entities, pick_targets)) = sketch::build_sketch_records(
            sketch_id.clone(),
            feat_id.clone(),
            None,
            plane_frame,
            regions,
            &entity_prefix,
        ) else {
            return Ok(None);
        };

        checked_inc(&mut self.next_sketch, "OpenSCAD sketch index")?;
        checked_inc(&mut self.next_feature, "OpenSCAD feature index")?;
        self.ir.design.sketches.push(sketch_rec);
        self.ir.design.sketch_entities.extend(entities);
        self.ir.design.features.push(Feature {
            name,
            ..Feature::new(
                feat_id.clone(),
                FeatureDefinition::new(FeatureOperation::Sketch(sketch_id)),
            )
        });
        self.members.push(Member::Feature(feat_id.clone()));
        let picks = pick_targets.into_iter().map(Picked::new).collect();
        Ok(Some((picks, feat_id)))
    }

    fn collect_2d_regions_block(
        &mut self,
        stmts: &[Stmt],
        xform: Mat4,
        depth: usize,
        out: &mut Vec<Region2D>,
    ) -> bool {
        let Some(next_depth) = depth.checked_add(1) else {
            return false;
        };
        if next_depth >= MAX_LOWER_DEPTH {
            return false;
        }
        let saved_env = self.env.clone();
        let mut local_order: Vec<String> = Vec::new();
        let mut local_defs: BTreeMap<String, &Expr> = BTreeMap::new();
        for stmt in stmts {
            if let Stmt::Assign { name, value, .. } = stmt {
                if !local_defs.contains_key(name) {
                    local_order.push(name.clone());
                }
                local_defs.insert(name.clone(), value);
            }
        }
        for name in local_order {
            if let Some(expr) = local_defs.get(&name) {
                let Ok(val) = self.env.eval_checked(expr, &mut self.eval_budget) else {
                    self.env = saved_env;
                    return false;
                };
                self.env.insert_scoped(name, val);
            }
        }
        let mut ok = true;
        for stmt in stmts {
            match stmt {
                Stmt::Assign { .. } | Stmt::ModuleDecl { .. } | Stmt::FunctionDecl { .. } => {}
                _ => {
                    if !self.collect_2d_regions_stmt(stmt, xform, next_depth, out) {
                        ok = false;
                        break;
                    }
                }
            }
        }
        self.env = saved_env;
        ok
    }

    fn collect_2d_regions_stmt(
        &mut self,
        stmt: &Stmt,
        xform: Mat4,
        depth: usize,
        out: &mut Vec<Region2D>,
    ) -> bool {
        if depth >= MAX_LOWER_DEPTH || out.len() >= sketch::MAX_SKETCH_LOOPS {
            return false;
        }
        match stmt {
            Stmt::Block { statements, .. } => {
                self.collect_2d_regions_block(statements, xform, depth, out)
            }
            Stmt::Control {
                kind,
                header_args,
                body,
                else_body,
                ..
            } => match kind {
                ControlKind::If => {
                    if header_args.len() != 1 || header_args[0].name.is_some() {
                        return false;
                    }
                    let Ok(cond) = self
                        .env
                        .eval_checked(&header_args[0].value, &mut self.eval_budget)
                    else {
                        return false;
                    };
                    if cond.truthy() {
                        self.collect_2d_regions_block(body, xform, depth, out)
                    } else if let Some(eb) = else_body {
                        self.collect_2d_regions_block(eb, xform, depth, out)
                    } else {
                        true
                    }
                }
                ControlKind::Let | ControlKind::AssignLegacy => {
                    let saved_env = self.env.clone();
                    for binding in header_args {
                        let Some(name) = &binding.name else {
                            self.env = saved_env;
                            return false;
                        };
                        let Ok(val) = self.env.eval_checked(&binding.value, &mut self.eval_budget)
                        else {
                            self.env = saved_env;
                            return false;
                        };
                        self.env.insert_scoped(name.clone(), val);
                    }
                    let ok = self.collect_2d_regions_block(body, xform, depth, out);
                    self.env = saved_env;
                    ok
                }
                ControlKind::For => {
                    let mut evaluated_bindings = Vec::with_capacity(header_args.len());
                    for binding in header_args {
                        let Some(name) = &binding.name else {
                            return false;
                        };
                        let Ok(iter_val) =
                            self.env.eval_checked(&binding.value, &mut self.eval_budget)
                        else {
                            return false;
                        };
                        let Ok(items) = iter_val.to_iter_values(&mut self.eval_budget) else {
                            return false;
                        };
                        evaluated_bindings.push((name.clone(), items));
                    }
                    self.collect_2d_for(&evaluated_bindings, body, xform, depth, out)
                }
                ControlKind::IntersectionFor => false,
            },
            Stmt::Call(call) => self.collect_2d_regions_call(call, xform, depth, out),
            _ => false,
        }
    }

    fn collect_2d_for(
        &mut self,
        bindings: &[(String, Vec<Value>)],
        body: &[Stmt],
        xform: Mat4,
        depth: usize,
        out: &mut Vec<Region2D>,
    ) -> bool {
        let Some(((name, items), rest)) = bindings.split_first() else {
            return self.collect_2d_regions_block(body, xform, depth, out);
        };
        let saved_env = self.env.clone();
        for item in items {
            self.env.insert_scoped(name.clone(), item.clone());
            if !self.collect_2d_for(rest, body, xform, depth, out) {
                self.env = saved_env;
                return false;
            }
        }
        self.env = saved_env;
        true
    }

    fn collect_2d_regions_call(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        depth: usize,
        out: &mut Vec<Region2D>,
    ) -> bool {
        if call.modifiers.is_disabled() {
            return true;
        }
        let Some(builtin) = BuiltinKind::from_name(&call.name) else {
            let Some(mod_def) = self.modules.get(&call.name).cloned() else {
                return false;
            };
            if self.child_stack.len() >= MAX_EVAL_DEPTH {
                return false;
            }
            let Ok(mut callee_env) =
                self.env
                    .bind_call_params(&mod_def.params, &call.args, 0, &mut self.eval_budget)
            else {
                return false;
            };
            if let Ok(child_count) = u32::try_from(call.children.len()) {
                callee_env.insert_scoped(
                    "$children".to_owned(),
                    Value::Number(f64::from(child_count)),
                );
            }
            let caller_env = std::mem::replace(&mut self.env, callee_env);
            self.child_stack.push(ChildFrame {
                stmts: call.children.clone(),
                env: caller_env.clone(),
            });
            let ok = self.collect_2d_regions_block(&mod_def.body, xform, depth, out);
            self.child_stack.pop();
            self.env = caller_env;
            return ok;
        };

        match builtin {
            BuiltinKind::Group | BuiltinKind::Union | BuiltinKind::Color => {
                self.collect_2d_regions_block(&call.children, xform, depth, out)
            }
            BuiltinKind::Translate
            | BuiltinKind::Rotate
            | BuiltinKind::Scale
            | BuiltinKind::Mirror
            | BuiltinKind::Multmatrix => {
                let Some(step) = self.eval_transform(builtin, &call.args) else {
                    return false;
                };
                let Some(composed) = xform.mul(&step) else {
                    return false;
                };
                if composed.planar_xy_transform().is_none() {
                    return false;
                }
                self.collect_2d_regions_block(&call.children, composed, depth, out)
            }
            BuiltinKind::Square => {
                let Some(xy) = xform.planar_xy_transform() else {
                    return false;
                };
                let size = self
                    .arg_value(&call.args, "size", 0)
                    .and_then(|v| v.as_vec2_uniform())
                    .unwrap_or([1.0, 1.0]);
                let center = self
                    .arg_value(&call.args, "center", 1)
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let Some(region) = sketch::square_region(size, center, &xy) else {
                    return false;
                };
                out.push(region);
                true
            }
            BuiltinKind::Circle => {
                let Some(xy) = xform.planar_xy_transform() else {
                    return false;
                };
                let radius = if let Some(d) = self
                    .named_arg_value(&call.args, "d")
                    .and_then(|v| v.as_f64())
                {
                    d * 0.5
                } else {
                    self.arg_value(&call.args, "r", 0)
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.0)
                };
                let Some(region) = sketch::circle_region(radius, &xy) else {
                    return false;
                };
                out.push(region);
                true
            }
            BuiltinKind::Polygon => {
                let Some(xy) = xform.planar_xy_transform() else {
                    return false;
                };
                let Some(points_val) = self.arg_value(&call.args, "points", 0) else {
                    return false;
                };
                let Some(raw_pts) = points_val.as_vec() else {
                    return false;
                };
                let mut points = Vec::with_capacity(raw_pts.len());
                for pt in raw_pts {
                    let Some(coords) = pt.as_vec2() else {
                        return false;
                    };
                    points.push(coords);
                }
                let paths = if let Some(paths_val) = self.arg_value(&call.args, "paths", 1) {
                    if matches!(paths_val, Value::Undef) {
                        None
                    } else {
                        let Some(raw_paths) = paths_val.as_vec() else {
                            return false;
                        };
                        let mut parsed_paths = Vec::with_capacity(raw_paths.len());
                        for p in raw_paths {
                            let Some(indices) = p.as_vec() else {
                                return false;
                            };
                            let mut idx_vec = Vec::with_capacity(indices.len());
                            for iv in indices {
                                let Some(f) = iv.as_f64() else {
                                    return false;
                                };
                                if f < 0.0 || f.fract() != 0.0 || f > f64::from(u32::MAX) {
                                    return false;
                                }
                                let Ok(u) = format!("{f:.0}").parse::<usize>() else {
                                    return false;
                                };
                                idx_vec.push(u);
                            }
                            parsed_paths.push(idx_vec);
                        }
                        Some(parsed_paths)
                    }
                } else {
                    None
                };
                let Some(regs) = sketch::polygon_regions(&points, paths.as_deref(), &xy) else {
                    return false;
                };
                out.extend(regs);
                true
            }
            BuiltinKind::Children => {
                let Some(frame) = self.child_stack.pop() else {
                    return true;
                };
                let module_env = self.env.clone();
                self.env = frame.env.with_dynamic_from(&module_env);
                let ok = self.collect_2d_regions_block(&frame.stmts, xform, depth, out);
                self.env = module_env;
                self.child_stack.push(frame);
                ok
            }
            _ => false,
        }
    }

    fn lower_polyhedron(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        color: Option<Color>,
    ) -> Result<Vec<FeatureId>, CodecError> {
        checked_inc(&mut self.counts.polyhedrons, "OpenSCAD polyhedron counter")?;
        if self.next_mesh >= MAX_LOWERED_MESHES
            || self.counts.total_triangles >= MAX_LOWERED_TRIANGLES
        {
            self.counts.capped = true;
            return Ok(Vec::new());
        }

        let Some(points_val) = self.arg_value(&call.args, "points", 0) else {
            checked_inc(
                &mut self.counts.mesh_noncanonical,
                "OpenSCAD mesh noncanonical counter",
            )?;
            return self.lower_native_leaf(call, xform);
        };
        let Some(faces_val) = self
            .named_arg_value(&call.args, "faces")
            .or_else(|| self.named_arg_value(&call.args, "triangles"))
            .or_else(|| self.positional_arg_value(&call.args, 1))
        else {
            checked_inc(
                &mut self.counts.mesh_noncanonical,
                "OpenSCAD mesh noncanonical counter",
            )?;
            return self.lower_native_leaf(call, xform);
        };

        let (Some(raw_pts), Some(raw_faces)) = (points_val.as_vec(), faces_val.as_vec()) else {
            checked_inc(
                &mut self.counts.mesh_noncanonical,
                "OpenSCAD mesh noncanonical counter",
            )?;
            return self.lower_native_leaf(call, xform);
        };

        let mut vertices: Vec<Point3> = Vec::with_capacity(raw_pts.len());
        for pt in raw_pts {
            let Some(coords) = pt.as_vec3() else {
                checked_inc(
                    &mut self.counts.mesh_noncanonical,
                    "OpenSCAD mesh noncanonical counter",
                )?;
                return self.lower_native_leaf(call, xform);
            };
            let Some(world) = xform.transform_point(coords) else {
                checked_inc(
                    &mut self.counts.mesh_noncanonical,
                    "OpenSCAD mesh noncanonical counter",
                )?;
                return self.lower_native_leaf(call, xform);
            };
            vertices.push(world);
        }

        let flip_winding = xform.det3() < 0.0;
        let vertex_count = vertices.len();
        let mut triangles: Vec<[u32; 3]> = Vec::new();
        let mut pts: Vec<Point3> = Vec::new();
        let mut local: Vec<[usize; 3]> = Vec::new();
        let mut invalid_faces = 0usize;

        for face in raw_faces {
            let Some(indices) = face.as_vec() else {
                checked_inc(&mut invalid_faces, "OpenSCAD invalid face counter")?;
                continue;
            };
            if indices.len() < 3 {
                checked_inc(&mut invalid_faces, "OpenSCAD invalid face counter")?;
                continue;
            }
            let mut face_idx = Vec::with_capacity(indices.len());
            let mut valid_face = true;
            for idx_val in indices {
                let Some(idx_f) = idx_val.as_f64() else {
                    valid_face = false;
                    break;
                };
                if idx_f < 0.0 || idx_f.fract() != 0.0 || idx_f > f64::from(u32::MAX) {
                    valid_face = false;
                    break;
                }
                let Ok(idx_u32) = format!("{idx_f:.0}").parse::<u32>() else {
                    valid_face = false;
                    break;
                };
                let Ok(idx_usize) = usize::try_from(idx_u32) else {
                    valid_face = false;
                    break;
                };
                if idx_usize >= vertex_count {
                    valid_face = false;
                    break;
                }
                face_idx.push(idx_u32);
            }
            if !valid_face {
                checked_inc(&mut invalid_faces, "OpenSCAD invalid face counter")?;
                continue;
            }
            pts.clear();
            pts.extend(
                face_idx
                    .iter()
                    .filter_map(|&idx| vertices.get(usize::try_from(idx).ok()?).copied()),
            );
            local.clear();
            if pts.len() != face_idx.len() {
                checked_inc(&mut invalid_faces, "OpenSCAD invalid face counter")?;
                continue;
            }
            if !cadmpeg_tessellate::polygon(&pts, cadmpeg_tessellate::POLYGON_EAR_LIMIT, &mut local)
            {
                checked_inc(&mut invalid_faces, "OpenSCAD invalid face counter")?;
            }
            for [a, b, c] in local.iter().copied() {
                if self
                    .counts
                    .total_triangles
                    .checked_add(triangles.len())
                    .is_none_or(|total| total >= MAX_LOWERED_TRIANGLES)
                {
                    self.counts.capped = true;
                    break;
                }
                let tri = if flip_winding {
                    [face_idx[a], face_idx[c], face_idx[b]]
                } else {
                    [face_idx[a], face_idx[b], face_idx[c]]
                };
                if tri[0] != tri[1] && tri[1] != tri[2] && tri[2] != tri[0] {
                    triangles.push(tri);
                }
            }
            if self.counts.capped {
                break;
            }
        }

        if invalid_faces > 0 {
            checked_inc(
                &mut self.counts.mesh_noncanonical,
                "OpenSCAD mesh noncanonical counter",
            )?;
        }
        if vertices.len() < 3 || triangles.is_empty() {
            if invalid_faces == 0 {
                checked_inc(
                    &mut self.counts.mesh_noncanonical,
                    "OpenSCAD mesh noncanonical counter",
                )?;
            }
            return self.lower_native_leaf(call, xform);
        }

        let mesh_idx = self.next_mesh;
        checked_inc(&mut self.next_mesh, "OpenSCAD mesh index")?;
        let tess_id = TessellationId::mint(format!("openscad:model:tessellation#t{mesh_idx}"))
            .map_err(|err| CodecError::Malformed(format!("invalid tessellation id: {err}")))?;
        let tri_count = triangles.len();
        let mesh = TessellationMesh::List {
            vertices,
            triangles,
        };
        let mut tess = Tessellation::new(tess_id.clone(), mesh, Vec::new())
            .map_err(|err| CodecError::Malformed(format!("invalid polyhedron mesh: {err}")))?;
        tess.of = Meshed::Definition {
            definition: self.root_def.clone(),
            name: NonBlankString::new(format!("polyhedron_{mesh_idx}")),
            color,
            visible: Some(true),
        };
        self.ir.model.tessellations.push(tess);
        checked_inc(
            &mut self.counts.tessellations,
            "OpenSCAD tessellation counter",
        )?;
        self.counts.total_triangles = self
            .counts
            .total_triangles
            .checked_add(tri_count)
            .ok_or_else(|| {
                CodecError::Malformed("OpenSCAD triangle counter overflow".to_owned())
            })?;

        let mut opts = NativeOptions::new();
        if let Some(conv) = self
            .named_arg_value(&call.args, "convexity")
            .and_then(|v| v.as_f64())
        {
            if let Some(fr) = FiniteReal::new(conv) {
                opts.insert(
                    cadmpeg_ir::codec_name!("openscad:convexity"),
                    NativeOption::Real(Dimension::Literal(fr)),
                );
            }
        }
        add_modifier_options(call, &mut opts);

        let op = FeatureOperation::Stored {
            bodies: None,
            tessellations: vec![tess_id],
            origin: StoredOrigin::Base {},
            native_options: opts,
            source_settings: NativeOptions::new(),
        };
        let fid = self.push_feature(Some("polyhedron".to_owned()), op, None)?;
        Ok(fid.into_iter().collect())
    }

    fn lower_boolean(
        &mut self,
        call: &CallStmt,
        op: BooleanOp,
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
    ) -> Result<Vec<FeatureId>, CodecError> {
        let mut child_features = Vec::new();
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("OpenSCAD lowering depth overflow".to_owned()))?;
        for child in &call.children {
            child_features.extend(self.lower_stmt(child, xform, color, next_depth)?);
        }

        if child_features.len() < 2 {
            // 0 or 1 child boolean does not form a valid multi-operand Combine.
            return Ok(child_features);
        }

        checked_inc(&mut self.counts.booleans, "OpenSCAD boolean counter")?;
        let first = child_features[0].clone();
        let target = Some(SetSelection::one(
            Anchor::Input,
            Picked::new(PickTarget::FeatureResult(first)),
        ));
        let tool_picks: Vec<Picked> = child_features[1..]
            .iter()
            .cloned()
            .map(|fid| Picked::new(PickTarget::FeatureResult(fid)))
            .collect();
        let tools = OrderedSelection::named(Anchor::Input, tool_picks).map_err(|err| {
            CodecError::Malformed(format!("invalid boolean tool selection: {err}"))
        })?;

        let mut opts = NativeOptions::new();
        add_modifier_options(call, &mut opts);

        let combine = FeatureOperation::Combine(Box::new(Combine {
            target,
            op: Some(op),
            tools_after: Some(ToolDisposition::Consumed),
            native_options: opts,
            ..Combine::new(tools)
        }));
        let fid = self.push_feature(Some(call.name.clone()), combine, None)?;
        Ok(fid.into_iter().collect())
    }

    fn lower_native_op(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
    ) -> Result<Vec<FeatureId>, CodecError> {
        let mut child_features = Vec::new();
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("OpenSCAD lowering depth overflow".to_owned()))?;
        for child in &call.children {
            child_features.extend(self.lower_stmt(child, xform, color, next_depth)?);
        }
        let mut opts = NativeOptions::new();
        collect_evaluated_native_args(&self.env, &call.args, &mut opts);
        if !xform.is_identity() {
            record_matrix_option(&xform, &mut opts);
        }
        if !child_features.is_empty() {
            let picks: Vec<Picked> = child_features
                .into_iter()
                .map(|fid| Picked::new(PickTarget::FeatureResult(fid)))
                .collect();
            if let Ok(sel) = OrderedSelection::named(Anchor::Input, picks) {
                opts.insert(
                    cadmpeg_ir::codec_name!("openscad:children"),
                    NativeOption::OrderedSelection(sel),
                );
            }
        }
        add_modifier_options(call, &mut opts);
        checked_inc(&mut self.counts.native_ops, "OpenSCAD native op counter")?;
        let fid = self.push_feature(
            Some(call.name.clone()),
            FeatureOperation::Native {
                kind: codec_name_for(&call.name),
                marker: None,
                geometry: None,
                native_options: opts,
                source_settings: NativeOptions::new(),
            },
            None,
        )?;
        Ok(fid.into_iter().collect())
    }

    fn lower_native_leaf(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
    ) -> Result<Vec<FeatureId>, CodecError> {
        let mut opts = NativeOptions::new();
        collect_evaluated_native_args(&self.env, &call.args, &mut opts);
        if !xform.is_identity() {
            record_matrix_option(&xform, &mut opts);
        }
        add_modifier_options(call, &mut opts);
        checked_inc(&mut self.counts.native_ops, "OpenSCAD native op counter")?;
        let fid = self.push_feature(
            Some(call.name.clone()),
            FeatureOperation::Native {
                kind: codec_name_for(&call.name),
                marker: None,
                geometry: None,
                native_options: opts,
                source_settings: NativeOptions::new(),
            },
            None,
        )?;
        Ok(fid.into_iter().collect())
    }

    fn resolve_primitive_placement(
        &mut self,
        xform: &Mat4,
        opts: &mut NativeOptions,
    ) -> Result<
        Option<
            cadmpeg_ir::design::construction::Construction<
                cadmpeg_ir::design::construction::kinds::Frame,
            >,
        >,
        CodecError,
    > {
        if xform.is_identity() {
            return Ok(None);
        }
        if let Some(frame) = xform.rigid_frame() {
            Ok(Some(frame))
        } else {
            checked_inc(
                &mut self.counts.nonrigid_transforms,
                "OpenSCAD nonrigid transform counter",
            )?;
            record_matrix_option(xform, opts);
            Ok(None)
        }
    }

    fn push_feature(
        &mut self,
        name: Option<String>,
        operation: FeatureOperation,
        placement: Option<
            Box<
                cadmpeg_ir::design::construction::Construction<
                    cadmpeg_ir::design::construction::kinds::Frame,
                >,
            >,
        >,
    ) -> Result<Option<FeatureId>, CodecError> {
        if self.next_feature >= MAX_LOWERED_FEATURES {
            self.counts.capped = true;
            return Ok(None);
        }
        let idx = self.next_feature;
        checked_inc(&mut self.next_feature, "OpenSCAD feature index")?;
        let id = FeatureId::mint(format!("openscad:design:feature#f{idx}"))
            .map_err(|err| CodecError::Malformed(format!("invalid feature id: {err}")))?;
        self.ir.design.features.push(Feature {
            name,
            placement,
            ..Feature::new(id.clone(), FeatureDefinition::new(operation))
        });
        self.members.push(Member::Feature(id.clone()));
        Ok(Some(id))
    }

    fn eval_transform(&mut self, builtin: BuiltinKind, args: &[CallArg]) -> Option<Mat4> {
        match builtin {
            BuiltinKind::Translate => {
                let v = self.arg_value(args, "v", 0)?.as_vec3()?;
                Mat4::translate(v)
            }
            BuiltinKind::Scale => {
                let v = self.arg_value(args, "v", 0)?.as_vec3_uniform()?;
                Mat4::scale(v)
            }
            BuiltinKind::Mirror => {
                let v = self.arg_value(args, "v", 0)?.as_vec3()?;
                Mat4::mirror(v)
            }
            BuiltinKind::Rotate => {
                let a = self.arg_value(args, "a", 0)?;
                if let Some(deg_vec) = a.as_vec3() {
                    Mat4::rotate_euler_deg(deg_vec)
                } else if let Some(angle_deg) = a.as_f64() {
                    if let Some(axis) = self.arg_value(args, "v", 1).and_then(|v| v.as_vec3()) {
                        Mat4::rotate_axis_deg(angle_deg, axis)
                    } else {
                        Mat4::rotate_euler_deg([0.0, 0.0, angle_deg])
                    }
                } else {
                    None
                }
            }
            BuiltinKind::Multmatrix => {
                let mat_val = self.arg_value(args, "m", 0)?;
                let m = mat_val.as_vec()?;
                if m.len() < 3 || m.len() > 4 {
                    return None;
                }
                let mut rows = [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ];
                for (r, row_val) in m.iter().enumerate() {
                    let row = row_val.as_vec()?;
                    if row.len() != 4 {
                        return None;
                    }
                    for (c, cell) in row.iter().enumerate() {
                        rows[r][c] = cell.as_f64()?;
                    }
                }
                Mat4::from_rows(rows)
            }
            _ => None,
        }
    }

    fn eval_color(&mut self, args: &[CallArg]) -> Option<Color> {
        let c = self.arg_value(args, "c", 0)?;
        let alpha = self.arg_value(args, "alpha", 1);
        let stated = alpha
            .as_ref()
            .and_then(Value::as_f64)
            .or_else(|| c.as_vec()?.get(3)?.as_f64());
        if stated.is_some_and(|stated| Fraction::new(stated).is_none()) {
            let count = &mut self.counts.unread_opacities;
            if checked_inc(count, "OpenSCAD unread opacity count").is_err() {
                self.counts.capped = true;
            }
            return parse_color_arg(&c, Some(&Value::Number(1.0)));
        }
        parse_color_arg(&c, alpha.as_ref())
    }

    fn eval_import_path(&mut self, args: &[CallArg]) -> Option<String> {
        if let Some(val) = self.arg_value(args, "file", 0) {
            if let Some(s) = val.as_str() {
                if !s.trim().is_empty() {
                    return Some(s.to_owned());
                }
            }
        }
        parser::extract_import_path(args)
    }

    fn named_arg_value(&mut self, args: &[CallArg], name: &str) -> Option<Value> {
        args.iter()
            .find(|arg| arg.name.as_deref() == Some(name))
            .and_then(|arg| {
                self.env
                    .eval_checked(&arg.value, &mut self.eval_budget)
                    .ok()
            })
    }

    fn positional_arg_value(&mut self, args: &[CallArg], pos: usize) -> Option<Value> {
        args.iter()
            .filter(|arg| arg.name.is_none())
            .nth(pos)
            .and_then(|arg| {
                self.env
                    .eval_checked(&arg.value, &mut self.eval_budget)
                    .ok()
            })
    }

    fn arg_value(&mut self, args: &[CallArg], name: &str, pos: usize) -> Option<Value> {
        self.named_arg_value(args, name)
            .or_else(|| self.positional_arg_value(args, pos))
    }

    fn record_external_path(&mut self, path: &str) {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            self.external_paths.insert(trimmed.to_owned());
        }
    }

    fn push_native_include(&mut self, directive: &'static str, path: &str) {
        if self.native_includes.len() < MAX_NATIVE_RECORDS {
            let idx = self.native_includes.len();
            self.native_includes.push(NativeIncludeRecord {
                id: format!("openscad:native:include#i{idx}"),
                directive,
                path: path.to_owned(),
            });
        }
    }

    fn emit_external_assets(&mut self) -> Result<usize, CodecError> {
        let mut count = 0usize;
        for (idx, uri) in self.external_paths.iter().enumerate() {
            if let (Ok(id), Some(uri_nb)) = (
                AssetId::mint(format!("openscad:model:asset#ext{idx}")),
                NonBlankString::new(uri.clone()),
            ) {
                self.ir.model.assets.push(Asset {
                    name: uri_basename(uri),
                    media_type: NonBlankString::new(media_type_for_path(uri)),
                    ..Asset::new(id, AssetContent::External { uri: uri_nb })
                });
                checked_inc(&mut count, "OpenSCAD external asset counter")?;
            }
        }
        Ok(count)
    }
}

fn build_parameter_expression(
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

fn codec_name_for(name: &str) -> CodecName {
    let codec = CodecId::new("openscad");
    codec
        .and_then(|cid| CodecName::new(&cid, name))
        .unwrap_or_else(|| cadmpeg_ir::codec_name!("openscad:op"))
}

fn value_to_native_option(val: &Value) -> Option<NativeOption> {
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
        Value::Range { .. } | Value::Undef => None,
    }
}

fn collect_evaluated_native_args(env: &EvalEnv, args: &[CallArg], opts: &mut NativeOptions) {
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

fn collect_tessellation_hint_args(env: &EvalEnv, args: &[CallArg], opts: &mut NativeOptions) {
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

fn add_modifier_options(call: &CallStmt, opts: &mut NativeOptions) {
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

fn record_matrix_option(xform: &Mat4, opts: &mut NativeOptions) {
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

fn uri_basename(uri: &str) -> Option<NonBlankString> {
    let base = uri.rsplit(['/', '\\']).next().unwrap_or(uri).trim();
    NonBlankString::new(base.to_owned())
}

fn media_type_for_path(path: &str) -> &'static str {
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
