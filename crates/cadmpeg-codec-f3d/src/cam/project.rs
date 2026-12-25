// SPDX-License-Identifier: Apache-2.0
//! Retain source CAM definitions and derived native values.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use std::collections::BTreeMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::Identity as NativeId;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::F3dLossCode;
use cadmpeg_core::json;
use cadmpeg_ir::native::{NativeConvertError, NativeToken};
use serde_json::Value;

use crate::records::cam::{Manufacturing, ManufacturingParameter};

fn native_error(error: NativeConvertError) -> CodecError {
    CodecError::from(error)
}

fn native_name(value: &str) -> Value {
    json!({"codec":"f3d", "value":{"kind":"text", "value":if value.trim().is_empty() { "unknown" } else { value }}})
}

pub(crate) fn store(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    cam: &Manufacturing,
) -> Result<(), CodecError> {
    let namespace = ir.native.own_mut(token);
    namespace
        .set_arena_from(ctx, "cam_setups", &cam.setups)
        .map_err(native_error)?;
    namespace
        .set_arena_from(ctx, "cam_operations", &cam.operations)
        .map_err(native_error)?;
    namespace
        .set_arena_from(ctx, "cam_tools", &cam.tools)
        .map_err(native_error)?;
    Ok(())
}

pub(crate) fn retained_for_decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
) -> Result<Manufacturing, CodecError> {
    let Some(namespace) = ir.native.own(token) else {
        return Ok(Manufacturing::default());
    };
    let mut cam = Manufacturing {
        setups: namespace
            .arena_as_for_decode(ctx, "cam_setups")
            .map_err(native_error)?,
        operations: namespace
            .arena_as_for_decode(ctx, "cam_operations")
            .map_err(native_error)?,
        tools: namespace
            .arena_as_for_decode(ctx, "cam_tools")
            .map_err(native_error)?,
    };
    cam.setups.sort_by(|left, right| {
        (&left.source.member, left.source.start).cmp(&(&right.source.member, right.source.start))
    });
    cam.operations.sort_by(|left, right| {
        (&left.source.member, left.source.start).cmp(&(&right.source.member, right.source.start))
    });
    cam.tools.sort_by(|left, right| {
        (&left.source.member, left.source.start).cmp(&(&right.source.member, right.source.start))
    });
    Ok(cam)
}

#[cfg(test)]
pub(crate) fn retained(ir: &CadIr) -> Result<Manufacturing, CodecError> {
    retained_for_decode(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        ir,
    )
}

pub(crate) fn recover(
    result: Result<(), CodecError>,
    losses: &mut Vec<LossNote>,
    item: &str,
) -> Result<(), CodecError> {
    match result {
        Ok(()) => Ok(()),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            losses.push(F3dLossCode::CamDocumentUnreadable.note(format!("CAM {item}: {error}")));
            Ok(())
        }
    }
}

pub(crate) fn collect(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &crate::container::ContainerScan<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut cam = Manufacturing::default();
    super::read(ctx, scan, &mut cam, losses)?;
    if cam.is_empty() {
        return Ok(());
    }
    let result = admit(ctx, token, ir, &cam, losses);
    recover(result, losses, "native projection")
}

fn admit(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    cam: &Manufacturing,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    store(ctx, token, ir, cam)?;
    let mut projection = Projection::default();
    project(ctx, &mut projection, cam, losses)?;
    projection.store(ctx, token, ir)?;
    losses.push(
        F3dLossCode::CamNativeOnly
            .note("Manufacture data stays in native.f3d and has no CADIR model record"),
    );
    Ok(())
}

#[derive(Default)]
pub(crate) struct Projection {
    pub(crate) setups: Vec<Value>,
    pub(crate) operations: Vec<Value>,
    pub(crate) tools: Vec<Value>,
    pub(crate) parameters: Vec<Value>,
}
impl Projection {
    fn store(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &mut CadIr,
    ) -> Result<(), CodecError> {
        let ns = ir.native.own_mut(token);
        for (name, records) in [
            ("cam_setup_definitions", &self.setups),
            ("cam_operation_definitions", &self.operations),
            ("cam_tool_definitions", &self.tools),
            ("cam_parameters", &self.parameters),
        ] {
            ns.set_arena_from(ctx, name, records)
                .map_err(native_error)?;
        }
        Ok(())
    }
}
#[cfg(test)]
pub(crate) fn projection(ir: &CadIr) -> Projection {
    let ns = ir.native.namespace_any("f3d").unwrap();
    Projection {
        setups: ns.arena_as("cam_setup_definitions").unwrap(),
        operations: ns.arena_as("cam_operation_definitions").unwrap(),
        tools: ns.arena_as("cam_tool_definitions").unwrap(),
        parameters: ns.arena_as("cam_parameters").unwrap(),
    }
}

pub(crate) fn scope(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    member: &str,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    recover(scope_inner(ctx, token, ir, member, losses), losses, member)
}

fn scope_inner(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    member: &str,
    losses: &mut [LossNote],
) -> Result<(), CodecError> {
    let mut cam = retained_for_decode(ctx, token, ir)?;
    if cam.is_empty() {
        return Ok(());
    }
    super::scope_member(&mut cam, member, losses)?;
    let mut projection = Projection::default();
    // `admit` charged the losses of this projection.
    project(ctx, &mut projection, &cam, &mut Vec::new())?;
    projection.store(ctx, token, ir)?;
    store(ctx, token, ir, &cam)
}

/// A native dimension or native value of a source parameter.
type Dim = (i32, i32, i32);
const LENGTH: Dim = (1, 0, 0);
const FEED: Dim = (1, 0, -1);
const SPEED: Dim = (0, 1, -1);

/// The factor to CADIR units (millimeters, radians, seconds) and the
/// quantity of a parameter `unit` text.
fn unit_scale(unit: &str) -> Option<(f64, Dim)> {
    Some(match unit {
        "mm" => (1.0, LENGTH),
        "mm/min" => (1.0 / 60.0, FEED),
        "rpm" => (std::f64::consts::TAU / 60.0, SPEED),
        _ => return None,
    })
}

/// The finite value of a numeric parameter in CADIR units, with its
/// quantity, where its `unit` names one.
fn measure(parameter: &ManufacturingParameter) -> Option<(f64, Dim)> {
    let number = parameter.value.parse::<f64>().ok()?;
    let (scale, quantity) = unit_scale(parameter.unit.as_deref()?)?;
    let converted = number * scale;
    (number.is_finite() && converted.is_finite()).then_some((converted, quantity))
}

/// The native parameter ids of one owner, by source name. The first
/// parameter of a name owns it.
type Ids = BTreeMap<String, String>;

fn parameters(
    ctx: &DecodeContext<'_>,
    ir: &mut Projection,
    owner: &Value,
    id: &str,
    source: &[ManufacturingParameter],
) -> Result<Ids, CodecError> {
    let mut ids = Ids::new();
    for (ordinal, parameter) in source.iter().enumerate() {
        if parameter.name.trim().is_empty() || ids.contains_key(&parameter.name) {
            continue;
        }
        let parameter_id = format!("{id}/parameter/{ordinal}");
        ids.insert(parameter.name.clone(), parameter_id.clone());
        let expression = expression(ctx, parameter)?;
        let mut record = json!({
            "id":parameter_id, "owner":owner, "name":parameter.name,
            "definition":{"kind":"expression", "value":{"kind":"source", "value":{"dialect":{"kind":"fusion_cam"},"tokens":[{"kind":"text","value":expression}]}}},
            "native_ref":id
        });
        if let Ok(number) = parameter.value.parse::<f64>() {
            if number.is_finite() {
                let (converted, quantity) = match measure(parameter) {
                    Some((converted, quantity)) => (converted, Some(quantity)),
                    None => (number, None),
                };
                if converted.is_finite() {
                    record["value"] = json!({"kind":"number","value":converted});
                    if let Some((length, angle, time)) = quantity {
                        record["kind"] = json!({"kind":"quantity","value":{"length":length,"mass":0,"angle":angle,"time":time}});
                    }
                }
            }
        } else if matches!(parameter.value.as_str(), "true" | "false") {
            record["kind"] = json!({"kind":"boolean"});
            record["value"] = json!({"kind":"boolean","value":parameter.value == "true"});
        } else {
            record["kind"] = json!({"kind":"text"});
            record["value"] = json!({"kind":"text","value":parameter.value});
        }
        ir.parameters.push(record);
    }
    Ok(ids)
}

/// The `expression` attribute of a parameter's source element, or its value
/// text where the element states none.
fn expression(
    ctx: &DecodeContext<'_>,
    parameter: &ManufacturingParameter,
) -> Result<String, CodecError> {
    let document = match ctx.parse_xml(&parameter.native_xml, "parse CAM parameter XML") {
        Ok(document) => document,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(parameter.value.clone()),
    };
    Ok(document
        .root_element()
        .attribute("expression")
        .map_or_else(|| parameter.value.clone(), str::to_owned))
}

/// A setup's or operation's parameters, with the ids their records carry.
struct Named<'a> {
    source: &'a [ManufacturingParameter],
    ids: &'a Ids,
}

impl Named<'_> {
    fn parameter(&self, name: &str) -> Option<&ManufacturingParameter> {
        self.source.iter().find(|parameter| parameter.name == name)
    }

    fn text(&self, name: &str) -> Option<&str> {
        self.parameter(name)
            .map(|parameter| parameter.value.as_str())
            .filter(|text| !text.trim().is_empty())
    }

    /// The ids of the parameters a choice is read from.
    fn choice(&self, names: &[&str]) -> Vec<&str> {
        names
            .iter()
            .filter_map(|name| self.ids.get(*name).map(String::as_str))
            .collect()
    }

    /// A dimension bound to the native parameter `name`, where that
    /// parameter states a number in the quantity `want` by its unit.
    fn dimension(&self, name: &str, want: Dim) -> Option<Value> {
        let (_, quantity) = measure(self.parameter(name)?)?;
        let id = self.ids.get(name)?;
        (quantity == want)
            .then(|| json!({"kind":"parameter", "value":{"kind":"native", "value":id}}))
    }
}

fn technology(named: &Named<'_>) -> Value {
    let mut result = json!({"feeds":[]});
    let feeds: Vec<_> = [
        ("tool_feedCutting", "cutting"),
        ("tool_feedPlunge", "plunge"),
        ("tool_feedRamp", "ramp"),
        ("tool_feedEntry", "entry"),
        ("tool_feedExit", "exit"),
    ]
    .into_iter()
    .filter_map(|(name, role)| {
        named
            .dimension(name, FEED)
            .map(|value| json!([{"kind":role}, {"kind":"per_time", "value":value}]))
    })
    .collect();
    result["feeds"] = json!(feeds);
    if let Some(speed) = named.dimension("tool_spindleSpeed", SPEED) {
        result["spindle"] = json!({"kind":"rotation", "value":speed});
    }
    for (source, field) in [
        ("stepover", "stepover"),
        ("maximumStepdown", "stepdown"),
        ("tolerance", "tolerance"),
        ("stockToLeave", "stock_to_leave_radial"),
        ("verticalStockToLeave", "stock_to_leave_axial"),
    ] {
        if let Some(value) = named.dimension(source, LENGTH) {
            result[field] = value;
        }
    }
    result
}

fn literal(value: f64) -> Value {
    json!({"kind":"literal", "value":value})
}

/// The stock rule. `job_stockMode` `default` is a relative box, whose
/// offsets `job_stockOffsetMode` `simple` states; any other stock mode, or an
/// offset mode other than `simple`, keeps the source's mode name.
fn stock(named: &Named<'_>, losses: &mut Vec<LossNote>) -> Option<Value> {
    let mode = named.text("job_stockMode")?;
    let mut value = json!({"kind":"native","value":mode});
    let mut read = vec!["job_stockMode"];
    if mode == "default" {
        read.push("job_stockOffsetMode");
        if named.text("job_stockOffsetMode") == Some("simple") {
            let sides = named.dimension("job_stockOffsetSides", LENGTH);
            let top = named.dimension("job_stockOffsetTop", LENGTH);
            let bottom = named.dimension("job_stockOffsetBottom", LENGTH);
            value = json!({"kind":"relative", "value":{
                "low":[sides.clone(), sides.clone(), bottom],
                "high":[sides.clone(), sides, top]}});
        } else {
            losses.push(F3dLossCode::CamStockOffsetModeUnread.note(format!(
                "CAM stock offset mode {:?} of parameter {} is not the simple mode; the stock keeps its source mode name and the offsets stay in the setup parameters",
                named.text("job_stockOffsetMode").unwrap_or(""),
                named
                    .ids
                    .get("job_stockOffsetMode")
                    .map_or("(absent)", String::as_str)
            )));
        }
    }
    Some(json!({"value":value, "parameters":named.choice(&read)}))
}

/// The WCS rules: `wcs_orientation_mode` `modelOrientation` is the model
/// axes; every other mode keeps its source name.
fn wcs(named: &Named<'_>) -> Value {
    let mut wcs = json!({});
    if let Some(mode) = named.text("wcs_origin_mode") {
        wcs["origin"] = json!({"value":{"kind":"native","value":mode},
            "parameters":named.choice(&["wcs_origin_mode"])});
    }
    if let Some(mode) = named.text("wcs_orientation_mode") {
        let value = if mode == "modelOrientation" {
            json!({"kind":"model"})
        } else {
            json!({"kind":"native","value":mode})
        };
        wcs["orientation"] =
            json!({"value":value, "parameters":named.choice(&["wcs_orientation_mode"])});
    }
    wcs
}

fn definition_id(id: &str) -> String {
    id.replace(":cam_setup#", ":setup#")
        .replace(":cam_operation#", ":operation#")
        .replace(":cam_tool#", ":tool#")
}

fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut Projection,
    cam: &Manufacturing,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut steps: BTreeMap<&NativeId, Vec<Value>> = BTreeMap::new();
    for operation in &cam.operations {
        steps
            .entry(&operation.setup)
            .or_default()
            .push(json!({"kind":"operation","value":definition_id(operation.id.as_str())}));
    }
    for setup in &cam.setups {
        let ids = parameters(
            ctx,
            ir,
            &json!({"kind":"setup","value":definition_id(setup.id.as_str())}),
            setup.id.as_str(),
            &setup.parameters,
        )?;
        let named = Named {
            source: &setup.parameters,
            ids: &ids,
        };
        let mut record = json!({"id":definition_id(setup.id.as_str()),"steps":[],"workpieces":[],"wcs":{},"work_offsets":[],"native_ref":setup.id});
        if let Some(name) = &setup.name {
            record["name"] = json!(name);
        }
        if let Some(stock) = stock(&named, losses) {
            record["stock"] = stock;
        }
        record["wcs"] = wcs(&named);
        record["steps"] = json!(steps.get(&setup.id).map_or(&[][..], Vec::as_slice));
        ir.setups.push(record);
    }
    for tool in &cam.tools {
        let mut record = json!({"id":definition_id(tool.id.as_str()),"class":"unclassified","native_kind":native_name(tool.tool_type.as_deref().unwrap_or("unknown")),"nc":{},"cutter":{},"native_ref":tool.id});
        if let Some(number) = tool
            .number
            .as_ref()
            .and_then(|number| number.parse::<u32>().ok())
        {
            record["nc"]["number"] = json!({"kind":"literal","value":number});
        }
        let class = match tool.tool_type.as_deref() {
            Some("flat end mill") => "flat_endmill",
            Some("ball end mill") => "ball_endmill",
            Some("face mill") => "face_mill",
            Some("drill") => "drill",
            _ => "unclassified",
        };
        record["class"] = json!(class);
        let tool_unit = tool
            .parameters
            .iter()
            .find(|parameter| parameter.name == "tool.unit");
        let tool_scale = match tool_unit.map(|parameter| parameter.value.as_str()) {
            Some("inches" | "inch" | "in") => Some(25.4),
            Some("millimeters" | "millimeter" | "mm") | None => Some(1.0),
            Some(_) => None,
        };
        for (names, field) in [
            (["tool_diameter", "body.diameter"], "diameter"),
            (["tool_cornerRadius", "body.corner-radius"], "corner_radius"),
            (["tool_fluteLength", "body.flute-length"], "flute_length"),
            (
                ["tool_overallLength", "body.overall-length"],
                "overall_length",
            ),
        ] {
            if let Some(converted) = names.iter().find_map(|name| {
                let parameter = tool
                    .parameters
                    .iter()
                    .find(|parameter| parameter.name == *name)?;
                if parameter.unit.is_some() {
                    return measure(parameter)
                        .filter(|(_, quantity)| *quantity == LENGTH)
                        .map(|(value, _)| value);
                }
                let Some(tool_scale) = tool_scale else {
                    losses.push(F3dLossCode::CamToolUnitUnread.note(format!(
                        "Tool {} cutter {field}: unit {}",
                        tool.id,
                        tool_unit.map_or("", |parameter| parameter.value.as_str())
                    )));
                    return None;
                };
                let value = parameter.value.parse::<f64>().ok()?;
                let body = name.starts_with("body.");
                let converted = value * if body { tool_scale } else { 1.0 };
                if !value.is_finite() || !converted.is_finite() {
                    return None;
                }
                if !body || tool_unit.is_none() {
                    losses.push(F3dLossCode::CamToolUnitAssumed.note(format!(
                        "Tool {} cutter {field}: {name} assumes millimeters",
                        tool.id
                    )));
                }
                Some(converted)
            }) {
                record["cutter"][field] = literal(converted);
            }
        }
        let mut catalog = json!({});
        if let Some(vendor) = &tool.vendor {
            if !vendor.trim().is_empty() {
                catalog["vendor"] = json!(vendor);
            }
        }
        if let Some(product) = &tool.product {
            if !product.trim().is_empty() {
                catalog["product_id"] = json!(product);
            }
        }
        if catalog
            .as_object()
            .is_some_and(|catalog| !catalog.is_empty())
        {
            record["catalog"] = catalog;
        }
        ir.tools.push(record);
        parameters(
            ctx,
            ir,
            &json!({"kind":"tool","value":definition_id(tool.id.as_str())}),
            tool.id.as_str(),
            &tool.parameters,
        )?;
    }
    let setups: std::collections::BTreeSet<&NativeId> =
        cam.setups.iter().map(|setup| &setup.id).collect();
    for operation in &cam.operations {
        use crate::records::cam::ManufacturingStrategy;
        if !setups.contains(&operation.setup) {
            losses.push(F3dLossCode::CamOperationUnreadable.note(format!(
                "CAM operation {} names undefined setup {}; operation omitted",
                operation.id, operation.setup
            )));
            continue;
        }
        let class = match operation.family {
            ManufacturingStrategy::Face => json!({"kind":"milling","value":"plane"}),
            ManufacturingStrategy::Drilling => json!({"kind":"drilling","value":"drilling"}),
            ManufacturingStrategy::Adaptive2d | ManufacturingStrategy::Pocket2d => {
                json!({"kind":"milling","value":"bottom_and_side"})
            }
            ManufacturingStrategy::Contour2d => json!({"kind":"milling","value":"side"}),
            ManufacturingStrategy::Adaptive3d
            | ManufacturingStrategy::Parallel
            | ManufacturingStrategy::Scallop => json!({"kind":"milling","value":"freeform"}),
            ManufacturingStrategy::Other => json!({"kind":"unclassified"}),
        };
        let mut record = json!({"id":definition_id(operation.id.as_str()),"kind":{"kind":"machining","class":class},"native_kind":native_name(&operation.strategy),"features":[],"groups":[],"geometry":[],"heights":{},"radii":{},"axial":{},"technology":{"feeds":[]},"configuration_states":{},"native_ref":operation.id});
        if let Some(name) = &operation.name {
            record["name"] = json!(name);
        }
        if let Some(tool) = &operation.tool {
            record["tooling"] = json!({"kind":"tool","value":definition_id(tool.as_str())});
        }
        let ids = parameters(
            ctx,
            ir,
            &json!({"kind":"operation","value":definition_id(operation.id.as_str())}),
            operation.id.as_str(),
            &operation.parameters,
        )?;
        record["technology"] = technology(&Named {
            source: &operation.parameters,
            ids: &ids,
        });
        ir.operations.push(record);
    }
    Ok(())
}

pub(crate) fn merge_native(
    token: NativeToken,
    target: &mut cadmpeg_ir::native::Native,
    source: &mut cadmpeg_ir::native::Native,
) {
    let source = source.own_mut(token);
    let target = target.own_mut(token);
    for name in [
        "cam_setups",
        "cam_operations",
        "cam_tools",
        "cam_setup_definitions",
        "cam_operation_definitions",
        "cam_tool_definitions",
        "cam_parameters",
    ] {
        if let Some((key, mut records)) = source.arenas_mut().remove_entry(name) {
            target
                .arenas_mut()
                .entry(key)
                .or_default()
                .append(&mut records);
        }
    }
}

#[cfg(test)]
mod tests;
