// SPDX-License-Identifier: Apache-2.0
//! Tool bits and tool controllers.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{PresetId, ToolId};
use cadmpeg_ir::design::units::{AngularSpeed, Feed, Quantity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::process::technology::{FeedRate, FeedRole, Spindle, SpindleDirection, Technology};
use cadmpeg_ir::process::tool::{Cutter, LibraryRef, NcNumbers, Preset, Tool, ToolClass, Uuid};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::topology::Unstated;

use super::parameter::{Fields, Parameters};
use super::source::Class;
use super::{blank_technology, native_name};
use crate::native::{id_key, ObjectRecord};

pub(super) fn is_controller(class: &str) -> bool {
    class == "ToolController"
}

pub(super) fn preset_id(controller: &ObjectRecord) -> Result<PresetId, CodecError> {
    PresetId::mint(format!("fcstd:process:preset#{}", id_key(controller.id())))
        .map_err(CodecError::malformed)
}

pub(super) fn tool_id(object: &ObjectRecord) -> Result<ToolId, CodecError> {
    ToolId::mint(format!("fcstd:process:tool#{}", id_key(object.id())))
        .map_err(CodecError::malformed)
}

pub(super) fn read_controller<'a>(
    ir: &mut CadIr,
    parameters: &mut Parameters<'a>,
    controller: &'a ObjectRecord,
) -> Result<(), CodecError> {
    let bit = parameters.graph.link(controller, "Tool");
    let name = parameters.graph.label(controller).to_owned();
    let mut fields = Fields::new(parameters, controller);
    let tool = match bit {
        Some(bit) => {
            fields.take("Tool");
            tool_id(bit)?
        }
        None => {
            fields.charge("the tool controller names no tool bit");
            let id = tool_id(controller)?;
            ir.process.tools.push(Tool {
                id: id.clone(),
                name: None,
                class: ToolClass::Unclassified,
                native_kind: native_name("ToolController")?,
                library: None,
                unit: None,
                nc: blank_nc(),
                cutter: blank_cutter(),
                insert: None,
                holder: None,
                material: None,
                chip_load: None,
                catalog: None,
                unstated: Some(Unstated::Members),
                native_ref: Some(controller.id().clone()),
            });
            id
        }
    };
    let mut feeds = BTreeMap::new();
    for (name, role) in [
        ("HorizFeed", FeedRole::Cutting),
        ("VertFeed", FeedRole::Plunge),
    ] {
        if let Some(feed) = fields.dimension(name, Feed::new) {
            feeds.insert(role, FeedRate::PerTime(feed));
        }
    }
    let technology = Technology {
        feeds,
        spindle: fields
            .dimension("SpindleSpeed", |turns| {
                AngularSpeed::new(turns * std::f64::consts::PI / 30.0)
            })
            .map(Spindle::Rotation),
        spindle_direction: fields.choice("SpindleDir", |option| match option {
            "Forward" => Some(SpindleDirection::Clockwise),
            "Reverse" => Some(SpindleDirection::CounterClockwise),
            "None" => Some(SpindleDirection::Off),
            _ => None,
        }),
        ..blank_technology()
    };
    let nc = NcNumbers {
        number: fields.count("ToolNumber", 0),
        ..blank_nc()
    };
    fields.rest();
    let unstated = fields.unstated.then_some(Unstated::Members);
    ir.process.presets.push(Preset {
        id: preset_id(controller)?,
        tool,
        name: Some(name),
        nc,
        technology,
        unstated,
        native_ref: Some(controller.id().clone()),
    });
    Ok(())
}

/// The class of a tool's shape, which 1.1 names by its shape type and 1.0 by
/// its shape file.
fn class(shape: &str) -> ToolClass {
    match shape
        .to_ascii_lowercase()
        .replace(['-', '_', ' '], "")
        .as_str()
    {
        "endmill" => ToolClass::FlatEndmill,
        "ballend" => ToolClass::BallEndmill,
        "bullnose" | "torus" => ToolClass::BullnoseEndmill,
        "chamfer" => ToolClass::ChamferMill,
        "dovetail" => ToolClass::DovetailMill,
        "drill" => ToolClass::Drill,
        "probe" => ToolClass::Probe,
        "reamer" => ToolClass::Reamer,
        "slittingsaw" => ToolClass::SlotMill,
        "tap" => ToolClass::Tap,
        "threadmill" => ToolClass::ThreadMill,
        _ => ToolClass::Unclassified,
    }
}

pub(super) fn read_bit<'a>(
    ir: &mut CadIr,
    parameters: &mut Parameters<'a>,
    bit: &'a ObjectRecord,
) -> Result<(), CodecError> {
    let name = parameters.graph.label(bit).to_owned();
    let proxy = parameters.graph.class(bit);
    let mut fields = Fields::new(parameters, bit);
    for name in ["BitBody", "BitPropertyNames", "ShapeName", "ShapeID"] {
        fields.take(name);
    }
    let native = fields
        .text("ShapeID")
        .or_else(|| fields.text("ShapeName"))
        .map_or_else(
            || proxy.map_or_else(|| bit.type_name.clone(), Class::qualified),
            str::to_owned,
        );
    let shape = fields
        .option("ShapeType")
        .or_else(|| fields.text("ShapeName"))
        .unwrap_or_default();
    let class = class(shape);
    let angled = matches!(class, ToolClass::ChamferMill)
        || shape.to_ascii_lowercase().replace(['-', '_'], "") == "vbit";
    if class != ToolClass::Unclassified {
        fields.take("ShapeType");
    }
    let threads = matches!(class, ToolClass::Tap | ToolClass::ThreadMill);
    let cutter = Cutter {
        diameter: fields.dimension("Diameter", positive),
        corner_radius: match fields.dimension("CornerRadius", nonnegative) {
            None if class == ToolClass::BullnoseEndmill => fields.derived(
                &["Diameter", "FlatRadius"],
                "{0} / 2 - {1}",
                Quantity::LENGTH,
                |values| values[0] / 2.0 - values[1],
                nonnegative,
            ),
            radius => radius,
        },
        flute_length: fields.dimension("CuttingEdgeHeight", positive),
        overall_length: fields.dimension("Length", positive),
        shank_diameter: fields.dimension("ShankDiameter", positive),
        tip_diameter: fields.dimension("TipDiameter", nonnegative),
        thread_pitch: threads
            .then(|| fields.dimension("Pitch", positive))
            .flatten(),
        tip_angle: fields.dimension("TipAngle", degrees),
        taper_angle: angled
            .then(|| {
                fields.derived(
                    &["CuttingEdgeAngle"],
                    "{0} / 2",
                    Quantity::ANGLE,
                    |values| values[0] / 2.0,
                    degrees,
                )
            })
            .flatten(),
        flutes: fields.count("Flutes", 1),
        hand: None,
    };
    let chip_load = fields.dimension("Chipload", positive);
    let mut library = None;
    for name in ["ToolBitID", "File"] {
        if let Some(text) = fields.text(name) {
            library = uuid(text)
                .map(LibraryRef::Guid)
                .or_else(|| NonBlankString::new(text).map(LibraryRef::Uri));
            fields.take(name);
            break;
        }
    }
    let material = fields
        .option("Material")
        .or_else(|| fields.text("Material"))
        .and_then(NonBlankString::new);
    if material.is_some() && !fields.driven("Material") {
        fields.take("Material");
    }
    fields.rest();
    let unstated = fields.unstated.then_some(Unstated::Members);
    ir.process.tools.push(Tool {
        id: tool_id(bit)?,
        name: Some(name),
        class,
        native_kind: native_name(&native)?,
        library,
        unit: None,
        nc: blank_nc(),
        cutter,
        insert: None,
        holder: None,
        material,
        chip_load,
        catalog: None,
        unstated,
        native_ref: Some(bit.id().clone()),
    });
    Ok(())
}

fn uuid(text: &str) -> Option<Uuid> {
    let groups = text.split('-').map(str::len).collect::<Vec<_>>();
    if groups != [8, 4, 4, 4, 12] {
        return None;
    }
    let digits = text
        .chars()
        .filter(|digit| *digit != '-')
        .map(|digit| u8::try_from(digit.to_digit(16)?).ok())
        .collect::<Option<Vec<_>>>()?;
    let mut bytes = [0; 16];
    for (byte, pair) in bytes.iter_mut().zip(digits.chunks_exact(2)) {
        *byte = pair[0] << 4 | pair[1];
    }
    Some(Uuid(bytes))
}

pub(super) fn positive(millimetres: f64) -> Option<Length> {
    Length::new(millimetres).filter(|_| millimetres > 0.0)
}

pub(super) fn nonnegative(millimetres: f64) -> Option<Length> {
    Length::new(millimetres).filter(|_| millimetres >= 0.0)
}

pub(super) fn degrees(degrees: f64) -> Option<Angle> {
    Angle::new(degrees.to_radians())
}

fn blank_nc() -> NcNumbers {
    NcNumbers {
        number: None,
        length_offset: None,
        diameter_offset: None,
        turret: None,
    }
}

fn blank_cutter() -> Cutter {
    Cutter {
        diameter: None,
        corner_radius: None,
        flute_length: None,
        overall_length: None,
        shank_diameter: None,
        tip_diameter: None,
        thread_pitch: None,
        tip_angle: None,
        taper_angle: None,
        flutes: None,
        hand: None,
    }
}
