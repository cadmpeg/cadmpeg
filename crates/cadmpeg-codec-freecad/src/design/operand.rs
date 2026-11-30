// SPDX-License-Identifier: Apache-2.0
//! Operands that several operations store in one form: a profile link, a
//! section list, and the boolean a solid feature applies.

use std::collections::HashMap;

use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::sketches::SketchId;

use super::PropertyRecord;

/// The profile link, resolved to the sketch or feature it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadProfile {
    Sketch(SketchId),
    Feature(FeatureId),
    /// The link property, where the target is not a sketch or a feature.
    Native(String),
    Unresolved(String),
}

impl ReadProfile {
    /// The feature-arena copy.
    pub(super) fn planar(&self) -> PlanarProfileRef {
        match self {
            Self::Sketch(id) => PlanarProfileRef::Sketch(id.clone()),
            Self::Feature(id) => PlanarProfileRef::Feature(id.clone()),
            Self::Native(name) => PlanarProfileRef::Native(name.clone()),
            Self::Unresolved(owner) => PlanarProfileRef::Unresolved(owner.clone()),
        }
    }

    /// The feature-arena copy.
    pub(super) fn arena(&self) -> ProfileRef {
        ProfileRef::Planar(self.planar())
    }
}

/// The boolean a solid feature applies. An additive feature that starts its
/// body is `NewBody`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadBoolean {
    NewBody,
    Join,
    Cut,
    Intersect,
}

impl ReadBoolean {
    /// The feature-arena copy.
    pub(super) fn arena(self) -> BooleanOp {
        match self {
            Self::NewBody => BooleanOp::NewBody,
            Self::Join => BooleanOp::Join,
            Self::Cut => BooleanOp::Cut,
            Self::Intersect => BooleanOp::Intersect,
        }
    }

    /// Whether the feature removes material from the body it changes.
    pub(super) fn removes(self) -> bool {
        match self {
            Self::NewBody | Self::Join => false,
            Self::Cut | Self::Intersect => true,
        }
    }

    /// The boolean of a solid feature of class `kind`. `Part::` revolutions,
    /// lofts, and sweeps are not body members, so they are a new body. A
    /// groove or a subtractive feature is a cut, also where it starts the body.
    pub(super) fn of(kind: &str, starts_body: bool) -> Self {
        if matches!(kind, "Part::Revolution" | "Part::Loft" | "Part::Sweep") {
            Self::NewBody
        } else if kind.contains("Groove") || kind.contains("Subtractive") {
            Self::Cut
        } else {
            Self::additive(starts_body)
        }
    }

    /// The boolean of an additive feature.
    pub(super) fn additive(starts_body: bool) -> Self {
        if starts_body {
            Self::NewBody
        } else {
            Self::Join
        }
    }
}

/// Sketch ids, feature dependencies, and whether this object starts its body.
pub(super) struct Links<'a> {
    pub(super) sketch_ids: &'a HashMap<&'a str, SketchId>,
    pub(super) dependencies: &'a HashMap<(&'a str, &'a str), FeatureId>,
    pub(super) starts_body: bool,
}

impl Links<'_> {
    /// The profile link, read from the property. A link that names nothing is
    /// `Unresolved`: the property is present, and its target is not.
    pub(super) fn profile(&self, owner: &str, properties: &[&PropertyRecord]) -> ReadProfile {
        let Some((property, target)) = super::profile_target(properties) else {
            return ReadProfile::Unresolved(owner.to_owned());
        };
        if let Some(sketch) = self.sketch_ids.get(target) {
            ReadProfile::Sketch(sketch.clone())
        } else if let Some(feature) = self.dependencies.get(&(owner, target)) {
            ReadProfile::Feature(feature.clone())
        } else {
            ReadProfile::Native(property.id.clone())
        }
    }

    /// The `Profile` and `Sections` links, in property order then link order.
    pub(super) fn sections(&self, owner: &str, properties: &[&PropertyRecord]) -> Vec<ReadProfile> {
        let mut profiles = Vec::new();
        for property in super::property(properties, "Profile")
            .into_iter()
            .chain(super::property(properties, "Sections"))
        {
            for link in property.links().iter().flatten() {
                if link.document().is_some() {
                    profiles.push(ReadProfile::Native(property.id.clone()));
                    continue;
                }
                let Some(object) = link.object() else {
                    continue;
                };
                profiles.push(
                    match (
                        self.sketch_ids.get(object),
                        self.dependencies.get(&(owner, object)),
                    ) {
                        (Some(sketch), _) => ReadProfile::Sketch(sketch.clone()),
                        (None, Some(feature)) => ReadProfile::Feature(feature.clone()),
                        (None, None) => ReadProfile::Native(object.to_owned()),
                    },
                );
            }
        }
        profiles
    }
}

/// The value `FaceMakerMode` stores for the face-maker class `class`.
pub(super) fn face_maker_mode(class: &str) -> u32 {
    match class {
        "Part::FaceMakerSimple" => 0,
        "Part::FaceMakerCheese" => 1,
        "Part::FaceMakerExtrusion" => 2,
        "Part::FaceMakerBullseye" => 3,
        _ => 4,
    }
}

/// The face-maker class `FaceMakerClass` stores, where it is not blank.
pub(super) fn face_maker_class(class: Option<String>) -> Option<String> {
    class.filter(|class| !class.trim().is_empty())
}
