// SPDX-License-Identifier: Apache-2.0
//! The listed features of a document (`docs/formats/solidedge.md` §4): their
//! kinds, their identities, and the function names of their part objects.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::layout::function_object;
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};

pub(crate) const PART_CLASS: &str = "CLSID_JMPart";
pub(crate) const GROUP_CLASS: &str = "CLSID_JMGroup";
pub(crate) const CONSTRUCTION_CLASS: &str = "CLSID_JMConstruction";
pub(crate) const PLANE_CLASS: &str = "ReferencePlaneObject";
pub(crate) const CSYS_CLASS: &str = "CLSID_JMCoordinateSystem";
pub(crate) const EXTRUDE_FUNCTION: &str = "JMExtrudedSurfaceAssocFunc";
pub(crate) const INTERSECTION_FUNCTION: &str = "JMIntersectionCurveAssocFunc";
pub(crate) const LOFT_SURFACE_FUNCTION: &str = "JMLoftedSurfaceAssocFunc";

/// The function of a cutout in a sheet-metal part, which the decoder reads as a
/// cutout by assumption (§6.1).
pub(crate) const SHEET_CUTOUT_FUNCTION: &str = "JMSheetMetalCutoutFunction";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) object: u32,
    pub(crate) kind: Kind,
    pub(crate) suppressed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    Function(Option<String>),
    Construction(Option<String>),
    Group,
    Folder(Option<Vec<u32>>),
    Other(String),
    Unreadable,
}

/// The position and kind of each listed object, for lookups by identifier.
pub(crate) struct ListedIndex<'a>(BTreeMap<u32, (usize, &'a Kind)>);

impl<'a> ListedIndex<'a> {
    pub(crate) fn from_listed(listed: &'a [Listed]) -> Self {
        let mut entries = BTreeMap::new();
        for (position, entry) in listed.iter().enumerate() {
            entries
                .entry(entry.object)
                .or_insert((position, &entry.kind));
        }
        Self(entries)
    }

    pub(crate) fn contains(&self, object: u32) -> bool {
        self.0.contains_key(&object)
    }

    pub(crate) fn kind(&self, object: u32) -> Option<&'a Kind> {
        self.0.get(&object).map(|&(_, kind)| kind)
    }

    /// Whether the list names `object` before it names `other`, or names
    /// `object` only.
    pub(crate) fn lists_before(&self, object: u32, other: u32) -> bool {
        self.0
            .get(&object)
            .is_some_and(|(at, _)| self.0.get(&other).is_none_or(|(other_at, _)| at < other_at))
    }
}

/// The counted `JM` or `SE` function names of `bytes`, each without its zero
/// byte and with the offset after it (§4.2).
pub(crate) fn counted_names(bytes: &[u8]) -> impl Iterator<Item = (&[u8], usize)> {
    bytes
        .windows(2)
        .enumerate()
        .filter(|(_, window)| matches!(*window, b"JM" | b"SE"))
        .filter_map(|(start, _)| {
            let (name, end) = crate::counted_span(bytes, start.checked_sub(4)?, 1)?;
            let (terminator, name) = name.split_last()?;
            (*terminator == 0 && name.iter().all(u8::is_ascii_alphanumeric)).then_some((name, end))
        })
}

/// The function name of a construction object and the offset after it,
/// including the zero byte: its only counted `JM` or `SE` name (§4.2).
pub(crate) fn construction_function(bytes: &[u8]) -> Option<(String, usize)> {
    let mut names = counted_names(bytes);
    let (name, end) = names.next()?;
    if names.next().is_some() {
        return None;
    }
    Some((String::from_utf8(name.to_vec()).ok()?, end))
}

const GROUP_CARRIER_SLOTS: [usize; 3] = [106, 107, 125];

pub(crate) fn group_carrier(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> Option<u32> {
    let mut candidates = carrier_candidates(cluster, types, group).into_iter();
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

pub(crate) fn carrier_candidates(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    group: &Object<'_>,
) -> BTreeSet<u32> {
    GROUP_CARRIER_SLOTS
        .iter()
        .filter_map(|&at| {
            let id = View::u32_le_at(group.bytes, at)?;
            let part = cluster.object_of_class(types, id, PART_CLASS)?;
            let (function, _) = function_span(&part)?;
            matches!(
                function.as_str(),
                "JMMirrorCopyFunction"
                    | "JMUserDefinedPatternFunction"
                    | "JMFastPatternFunction"
                    | "JMBodyPatternFunction"
                    | "JMSmartPatternFunction"
                    | "JMFastMirrorFunction"
                    | "JMGroupDummyFastPatternFunction"
            )
            .then_some(id)
        })
        .collect()
}

/// The function name of a `CLSID_JMPart` object (§4.2): a counted block at
/// offset 132, then a counted ASCII name ending with one zero byte.
pub(crate) fn function_name(object: &Object<'_>) -> Option<String> {
    function_span(object).map(|(name, _)| name)
}

/// The function name of a `CLSID_JMPart` object and the object offset after
/// its counted name, including the zero byte (§4.2).
pub(crate) fn function_span(object: &Object<'_>) -> Option<(String, usize)> {
    let bytes = object.bytes;
    let (_, count_at) = crate::counted_span(bytes, function_object::BLOCK_COUNT, 1)?;
    let (name, end) = crate::counted_span(bytes, count_at, 1)?;
    let (terminator, name) = name.split_last()?;
    if *terminator != 0 || !name.is_ascii() {
        return None;
    }
    Some((String::from_utf8(name.to_vec()).ok()?, end))
}

pub(crate) fn part_functions<'c, 'a>(
    cluster: &'c Cluster<'a>,
    types: &'c TypeTable,
    listed: &'c [Listed],
    wanted: impl Fn(&str) -> bool + 'c,
) -> impl Iterator<Item = (u32, &'c str, Object<'a>, usize)> + 'c {
    listed.iter().filter_map(move |entry| {
        let Kind::Function(Some(function)) = &entry.kind else {
            return None;
        };
        if !wanted(function) {
            return None;
        }
        let object = cluster.object_of_class(types, entry.object, PART_CLASS)?;
        let (_, end) = function_span(&object)?;
        Some((entry.object, function.as_str(), object, end))
    })
}

/// A read operation and whether it leaves members of the feature unstated.
pub(crate) type Projected = Result<(FeatureOperation, bool), (SolidEdgeLossCode, String)>;

/// Sets the operation that `build` reads for each listed part function that is
/// `wanted`, as [`apply`] does.
pub(crate) fn project_part_functions(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    wanted: impl Fn(&str) -> bool,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    mut build: impl FnMut(&Feature, &str, &Object<'_>, usize, &CadIr, &mut Vec<LossNote>) -> Projected,
) {
    let feature_indices = feature_indices(&ir.design.features);
    for (object_id, function, object, end) in part_functions(cluster, types, listed, wanted) {
        let Some(&index) = feature_indices.get(&feature_id(object_id)) else {
            continue;
        };
        let projected = build(
            &ir.design.features[index],
            function,
            &object,
            end,
            ir,
            losses,
        );
        apply(&mut ir.design.features[index], projected, losses);
    }
}

/// Sets the operation that `projected` reads. An operation that does not read
/// leaves the feature as it is, with its members unstated and the loss.
pub(crate) fn apply(feature: &mut Feature, projected: Projected, losses: &mut Vec<LossNote>) {
    let incomplete = match projected {
        Ok((operation, incomplete)) => {
            feature.definition.operation = operation;
            incomplete
        }
        Err((code, message)) => {
            losses.push(code.note(message));
            true
        }
    };
    if incomplete {
        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    }
}

pub(crate) fn native(name: &str, native_options: NativeOptions) -> Option<FeatureOperation> {
    Some(FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name)?,
        marker: None,
        geometry: None,
        native_options,
        source_settings: BTreeMap::new(),
    })
}

/// States a feature that does not read as the native operation `name`, with
/// its members unstated.
pub(crate) fn keep_native(feature: &mut Feature, name: &str, native_options: NativeOptions) {
    if let Some(operation) = native(name, native_options) {
        feature.definition.operation = operation;
    }
    feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
}

pub(crate) fn feature_id(object: u32) -> FeatureId {
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "feature"),
        object,
    )
}

pub(crate) fn sketch_id(profile: u32) -> SketchId {
    SketchId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch"),
        profile,
    )
}

pub(crate) fn feature_indices(features: &[Feature]) -> BTreeMap<FeatureId, usize> {
    features
        .iter()
        .enumerate()
        .map(|(index, feature)| (feature.id.clone(), index))
        .collect()
}

pub(crate) fn container_id() -> ContainerId {
    ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "container"),
        cadmpeg_ir::identity_key!("timeline"),
    ))
}

/// The position of the only feature that can change a body, when the timeline
/// is built to its end. A suppressed feature changes none, and a feature of
/// another ordered container belongs to the assembly.
pub(crate) fn sole_changing_feature(ir: &CadIr) -> Option<usize> {
    let timeline = container_id();
    let mut complete = false;
    let mut others = BTreeSet::new();
    for container in &ir.design.containers {
        let Container::Ordered {
            id,
            members,
            rollback,
            ..
        } = container
        else {
            continue;
        };
        if *id == timeline {
            complete = *rollback == Some(Rollback::End);
        } else {
            others.extend(members.iter().filter_map(|member| match member {
                Member::Feature(feature) => Some(feature),
                Member::Container(_) => None,
            }));
        }
    }
    if !complete {
        return None;
    }
    let mut changing = ir
        .design
        .features
        .iter()
        .enumerate()
        .filter(|(_, feature)| !others.contains(&feature.id) && !feature.is_stateless());
    match (changing.next(), changing.next()) {
        (Some((position, _)), None) => Some(position),
        _ => None,
    }
}

pub(crate) fn holds_assumed_class(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    read: impl Fn(&str) -> bool,
) -> bool {
    cluster.objects().any(|object| {
        types
            .assumed_class(object.form, object.flags)
            .is_some_and(&read)
    })
}

pub(crate) fn charge_legacy_operands(losses: &mut Vec<LossNote>) {
    let note = SolidEdgeLossCode::FeatureLegacyOperandsAssumed.note(
        "older class names use the corresponding profile, curve, axis, pattern, dimension, \
         hole-property, topology-proxy, construction and key-point-extent layouts, and the \
         current suppression bit",
    );
    if losses.iter().all(|loss| loss.code != note.code) {
        losses.push(note);
    }
}
