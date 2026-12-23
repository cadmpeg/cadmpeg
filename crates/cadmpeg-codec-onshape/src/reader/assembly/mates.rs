// SPDX-License-Identifier: Apache-2.0
//! Evaluated mate connector projection.

use super::{key, Structure};
use super::{split_rows, Rows};
use crate::archive::source_record;
use crate::error::Error;
use crate::loss::OnshapeLossCode;
use crate::reader::design::parameters::measures;
use crate::reader::history::History;
use crate::reader::{expression, parameter};
use crate::reader::{id, optional_rows, rows, text, Mapping};
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Alignment, AxisLimits, Bounds, JointMotion};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::products::JointId;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::dropped_with;
use cadmpeg_ir::unknown::part::Cause;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// One evaluated mate, as the assembly record stores it.
#[derive(Debug, Clone)]
pub(in crate::reader) struct Mate {
    pub(in crate::reader) id: JointId,
    pub(in crate::reader) motion: JointMotion,
    pub(in crate::reader) limits: Vec<AxisLimits>,
    pub(in crate::reader) parameters: Vec<parameter::Parameter>,
    pub(in crate::reader) alignment: Option<Alignment>,
    pub(in crate::reader) frames: [Transform; 2],
    pub(in crate::reader) native_paths: [Vec<String>; 2],
    pub(in crate::reader) listed: Vec<String>,
    pub(in crate::reader) suppressed: bool,
    pub(in crate::reader) nested: bool,
    /// Whether the record stores a quantity of the mate that is not read.
    pub(in crate::reader) unread: bool,
}

const MATE_AXIS_DOT_TOLERANCE: f64 = 1e-12;

/// Projects the mates of the assembly `assembly`, the source record at
/// `source`, at the occurrence path `path`.
pub(super) fn project(
    structure: &mut Structure<'_, '_>,
    assembly: &Value,
    path: &[String],
    suppressed: bool,
    source: &str,
) -> Result<(), Error> {
    let mut notes = 0;
    if structure.mate_exhausted {
        return Ok(());
    }
    let features = match split_rows(assembly, "features") {
        Rows::Read(features) => features,
        Rows::Bounded(reason) => {
            structure.mate_loss(
                &mut notes,
                &key(path),
                OnshapeLossCode::MateUnsupported,
                reason,
            )?;
            return Ok(());
        }
        Rows::Malformed(reason) => {
            structure.report.give_up_as(
                &format!("{source}/features"),
                &key(path),
                (Cause::Unreadable, OnshapeLossCode::MateUnsupported),
                reason,
            );
            return Ok(());
        }
    };
    let mut kept = BTreeMap::<JointId, &Value>::new();
    for (position, feature) in features.iter().enumerate() {
        if !structure.admit_mate_work()? {
            break;
        }
        let native = feature
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("feature");
        let feature_type = feature
            .get("featureType")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        if feature_type != "mate" {
            structure.mate_loss(
                &mut notes,
                native,
                OnshapeLossCode::AssemblyFeatureUnsupported,
                format!("assembly feature type {feature_type} retains its native response"),
            )?;
            continue;
        }
        if let Some((joint, needs)) = dropped_joint(structure, feature, path) {
            structure
                .report
                .notes
                .push(dropped_with(joint, source_record(&needs)));
            continue;
        }
        match mate(structure, feature, path, suppressed) {
            Ok(mut mate) => {
                if !structure.joint_ids.insert(mate.id.clone()) {
                    if kept.get(&mate.id) == Some(&feature) {
                        structure.mate_loss(
                            &mut notes,
                            native,
                            OnshapeLossCode::MateUnsupported,
                            "mate identity repeats with the same content; retained the first joint",
                        )?;
                    } else {
                        structure.report.give_up_as(
                            &format!("{source}/features/{position}"),
                            native,
                            (Cause::Unreadable, OnshapeLossCode::AssemblyRecordRepeated),
                            "mate identity repeats with different content; retained the first joint",
                        );
                    }
                    continue;
                }
                kept.insert(mate.id.clone(), feature);
                if mate.nested {
                    structure.mate_loss(
                        &mut notes,
                        native,
                        OnshapeLossCode::MateFrameAssumed,
                        "nested matedCS is interpreted in the placed part coordinates; ONSHAPE-011",
                    )?;
                }
                if mate.alignment.is_none() {
                    structure.mate_loss(
                        &mut notes,
                        native,
                        OnshapeLossCode::MateFrameUnresolved,
                        "solved connector world frames leave the axis sense unstated",
                    )?;
                }
                let unread = quantities(structure, assembly, feature, &mut notes, &mut mate)?;
                mate.unread = unread.partial || !unread.causes.is_empty();
                structure.mates.push(mate);
                if !unread.causes.is_empty() {
                    structure.mate_loss(
                        &mut notes,
                        native,
                        OnshapeLossCode::MateLimitsUnresolved,
                        unread.detail(),
                    )?;
                }
            }
            Err((code, reason)) => structure.mate_loss(&mut notes, native, code, reason)?,
        }
    }
    Ok(())
}

/// The mate types that map to a paired joint.
const PAIRED_MATE_TYPES: [&str; 7] = [
    "FASTENED",
    "REVOLUTE",
    "SLIDER",
    "CYLINDRICAL",
    "PLANAR",
    "PIN_SLOT",
    "BALL",
];

/// The joint that the mate `feature` at the occurrence path `path` maps to
/// where the instance that one of its connectors names is given up, and
/// the source address of that instance. A mate names such a joint where
/// each of its two connectors states a valid occurrence path and frame, and
/// each connector under no given-up instance resolves. A planar mate takes
/// its sense from the placements of both connectors, so it names none.
fn dropped_joint(
    structure: &Structure<'_, '_>,
    feature: &Value,
    path: &[String],
) -> Option<(Identity, String)> {
    let data = feature.get("featureData")?;
    if !text(data, "mateType")
        .is_ok_and(|kind| kind != "PLANAR" && PAIRED_MATE_TYPES.contains(&kind))
    {
        return None;
    }
    let native = text(feature, "id").ok()?;
    let [first, second] = rows(data, "matedEntities").ok()? else {
        return None;
    };
    let mut needs = None;
    for entity in [first, second] {
        let occurrence = occurrence_path(entity, path).ok()?;
        let given_up = (path.len() + 1..=occurrence.len())
            .find_map(|end| structure.given_up.get(&occurrence[..end]));
        match given_up {
            Some(record) => {
                mated_frame(entity).ok()?;
                needs.get_or_insert_with(|| record.clone());
            }
            None => {
                connector(structure, entity, path).ok()?;
            }
        }
    }
    let joint = Identity::try_from(id("joint", &format!("{}:{native}", key(path)))).ok()?;
    Some((joint, needs?))
}

struct Connector {
    frame: Transform,
    world: Option<Transform>,
    nested: bool,
    /// The native path from the root to the mated occurrence.
    steps: Vec<String>,
}
type MateResult = Result<Mate, (OnshapeLossCode, String)>;
fn unsupported(reason: String) -> (OnshapeLossCode, String) {
    (OnshapeLossCode::MateUnsupported, reason)
}
fn mate(
    structure: &Structure<'_, '_>,
    feature: &Value,
    path: &[String],
    suppressed: bool,
) -> MateResult {
    let data = feature
        .get("featureData")
        .ok_or_else(|| unsupported("mate featureData is missing".into()))?;
    let [first, second] = rows(data, "matedEntities").map_err(unsupported)? else {
        return Err(unsupported("mate requires two evaluated connectors".into()));
    };
    let first = connector(structure, first, path).map_err(unsupported)?;
    let second = connector(structure, second, path).map_err(unsupported)?;
    let alignment = alignment(first.world, second.world);
    let motion = match text(data, "mateType").map_err(unsupported)? {
        "FASTENED" => JointMotion::Rigid,
        "REVOLUTE" => JointMotion::Revolute { axis: FrameAxis::Z },
        "SLIDER" => JointMotion::Slider { axis: FrameAxis::Z },
        "CYLINDRICAL" => JointMotion::Cylindrical { axis: FrameAxis::Z },
        "PLANAR" => {
            if alignment.is_none() {
                return Err((
                    OnshapeLossCode::MateFrameUnresolved,
                    "planar mate requires a resolved axis sense; retained its native response"
                        .into(),
                ));
            }
            JointMotion::Planar { axis: FrameAxis::Z }
        }
        "PIN_SLOT" => JointMotion::PinSlot {
            axis: FrameAxis::Z,
            slide: FrameAxis::X,
        },
        "BALL" => JointMotion::Ball,
        other => {
            return Err(unsupported(format!(
                "mate type {other} retains its native response"
            )))
        }
    };
    let native = text(feature, "id").map_err(unsupported)?;
    let joint = id("joint", &format!("{}:{native}", key(path)))
        .try_into()
        .map_err(|e| unsupported(format!("{e}")))?;
    let suppressed = suppressed
        || feature
            .get("suppressed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let nested = first.nested || second.nested;
    Ok(Mate {
        id: joint,
        motion,
        limits: Vec::new(),
        parameters: Vec::new(),
        alignment,
        frames: [first.frame, second.frame],
        native_paths: [first.steps, second.steps],
        listed: path.to_vec(),
        suppressed,
        nested,
        unread: false,
    })
}
fn alignment(first: Option<Transform>, second: Option<Transform>) -> Option<Alignment> {
    let first = first?.affine_rows();
    let second = second?.affine_rows();
    let dot = first
        .iter()
        .zip(second)
        .map(|(a, b)| a[2] * b[2])
        .sum::<f64>();
    if !dot.is_finite() {
        return None;
    }
    if dot > MATE_AXIS_DOT_TOLERANCE {
        Some(Alignment::Aligned)
    } else if dot < -MATE_AXIS_DOT_TOLERANCE {
        Some(Alignment::Opposed)
    } else {
        None
    }
}
/// The occurrence path that the mated `entity` of a mate at `parent` names.
fn occurrence_path(entity: &Value, parent: &[String]) -> Mapping<Vec<String>> {
    let mut path = parent.to_vec();
    let components = rows(entity, "matedOccurrence")?;
    if parent.len() + components.len() > super::ASSEMBLY_DEPTH {
        return Err("mate occurrence path exceeds the supported depth".into());
    }
    for component in components {
        path.push(
            component
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("mate occurrence component is invalid")?
                .to_owned(),
        );
    }
    Ok(path)
}

fn connector(
    structure: &Structure<'_, '_>,
    entity: &Value,
    parent: &[String],
) -> Mapping<Connector> {
    let path = occurrence_path(entity, parent)?;
    let placement = structure
        .placements
        .get(&path)
        .ok_or("mate occurrence path is unresolved")?;
    let frame = mated_frame(entity)?;
    let world = placement
        .world
        .map(|world| world.compose(frame))
        .transpose()
        .map_err(|reason| format!("solved connector world frame is invalid: {reason}"))?;
    Ok(Connector {
        frame,
        world,
        nested: path.len() - parent.len() > 1,
        steps: path,
    })
}

/// The frame that the mated `entity` states in its occurrence.
fn mated_frame(entity: &Value) -> Mapping<Transform> {
    let cs = entity
        .get("matedCS")
        .ok_or("evaluated mate coordinate system is missing")?;
    let vector = |field| -> Mapping<[f64; 3]> {
        let [x, y, z] = rows(cs, field)? else {
            return Err(format!("{field} requires three values"));
        };
        let scalar = |v: &Value| {
            v.as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("{field} requires finite values"))
        };
        Ok([scalar(x)?, scalar(y)?, scalar(z)?])
    };
    let [ox, oy, oz] = vector("origin")?;
    let [xx, xy, xz] = vector("xAxis")?;
    let [yx, yy, yz] = vector("yAxis")?;
    let [zx, zy, zz] = vector("zAxis")?;
    let frame = Transform::affine([
        [xx, yx, zx, ox * 1000.0],
        [xy, yy, zy, oy * 1000.0],
        [xz, yz, zz, oz * 1000.0],
    ])
    .ok_or("mate frame exceeds finite coordinates")?;
    if !frame.is_proper_rigid() {
        return Err("mate axes do not form a proper rigid frame".into());
    }
    Ok(frame)
}

/// Why a stored quantity of a mate is not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unbound {
    Switchless,
    Shapeless,
    Blank,
    OtherQuantity,
    Inverted,
    Cone,
    Evaluated,
    Offset,
    UnknownLimit,
    Unclassified,
}

impl Unbound {
    fn reason(self) -> &'static str {
        match self {
            Self::Switchless => "no switch states whether the bound applies",
            Self::Shapeless => "the bound is not a quantity row",
            Self::Blank => "the bound states neither an expression nor a number with a unit",
            Self::OtherQuantity => {
                "the bound measures a length for an angle or an angle for a length"
            }
            Self::Inverted => "the lower bound is above the upper bound",
            Self::Cone => "a joint limit holds no cone angle",
            Self::Evaluated => "the evaluated limits have no known form",
            Self::Offset => "the connector frames do not state whether they include the offset",
            Self::UnknownLimit => "the axis and side of the limit are not known",
            Self::Unclassified => "the meaning of the parameter is not known",
        }
    }
}

/// The stored quantities of a mate that are not read.
#[derive(Default)]
struct Unread {
    causes: BTreeMap<Unbound, BTreeSet<String>>,
    /// Whether a list of quantities is not read, or not read to its end.
    partial: bool,
}

impl Unread {
    fn add(&mut self, cause: Unbound, name: String) {
        self.causes.entry(cause).or_default().insert(name);
    }

    fn detail(&self) -> String {
        let causes: Vec<String> = self
            .causes
            .iter()
            .map(|(cause, names)| {
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                format!("{}: {}", cause.reason(), names.join(", "))
            })
            .collect();
        format!(
            "mate parameters retain their native response; {}",
            causes.join("; ")
        )
    }
}

fn quantities(
    structure: &mut Structure<'_, '_>,
    assembly: &Value,
    feature: &Value,
    notes: &mut usize,
    mate: &mut Mate,
) -> Result<Unread, Error> {
    let mut partial = false;
    let eid = assembly
        .get("elementId")
        .and_then(Value::as_str)
        .unwrap_or(structure.root_element);
    let native = feature.get("id").and_then(Value::as_str).unwrap_or("");
    let response = structure
        .index
        .native_features
        .get(&(eid.into(), native.into()))
        .copied();
    let mut fields = Vec::new();
    let mut stored = BTreeMap::<String, &Value>::new();
    let mut restated = BTreeSet::new();
    for owner in [Some(feature), feature.get("featureData"), response]
        .into_iter()
        .flatten()
    {
        let Ok(rows) = optional_rows(owner, "parameters") else {
            structure.mate_loss(
                notes,
                native,
                OnshapeLossCode::AssemblyRecordUnsupported,
                "mate parameters require an array; retained the native response",
            )?;
            partial = true;
            continue;
        };
        for parameter in rows {
            if !structure.admit_mate_work()? {
                return Ok(Unread {
                    partial: true,
                    ..Unread::default()
                });
            }
            let native = parameter
                .get("parameterId")
                .and_then(Value::as_str)
                .unwrap_or("unnamed parameter");
            if stored
                .insert(native.to_owned(), parameter)
                .is_some_and(|earlier| !same_statement(earlier, parameter))
            {
                restated.insert(native.to_owned());
            }
        }
        if let Some(owner) = owner.as_object() {
            for (name, value) in owner {
                if !structure.admit_mate_work()? {
                    return Ok(Unread {
                        partial: true,
                        ..Unread::default()
                    });
                }
                let lower = name.to_ascii_lowercase();
                if lower.contains("limit") || lower.contains("offset") {
                    fields.push((name.clone(), None, value));
                }
            }
        }
    }
    // The last list that states a row states the parameter.
    let parameters: Vec<(String, Option<&Value>, &Value)> = stored
        .iter()
        .map(|(name, row)| {
            let value = stated_expression(row)
                .or_else(|| row.get("value"))
                .or_else(|| row.get("expression"))
                .unwrap_or(&Value::Null);
            (name.clone(), Some(*row), value)
        })
        .chain(fields)
        .collect();
    let switches: Vec<Switch> = parameters
        .iter()
        .filter(|(name, _, value)| {
            let last = stored.get(name).and_then(|row| row.get("value"));
            last.unwrap_or(value).as_bool() == Some(false)
        })
        .filter_map(|(name, _, _)| Switch::new(name))
        .collect();
    let mut unread = Unread {
        partial,
        ..Unread::default()
    };
    let enabled = stored
        .get("limitsEnabled")
        .and_then(|row| row.get("value"))
        .and_then(Value::as_bool);
    let mut bounds = BTreeMap::<(bool, u8), [Option<LimitBound>; 2]>::new();
    // The parameters whose last row states a bound, or states that there is none.
    let mut read = BTreeSet::new();
    for (name, row, value) in parameters {
        if matches!(
            name.as_str(),
            "mateType"
                | "mateConnectorQueryList"
                | "mateConnectors"
                | "mateConnectorsQuery"
                | "entities"
                | "name"
                | "suppressed"
                | "primaryAxisAlignment"
                | "secondaryAxisAlignment"
                | "flipPrimaryAxis"
                | "flipSecondaryAxis"
        ) {
            continue;
        }
        if name == "mateLimits" && value.as_object().is_some_and(serde_json::Map::is_empty) {
            continue;
        }
        let null = row.is_some_and(is_null);
        if let Some((angle, axis, minimum)) = limit_axis(&name) {
            if enabled == Some(false) || !visible_limit(&mate.motion, angle, axis) {
                continue;
            }
            if null {
                read.insert(name);
                continue;
            }
            let bound = match row {
                _ if enabled.is_none() => Err(Unbound::Switchless),
                Some(row) => limit_bound(row, &name, angle, mate),
                None => Err(Unbound::Shapeless),
            };
            match bound {
                Ok(bound) => {
                    let side = usize::from(!minimum);
                    bounds.entry((angle, axis)).or_default()[side] = Some(bound);
                    read.insert(name);
                }
                Err(cause) => unread.add(cause, name),
            }
            continue;
        }
        if name == "limitEulerConeAngleMax" {
            if enabled == Some(false) || !matches!(mate.motion, JointMotion::Ball) {
                continue;
            }
            if null {
                read.insert(name);
            } else if enabled.is_none() {
                unread.add(Unbound::Switchless, name);
            } else {
                unread.add(Unbound::Cone, name);
            }
            continue;
        }
        if name == "limitsEnabled" {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let offset = lower.contains("offset");
        if !offset && !lower.contains("limit") {
            unread.add(Unbound::Unclassified, name);
            continue;
        }
        let tokens = name_tokens(&name);
        // A boolean enable switch states a mode. It is not a limit value.
        if switches.iter().any(|switch| switch.governs(&tokens))
            || (value.is_boolean() && Switch::new(&name).is_some())
        {
            continue;
        }
        if null || value.as_bool() == Some(false) || (offset && states_zero(value)) {
            read.insert(name);
            continue;
        }
        let cause = if offset {
            Unbound::Offset
        } else if name == "mateLimits" {
            Unbound::Evaluated
        } else {
            Unbound::UnknownLimit
        };
        unread.add(cause, name);
    }
    for ((angle, axis), [min, max]) in bounds {
        if let (Some(min), Some(max)) = (&min, &max) {
            if min
                .number
                .zip(max.number)
                .is_some_and(|(min, max)| min > max)
            {
                for bound in [min, max] {
                    read.remove(&bound.parameter.name);
                    unread.add(Unbound::Inverted, bound.parameter.name.clone());
                }
                continue;
            }
        }
        let [min, max] = [min, max].map(|bound| {
            bound.map(|bound| {
                let id = bound.parameter.id.clone();
                mate.parameters.push(bound.parameter);
                id
            })
        });
        let axis = frame_axis(axis);
        mate.limits.push(if angle {
            AxisLimits::Rotation {
                axis,
                limits: Some(Bounds {
                    min: min.map(Dimension::Parameter),
                    max: max.map(Dimension::Parameter),
                }),
                rest: None,
            }
        } else {
            AxisLimits::Translation {
                axis,
                limits: Some(Bounds {
                    min: min.map(Dimension::Parameter),
                    max: max.map(Dimension::Parameter),
                }),
                rest: None,
            }
        });
    }
    restated.retain(|name| Switch::new(name).is_some() || read.contains(name));
    let mut assumed = Vec::new();
    if !mate.limits.is_empty() {
        assumed
            .push("bounds are interpreted from the first connector toward the second".to_owned());
    }
    if !restated.is_empty() {
        let names: Vec<&str> = restated.iter().map(String::as_str).collect();
        assumed.push(format!(
            "the parameter lists of the mate differ and the last one is read: {}",
            names.join(", ")
        ));
    }
    if !assumed.is_empty() {
        structure.mate_loss(
            notes,
            native,
            OnshapeLossCode::MateLimitsAssumed,
            format!("{}; ONSHAPE-011", assumed.join("; ")),
        )?;
    }
    Ok(unread)
}

/// Whether a nullable parameter row states no value.
fn is_null(row: &Value) -> bool {
    row.get("isNull").and_then(Value::as_bool) == Some(true)
}

/// Whether two rows of one parameter state the same quantity.
fn same_statement(a: &Value, b: &Value) -> bool {
    is_null(a) == is_null(b)
        && ["expression", "value", "units"]
            .into_iter()
            .all(|key| a.get(key) == b.get(key))
}

/// The expression that a parameter row states, where it is not blank.
fn stated_expression(row: &Value) -> Option<&Value> {
    row.get("expression")
        .filter(|text| text.as_str().is_some_and(|text| !text.trim().is_empty()))
}

/// Whether a stored number or expression without variables is zero.
fn states_zero(value: &Value) -> bool {
    use expression::Dimension::{Angle, Length, Scalar};
    value.as_f64() == Some(0.0)
        || value.as_str().is_some_and(|text| {
            [Length, Angle, Scalar].into_iter().any(|dimension| {
                expression::evaluate(text, dimension, &History::default())
                    .is_ok_and(|evaluated| evaluated.value == 0.0)
            })
        })
}

fn frame_axis(axis: u8) -> FrameAxis {
    match axis {
        0 => FrameAxis::X,
        1 => FrameAxis::Y,
        _ => FrameAxis::Z,
    }
}

/// Lowercase words of a parameter name, split at separators and camel-case
/// boundaries, with a plural `s` removed.
fn name_tokens(name: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut previous_lower = false;
    for character in name.chars() {
        let boundary = !character.is_alphanumeric() || (character.is_uppercase() && previous_lower);
        if boundary && !word.is_empty() {
            tokens.push(std::mem::take(&mut word));
        }
        if character.is_alphanumeric() {
            word.extend(character.to_lowercase());
        }
        previous_lower = character.is_lowercase();
    }
    if !word.is_empty() {
        tokens.push(word);
    }
    for token in &mut tokens {
        if token.len() > 3 && token.ends_with('s') {
            token.pop();
        }
    }
    tokens
}

/// An `enable` switch: the limit or offset family it names and the
/// qualifying words of its own name. The word `mate` qualifies nothing.
struct Switch {
    families: Vec<String>,
    qualifiers: Vec<String>,
}

impl Switch {
    /// The switch a parameter name states, if it names a limit or offset.
    fn new(name: &str) -> Option<Self> {
        let tokens = name_tokens(name);
        if !tokens.iter().any(|token| token.starts_with("enable")) {
            return None;
        }
        let (families, qualifiers): (Vec<_>, Vec<_>) = tokens
            .into_iter()
            .filter(|token| !token.starts_with("enable") && token != "mate")
            .partition(|token| is_family(token));
        (!families.is_empty()).then_some(Self {
            families,
            qualifiers,
        })
    }

    /// Whether the switch governs the limit or offset whose name has `tokens`:
    /// the same family, and qualifiers that the switch's name and the name
    /// share. A switch without qualifiers governs the whole family. A switch
    /// with more words than the name governs a name with qualifiers that all
    /// occur in the switch.
    fn governs(&self, tokens: &[String]) -> bool {
        if !self.families.iter().all(|family| tokens.contains(family)) {
            return false;
        }
        let own: Vec<&String> = tokens
            .iter()
            .filter(|token| !is_family(token.as_str()))
            .collect();
        self.qualifiers.iter().all(|token| own.contains(&token))
            || (!own.is_empty() && own.iter().all(|token| self.qualifiers.contains(token)))
    }
}

fn is_family(token: &str) -> bool {
    matches!(token, "limit" | "offset")
}

/// One stored bound of a mate limit.
struct LimitBound {
    parameter: parameter::Parameter,
    /// The number the row states or its expression without variables gives.
    /// It orders the two bounds only.
    number: Option<f64>,
}

/// The bound that the enabled quantity `row` named `name` states. Its
/// expression is kept also where the reader does not translate it.
fn limit_bound(row: &Value, name: &str, angle: bool, mate: &Mate) -> Result<LimitBound, Unbound> {
    let (dimension, other) = if angle {
        (expression::Dimension::Angle, expression::Dimension::Length)
    } else {
        (expression::Dimension::Length, expression::Dimension::Angle)
    };
    let mut stored = parameter::Row::new(row, dimension, 0, 0);
    stored.expression = stated_expression(row)
        .and_then(Value::as_str)
        .map(str::to_owned);
    let text = match &stored.expression {
        Some(text) => text.clone(),
        None => {
            let (value, units) = row
                .get("value")
                .and_then(Value::as_f64)
                .zip(row.get("units").and_then(Value::as_str))
                .filter(|(_, units)| expression::unit(units).is_some())
                .ok_or(Unbound::Blank)?;
            format!("{value} {units}")
        }
    };
    let foreign_unit = stored
        .units
        .as_deref()
        .and_then(expression::unit)
        .is_some_and(|(_, actual, _)| actual == other);
    if measures(&text, other) || (foreign_unit && !measures(&text, dimension)) {
        return Err(Unbound::OtherQuantity);
    }
    let number = stored.value.or_else(|| {
        expression::evaluate(&text, dimension, &History::default())
            .ok()
            .map(|evaluated| evaluated.value)
    });
    Ok(LimitBound {
        parameter: parameter::Parameter {
            id: parameter::mint(&format!("{}:{name}", mate.id)).map_err(|_| Unbound::Shapeless)?,
            owner: Some(
                cadmpeg_ir::design::ids::FeatureId::mint(mate.id.as_str())
                    .map_err(|_| Unbound::Shapeless)?,
            ),
            name: name.to_owned(),
            dimension,
            value: stored.value,
            definition: expression::Definition {
                expression: text,
                dependencies: Vec::new(),
            },
            kind: parameter::Kind::Quantity("mate-limit"),
            row: stored,
        },
        number,
    })
}

fn limit_axis(name: &str) -> Option<(bool, u8, bool)> {
    Some(match name {
        "limitXMin" => (false, 0, true),
        "limitXMax" => (false, 0, false),
        "limitYMin" => (false, 1, true),
        "limitYMax" => (false, 1, false),
        "limitZMin" => (false, 2, true),
        "limitZMax" => (false, 2, false),
        "limitAxialXMin" => (true, 0, true),
        "limitAxialXMax" => (true, 0, false),
        "limitAxialYMin" => (true, 1, true),
        "limitAxialYMax" => (true, 1, false),
        "limitAxialZMin" => (true, 2, true),
        "limitAxialZMax" => (true, 2, false),
        _ => return None,
    })
}

fn visible_limit(motion: &JointMotion, angle: bool, axis: u8) -> bool {
    match motion {
        JointMotion::Revolute { .. } => angle && axis == 2,
        JointMotion::Slider { .. } => !angle && axis == 2,
        JointMotion::Cylindrical { .. } => axis == 2,
        JointMotion::Planar { .. } => (angle && axis == 2) || (!angle && axis < 2),
        JointMotion::PinSlot { .. } => (angle && axis == 2) || (!angle && axis == 0),
        _ => false,
    }
}
