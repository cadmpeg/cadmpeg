// SPDX-License-Identifier: Apache-2.0
//! `OpenSCAD` `.csg` and `.scad` document decoding into [`cadmpeg_ir::CadIr`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetId};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, ParameterId};
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::{RadialDimension, ToolDisposition};
use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, SolidOutput,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picked, SetSelection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::ids::{ProductDefinitionId, TessellationId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength, PositiveLength};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::ast::{BuiltinKind, CallArg, CallStmt, ControlKind, Expr, FormalParam, Stmt};
use crate::decode_meta::{
    add_modifier_options, build_parameter_expression, codec_name_for,
    collect_evaluated_native_args, collect_tessellation_hint_args, emit_summary_losses,
    media_type_for_path, mesh_name, populate_lower_attributes, populate_parse_attributes,
    record_matrix_option, uri_basename, value_to_native_option, LowerCounts, NativeControlRecord,
    NativeFunctionRecord, NativeIncludeRecord, NativeModuleRecord,
};
use crate::dialect;
use crate::eval::{parse_color_arg, EvalBudget, EvalEnv, FunctionDef, Mat4, Value, MAX_EVAL_DEPTH};
use crate::extrude_mesh;
use crate::parser::{self, MAX_PARSE_WORK};

/// Maximum `DesignParameter` records lowered per document.
// resource-cap: MAX_LOWERED_PARAMS = 2
const MAX_LOWERED_PARAMS: usize = 50_000;

/// Maximum `Feature` records lowered per document.
// resource-cap: MAX_LOWERED_FEATURES = 2
pub(crate) const MAX_LOWERED_FEATURES: usize = 100_000;

/// Maximum `polyhedron` or generated tessellations lowered per document.
// resource-cap: MAX_LOWERED_MESHES = 2
const MAX_LOWERED_MESHES: usize = 10_000;

/// Maximum total triangles emitted across all tessellations.
// resource-cap: MAX_LOWERED_TRIANGLES = 2
const MAX_LOWERED_TRIANGLES: usize = 2_000_000;

/// Maximum CSG lowering recursion depth.
// resource-cap: MAX_LOWER_DEPTH = 2
pub(crate) const MAX_LOWER_DEPTH: usize = 64;

/// Maximum expanded procedural statement nodes per document.
// resource-cap: MAX_EXPANDED_NODES = 2
const MAX_EXPANDED_NODES: usize = 50_000;

/// Maximum native inventory records per native arena.
// resource-cap: MAX_NATIVE_RECORDS = 2
const MAX_NATIVE_RECORDS: usize = 50_000;

/// Tolerance for deciding whether cylinder base and top radii are equal.
const RADIUS_EQ_TOL: f64 = 1e-12;

/// Tolerance for zero-twist / unit-scale / full-turn extrude checks.
pub(crate) const EXTRUDE_TOL: f64 = 1e-9;

#[derive(Clone)]
pub(crate) struct ModuleDef {
    pub(crate) params: Vec<FormalParam>,
    pub(crate) body: Vec<Stmt>,
}

#[derive(Clone)]
pub(crate) struct ChildFrame {
    pub(crate) stmts: Vec<Stmt>,
    pub(crate) env: EvalEnv,
}

pub(crate) struct Lowerer<'a> {
    pub(crate) ir: &'a mut CadIr,
    pub(crate) root_def: ProductDefinitionId,
    pub(crate) env: EvalEnv,
    pub(crate) eval_budget: EvalBudget,
    pub(crate) modules: BTreeMap<String, ModuleDef>,
    pub(crate) child_stack: Vec<ChildFrame>,
    expanded_nodes: usize,
    pub(crate) members: Vec<Member>,
    pub(crate) next_feature: usize,
    pub(crate) next_sketch: usize,
    next_mesh: usize,
    external_paths: BTreeSet<String>,
    native_modules: Vec<NativeModuleRecord>,
    native_functions: Vec<NativeFunctionRecord>,
    native_includes: Vec<NativeIncludeRecord>,
    native_controls: Vec<NativeControlRecord>,
    pub(crate) counts: LowerCounts,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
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
    let mut transferred_model = false;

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
            transferred_model = true;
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
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred_model));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

pub(crate) fn checked_inc(counter: &mut usize, context: &'static str) -> Result<(), CodecError> {
    let next = (*counter)
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{context} overflow")))?;
    *counter = next;
    Ok(())
}

impl Lowerer<'_> {
    fn lower_document(&mut self, stmts: &[Stmt]) -> Result<(), CodecError> {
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

        // Lower CSG statement tree in document order.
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
            Some(Value::Range { .. } | Value::Undef | Value::Function(_)) | None => {
                (None, None, NativeOptions::new())
            }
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

    pub(crate) fn eval_for_bindings(
        &mut self,
        bindings: &[CallArg],
    ) -> Option<Vec<(String, Vec<Value>)>> {
        let mut evaluated_bindings: Vec<(String, Vec<Value>)> = Vec::with_capacity(bindings.len());
        let mut total_iters = 1usize;
        for binding in bindings {
            let name = binding.name.as_ref()?;
            let iterable = self
                .env
                .eval_checked(&binding.value, &mut self.eval_budget)
                .ok()?;
            let items = iterable.to_iter_values(&mut self.eval_budget).ok()?;
            let Some(product) = total_iters.checked_mul(items.len()) else {
                self.counts.capped = true;
                return None;
            };
            if product > MAX_EXPANDED_NODES {
                self.counts.capped = true;
                return None;
            }
            total_iters = product;
            evaluated_bindings.push((name.clone(), items));
        }
        Some(evaluated_bindings)
    }

    fn lower_for_control(
        &mut self,
        bindings: &[CallArg],
        body: &[Stmt],
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
    ) -> Result<Option<Vec<FeatureId>>, CodecError> {
        let Some(evaluated_bindings) = self.eval_for_bindings(bindings) else {
            return Ok(None);
        };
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

    fn lower_intersection_for_control(
        &mut self,
        bindings: &[CallArg],
        body: &[Stmt],
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
    ) -> Result<Option<Vec<FeatureId>>, CodecError> {
        let Some(evaluated_bindings) = self.eval_for_bindings(bindings) else {
            return Ok(None);
        };
        let mut groups: Vec<FeatureId> = Vec::new();
        self.expand_intersection_for_bindings(
            &evaluated_bindings,
            body,
            xform,
            color,
            depth,
            &mut groups,
        )?;
        if groups.len() < 2 {
            return Ok(Some(groups));
        }
        let fid = self.emit_combine(
            "intersection_for",
            BooleanOp::Intersect,
            &groups,
            NativeOptions::new(),
        )?;
        Ok(Some(fid.into_iter().collect()))
    }

    fn expand_intersection_for_bindings(
        &mut self,
        bindings: &[(String, Vec<Value>)],
        body: &[Stmt],
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
        out_groups: &mut Vec<FeatureId>,
    ) -> Result<(), CodecError> {
        let Some(((name, items), rest)) = bindings.split_first() else {
            if !self.charge_expanded_node() {
                return Ok(());
            }
            let iter_fids = self.lower_scoped_block(body, xform, color, depth)?;
            if iter_fids.len() == 1 {
                out_groups.extend(iter_fids);
            } else if iter_fids.len() >= 2 {
                if let Some(combined) =
                    self.emit_combine("union", BooleanOp::Join, &iter_fids, NativeOptions::new())?
                {
                    out_groups.push(combined);
                }
            }
            return Ok(());
        };
        let saved_env = self.env.clone();
        for item in items {
            if self.counts.capped {
                break;
            }
            self.env.insert_scoped(name.clone(), item.clone());
            self.expand_intersection_for_bindings(rest, body, xform, color, depth, out_groups)?;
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
                ControlKind::IntersectionFor => {
                    if let Some(emitted) =
                        self.lower_intersection_for_control(header_args, body, xform, color, depth)?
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
            BuiltinKind::Group | BuiltinKind::Render => {
                self.lower_scoped_block(&call.children, xform, color, depth)
            }
            BuiltinKind::Echo => {
                if call.children.is_empty() {
                    Ok(Vec::new())
                } else {
                    self.lower_scoped_block(&call.children, xform, color, depth)
                }
            }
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
            BuiltinKind::Cube => self.lower_cube(call, xform, color),
            BuiltinKind::Sphere => self.lower_sphere(call, xform, color),
            BuiltinKind::Cylinder => self.lower_cylinder(call, xform, color),
            BuiltinKind::Polyhedron => self.lower_polyhedron(call, xform, color),
            BuiltinKind::Union => self.lower_boolean(call, BooleanOp::Join, xform, color, depth),
            BuiltinKind::Difference => {
                self.lower_boolean(call, BooleanOp::Cut, xform, color, depth)
            }
            BuiltinKind::Intersection => {
                self.lower_boolean(call, BooleanOp::Intersect, xform, color, depth)
            }
            BuiltinKind::Hull => {
                if let Some(fids) = self.try_lower_hull_3d(call, xform, color, depth)? {
                    return Ok(fids);
                }
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                self.lower_native_op(call, xform, color, depth)
            }
            BuiltinKind::LinearExtrude => {
                if let Some(fids) = self.try_lower_linear_extrude(call, xform, color, depth)? {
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
            | BuiltinKind::Minkowski
            | BuiltinKind::Projection => {
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                self.lower_native_op(call, xform, color, depth)
            }
            BuiltinKind::Children => self.lower_children_call(call, xform, color, depth),
            BuiltinKind::Assert => {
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
        self.env = frame.env.with_dynamic_from(&module_env);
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

    fn lower_cube(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        color: Option<Color>,
    ) -> Result<Vec<FeatureId>, CodecError> {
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

        if let Some((placement, dims)) = effective.resolve_box_transform(size_val) {
            let (Some(sx), Some(sy), Some(sz)) = (
                PositiveLength::new(dims[0]),
                PositiveLength::new(dims[1]),
                PositiveLength::new(dims[2]),
            ) else {
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                return self.lower_native_leaf(call, xform);
            };
            let mut opts = NativeOptions::new();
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
            return Ok(fid.into_iter().collect());
        }

        // Non-orthogonal non-singular transform (e.g. shear `multmatrix`) ->
        // watertight outward-oriented 6-face parallelepiped tessellation.
        if let Some((verts, tris)) = extrude_mesh::build_parallelepiped_mesh(size_val, &effective) {
            if let Some(mesh) = extrude_mesh::build_corner_shaded_mesh(verts, tris) {
                checked_inc(&mut self.counts.primitives, "OpenSCAD primitive counter")?;
                let fid = self.emit_generated_mesh("cube", mesh, color, call)?;
                return Ok(fid.into_iter().collect());
            }
        }

        let mut opts = NativeOptions::new();
        checked_inc(
            &mut self.counts.nonrigid_transforms,
            "OpenSCAD nonrigid transform counter",
        )?;
        record_matrix_option(&effective, &mut opts);
        add_modifier_options(call, &mut opts);
        let fid = self.push_feature(
            Some("cube".to_owned()),
            FeatureOperation::Native {
                kind: codec_name_for("cube"),
                marker: None,
                geometry: None,
                native_options: opts,
                source_settings: NativeOptions::new(),
            },
            None,
        )?;
        Ok(fid.into_iter().collect())
    }

    fn lower_sphere(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        color: Option<Color>,
    ) -> Result<Vec<FeatureId>, CodecError> {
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

        if let Some((placement, resolved_r)) = xform.resolve_sphere_transform(radius) {
            let Some(pos_r) = PositiveLength::new(resolved_r) else {
                checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                return self.lower_native_leaf(call, xform);
            };
            let mut opts = NativeOptions::new();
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
            return Ok(fid.into_iter().collect());
        }

        // Ellipsoidal / sheared sphere -> watertight closed tessellation.
        let segs =
            extrude_mesh::resolve_segments(&self.env, &call.args, &mut self.eval_budget, radius);
        if let Some((verts, tris)) = extrude_mesh::build_ellipsoid_mesh(radius, &xform, segs) {
            if let Some(mesh) = extrude_mesh::build_corner_shaded_mesh(verts, tris) {
                checked_inc(&mut self.counts.primitives, "OpenSCAD primitive counter")?;
                let fid = self.emit_generated_mesh("sphere", mesh, color, call)?;
                return Ok(fid.into_iter().collect());
            }
        }

        let mut opts = NativeOptions::new();
        checked_inc(
            &mut self.counts.nonrigid_transforms,
            "OpenSCAD nonrigid transform counter",
        )?;
        record_matrix_option(&xform, &mut opts);
        add_modifier_options(call, &mut opts);
        let fid = self.push_feature(
            Some("sphere".to_owned()),
            FeatureOperation::Native {
                kind: codec_name_for("sphere"),
                marker: None,
                geometry: None,
                native_options: opts,
                source_settings: NativeOptions::new(),
            },
            None,
        )?;
        Ok(fid.into_iter().collect())
    }

    fn lower_cylinder(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        color: Option<Color>,
    ) -> Result<Vec<FeatureId>, CodecError> {
        let h = self
            .arg_value(&call.args, "h", 0)
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);
        let (r1, r2) = self.eval_cylinder_radii(&call.args);
        let center = self
            .named_arg_value(&call.args, "center")
            .or_else(|| self.positional_arg_value(&call.args, 3))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if !h.is_finite()
            || h <= 0.0
            || !r1.is_finite()
            || !r2.is_finite()
            || r1 < 0.0
            || r2 < 0.0
            || (r1 <= 0.0 && r2 <= 0.0)
        {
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

        if let Some((placement, rh, rr1, rr2)) = effective.resolve_cylinder_transform(h, r1, r2) {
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
                let (Some(nr1), Some(nr2)) =
                    (NonNegativeLength::new(rr1), NonNegativeLength::new(rr2))
                else {
                    checked_inc(&mut self.counts.pending_ops, "OpenSCAD pending op counter")?;
                    return self.lower_native_leaf(call, xform);
                };
                PrimitiveShape::Cone {
                    radii: [
                        Some(RadialDimension::Radius(Dimension::Literal(nr1))),
                        Some(RadialDimension::Radius(Dimension::Literal(nr2))),
                    ],
                    height: Some(Dimension::Literal(pos_h)),
                    angle: None,
                }
            };
            let mut opts = NativeOptions::new();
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
            return Ok(fid.into_iter().collect());
        }

        // Elliptical / sheared cylinder or cone -> watertight closed tessellation.
        let segs = extrude_mesh::resolve_segments(
            &self.env,
            &call.args,
            &mut self.eval_budget,
            r1.max(r2),
        );
        if let Some((verts, tris)) =
            extrude_mesh::build_tapered_cylinder_mesh(h, r1, r2, &effective, segs)
        {
            if let Some(mesh) = extrude_mesh::build_corner_shaded_mesh(verts, tris) {
                checked_inc(&mut self.counts.primitives, "OpenSCAD primitive counter")?;
                let fid = self.emit_generated_mesh("cylinder", mesh, color, call)?;
                return Ok(fid.into_iter().collect());
            }
        }

        let mut opts = NativeOptions::new();
        checked_inc(
            &mut self.counts.nonrigid_transforms,
            "OpenSCAD nonrigid transform counter",
        )?;
        record_matrix_option(&effective, &mut opts);
        add_modifier_options(call, &mut opts);
        let fid = self.push_feature(
            Some("cylinder".to_owned()),
            FeatureOperation::Native {
                kind: codec_name_for("cylinder"),
                marker: None,
                geometry: None,
                native_options: opts,
                source_settings: NativeOptions::new(),
            },
            None,
        )?;
        Ok(fid.into_iter().collect())
    }

    pub(crate) fn eval_cylinder_radii(&mut self, args: &[CallArg]) -> (f64, f64) {
        if let Some(d1) = self.named_arg_value(args, "d1").and_then(|v| v.as_f64()) {
            let d2 = self
                .named_arg_value(args, "d2")
                .and_then(|v| v.as_f64())
                .unwrap_or(d1);
            (d1 * 0.5, d2 * 0.5)
        } else if let Some(d) = self.named_arg_value(args, "d").and_then(|v| v.as_f64()) {
            (d * 0.5, d * 0.5)
        } else if let Some(r1) = self.named_arg_value(args, "r1").and_then(|v| v.as_f64()) {
            let r2 = self
                .named_arg_value(args, "r2")
                .and_then(|v| v.as_f64())
                .unwrap_or(r1);
            (r1, r2)
        } else if let Some(r) = self.named_arg_value(args, "r").and_then(|v| v.as_f64()) {
            (r, r)
        } else {
            let p1 = self.positional_arg_value(args, 1).and_then(|v| v.as_f64());
            let p2 = self.positional_arg_value(args, 2).and_then(|v| v.as_f64());
            match (p1, p2) {
                (Some(a), Some(b)) => (a, b),
                (Some(a), None) => (a, a),
                _ => (1.0, 1.0),
            }
        }
    }

    pub(crate) fn emit_generated_mesh(
        &mut self,
        label: &str,
        mesh: TessellationMesh,
        color: Option<Color>,
        call: &CallStmt,
    ) -> Result<Option<FeatureId>, CodecError> {
        let tri_count = mesh.triangle_count();
        if self.next_mesh >= MAX_LOWERED_MESHES
            || self
                .counts
                .total_triangles
                .checked_add(tri_count)
                .is_none_or(|total| total > MAX_LOWERED_TRIANGLES)
        {
            self.counts.capped = true;
            return Ok(None);
        }
        let mesh_idx = self.next_mesh;
        checked_inc(&mut self.next_mesh, "OpenSCAD mesh index")?;
        let tess_id = TessellationId::mint(format!("openscad:model:tessellation#t{mesh_idx}"))
            .map_err(|err| CodecError::Malformed(format!("invalid tessellation id: {err}")))?;
        let mut tess = Tessellation::new(tess_id.clone(), mesh, Vec::new())
            .map_err(|err| CodecError::Malformed(format!("invalid generated mesh: {err}")))?;
        tess.of = Meshed::Definition {
            definition: self.root_def.clone(),
            name: mesh_name(label, mesh_idx),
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
        add_modifier_options(call, &mut opts);
        let op = FeatureOperation::Stored {
            bodies: None,
            tessellations: vec![tess_id],
            origin: StoredOrigin::Base {},
            native_options: opts,
            source_settings: NativeOptions::new(),
        };
        self.push_feature(Some(label.to_owned()), op, None)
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
            let v0 = face_idx[0];
            for pair in face_idx[1..].windows(2) {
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
                    [v0, pair[1], pair[0]]
                } else {
                    [v0, pair[0], pair[1]]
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

    fn emit_combine(
        &mut self,
        name: &str,
        op: BooleanOp,
        child_features: &[FeatureId],
        opts: NativeOptions,
    ) -> Result<Option<FeatureId>, CodecError> {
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
        let combine = FeatureOperation::Combine(Box::new(Combine {
            target,
            op: Some(op),
            tools_after: Some(ToolDisposition::Consumed),
            native_options: opts,
            ..Combine::new(tools)
        }));
        self.push_feature(Some(name.to_owned()), combine, None)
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
            return Ok(child_features);
        }
        let mut opts = NativeOptions::new();
        add_modifier_options(call, &mut opts);
        let fid = self.emit_combine(&call.name, op, &child_features, opts)?;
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

    pub(crate) fn push_feature(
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

    pub(crate) fn eval_transform(
        &mut self,
        builtin: BuiltinKind,
        args: &[CallArg],
    ) -> Option<Mat4> {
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

    pub(crate) fn named_arg_value(&mut self, args: &[CallArg], name: &str) -> Option<Value> {
        args.iter()
            .find(|arg| arg.name.as_deref() == Some(name))
            .and_then(|arg| {
                self.env
                    .eval_checked(&arg.value, &mut self.eval_budget)
                    .ok()
            })
    }

    pub(crate) fn positional_arg_value(&mut self, args: &[CallArg], pos: usize) -> Option<Value> {
        args.iter()
            .filter(|arg| arg.name.is_none())
            .nth(pos)
            .and_then(|arg| {
                self.env
                    .eval_checked(&arg.value, &mut self.eval_budget)
                    .ok()
            })
    }

    pub(crate) fn arg_value(&mut self, args: &[CallArg], name: &str, pos: usize) -> Option<Value> {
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
