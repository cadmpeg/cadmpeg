// SPDX-License-Identifier: Apache-2.0
//! Evaluated mate connector projection.

use super::{key, Structure};
use super::{split_rows, Rows};
use crate::archive::source_record;
use crate::error::Error;
use crate::loss::OnshapeLossCode;
use crate::reader::{id, optional_rows, rows, text, Mapping};
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::ops::shared::{Alignment, JointDrive, JointMotion};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::products::JointId;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::dropped_with;
use cadmpeg_ir::unknown::part::Cause;
use serde_json::Value;
use std::collections::BTreeMap;

/// One evaluated mate, as the assembly record stores it.
///
/// The design `Joint` is stated from this record. `drives` is the motors and
/// springs the record states; none are read today, so the vector is empty and
/// unclassified quantities stay a `MateLimitsUnresolved` loss.
#[derive(Debug, Clone)]
pub(in crate::reader) struct Mate {
    pub(in crate::reader) id: JointId,
    pub(in crate::reader) motion: JointMotion,
    pub(in crate::reader) alignment: Option<Alignment>,
    pub(in crate::reader) frames: [Transform; 2],
    pub(in crate::reader) native_paths: [Vec<String>; 2],
    pub(in crate::reader) listed: Vec<String>,
    pub(in crate::reader) suppressed: bool,
    pub(in crate::reader) nested: bool,
    pub(in crate::reader) unresolved_sense: bool,
    pub(in crate::reader) native_ref: Option<String>,
    pub(in crate::reader) drives: Vec<JointDrive>,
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
            Ok(mapped) => {
                if !structure.joint_ids.insert(mapped.mate.id.clone()) {
                    if kept.get(&mapped.mate.id) == Some(&feature) {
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
                kept.insert(mapped.mate.id.clone(), feature);
                let nested = mapped.mate.nested;
                let unresolved_sense = mapped.mate.unresolved_sense;
                structure.mates.push(mapped.mate);
                if nested {
                    structure.mate_loss(
                        &mut notes,
                        native,
                        OnshapeLossCode::MateFrameAssumed,
                        "nested matedCS is interpreted in the placed part coordinates; ONSHAPE-011",
                    )?;
                }
                if unresolved_sense {
                    structure.mate_loss(
                        &mut notes,
                        native,
                        OnshapeLossCode::MateFrameUnresolved,
                        "solved connector world frames leave the axis sense unstated",
                    )?;
                }
                let parameters = quantities(structure, assembly, feature, &mut notes)?;
                if !parameters.is_empty() {
                    structure.mate_loss(&mut notes, native, OnshapeLossCode::MateLimitsUnresolved,
                        format!("enabled or unclassified mate parameters retain their native response; ids: {}", parameters.join(", ")))?;
                }
            }
            Err((code, reason)) => structure.mate_loss(&mut notes, native, code, reason)?,
        }
    }
    Ok(())
}

/// The mate types that map to a paired joint.
const PAIRED_MATE_TYPES: [&str; 6] = [
    "FASTENED",
    "REVOLUTE",
    "SLIDER",
    "CYLINDRICAL",
    "PLANAR",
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

struct MappedMate {
    mate: Mate,
}
struct Connector {
    frame: Transform,
    world: Option<Transform>,
    nested: bool,
    /// The native path from the root to the mated occurrence.
    steps: Vec<String>,
}
type MateResult = Result<MappedMate, (OnshapeLossCode, String)>;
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
    let unresolved_sense = alignment.is_none();
    Ok(MappedMate {
        mate: Mate {
            id: joint,
            motion,
            alignment,
            frames: [first.frame, second.frame],
            native_paths: [first.steps, second.steps],
            listed: path.to_vec(),
            suppressed,
            nested,
            unresolved_sense,
            native_ref: None,
            drives: Vec::new(),
        },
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

fn quantities(
    structure: &mut Structure<'_, '_>,
    assembly: &Value,
    feature: &Value,
    notes: &mut usize,
) -> Result<Vec<String>, Error> {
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
    let mut parameters = Vec::new();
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
            continue;
        };
        for parameter in rows {
            if !structure.admit_mate_work()? {
                return Ok(Vec::new());
            }
            let native = parameter
                .get("parameterId")
                .and_then(Value::as_str)
                .unwrap_or("unnamed parameter");
            parameters.push((
                native.to_owned(),
                parameter
                    .get("value")
                    .or_else(|| parameter.get("expression"))
                    .unwrap_or(&Value::Null),
            ));
        }
        if let Some(fields) = owner.as_object() {
            for (name, value) in fields {
                if !structure.admit_mate_work()? {
                    return Ok(Vec::new());
                }
                let lower = name.to_ascii_lowercase();
                if lower.contains("limit") || lower.contains("offset") {
                    parameters.push((name.clone(), value));
                }
            }
        }
    }
    let switches: Vec<Switch> = parameters
        .iter()
        .filter(|(_, value)| value.as_bool() == Some(false))
        .filter_map(|(name, _)| Switch::new(name))
        .collect();
    let mut ids = std::collections::BTreeSet::new();
    for (name, value) in parameters {
        if matches!(
            name.as_str(),
            "mateType"
                | "mateConnectorQueryList"
                | "mateConnectors"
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
        let lower = name.to_ascii_lowercase();
        if lower.contains("limit") || lower.contains("offset") {
            let tokens = name_tokens(&name);
            if switches.iter().any(|switch| switch.governs(&tokens)) {
                continue;
            }
            // A boolean enable switch states a mode. It is not a limit value.
            if value.is_boolean() && Switch::new(&name).is_some() {
                continue;
            }
            if value.as_bool() == Some(false) {
                continue;
            }
            let zero_offset = lower.contains("offset")
                && (value.as_f64() == Some(0.0)
                    || value.as_str().is_some_and(|expression| {
                        let mut tokens = expression.split_whitespace();
                        tokens
                            .next()
                            .is_some_and(|value| value.parse::<f64>() == Ok(0.0))
                            && tokens.next().is_some_and(|unit| {
                                matches!(unit, "m" | "mm" | "cm" | "in" | "deg" | "rad")
                            })
                            && tokens.next().is_none()
                    }));
            if zero_offset {
                continue;
            }
        }
        ids.insert(name);
    }
    Ok(ids.into_iter().collect())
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
/// qualifying words of its own name.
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
            .filter(|token| !token.starts_with("enable"))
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
