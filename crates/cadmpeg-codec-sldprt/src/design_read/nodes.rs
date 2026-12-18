// SPDX-License-Identifier: Apache-2.0
//! The nodes of a part's history, with what the sketch passes read of them
//! and the sketches that they bind to them.

use std::collections::HashMap;

use crate::classification::PrincipalPlane;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchId, SpatialSketchId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, OrthogonalPlaneFrame};

use crate::classification::{classify, FeatureClass};
use crate::history::classify::{
    feature_tree_node_role, principal_plane_in_history, HistoryMetadata,
};
use crate::history::literals::parse_vector3;
use crate::history::project::{
    neutral_feature_id,
    pattern::{pattern_form, NativePatternClass},
    referenced_sources,
    sketch::sketch_block_placement,
    source_lookup_key, unique_source_bindings,
};
use crate::records::{Feature, FeatureHistory, FeatureInputLane, FeatureSource};
use crate::resolved_features::compact_reference_planes::PlaneBinding;
use crate::resolved_features::component_paths::{adjacent_extrusion_profiles, sketch_block_hosts};
use crate::resolved_features::datums::{Datums, OffsetReference};
use crate::resolved_features::terminations::sweep_reference_paths;

/// A history record that states a feature.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub(crate) id: FeatureId,
    pub(crate) name: Option<String>,
    pub(crate) suppressed: bool,
    /// The id of the record.
    pub(crate) native_ref: String,
    pub(crate) role: Role,
    /// The binding of the node's profile, where that binding makes the marker
    /// pairs of its sketch local sketch coordinates
    /// (`PlaneBinding::local_markers`).
    pub(crate) component: Option<PlaneBinding>,
    /// The features that the record's reference properties name.
    pub(crate) references: Vec<FeatureId>,
    /// The sketch feature that binds a sketch, which a sketch feature that
    /// binds none repeats.
    pub(crate) repeats: Option<FeatureId>,
}

/// What a node is to the sketch passes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Role {
    Sketch(Option<SketchId>),
    /// A sketch that repeats the profile of the sketch feature it names.
    Dissected(FeatureId),
    SpatialSketch(Option<SpatialSketchId>),
    Block(Option<SketchId>),
    Instance {
        /// The block definition's source, with its feature.
        block: Option<(u32, FeatureId)>,
        /// The profile feature that owns the instance.
        host: Option<FeatureId>,
        /// The stored insertion origin in model coordinates.
        origin: Option<FinitePoint3>,
        placement: Option<Transform>,
    },
    Plane(Plane),
    Extrude(Profile),
    Revolve(Profile),
    Sweep {
        profile: Profile,
        /// Whether the record states its path.
        path: bool,
    },
    LinearPattern,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Plane {
    Principal(PrincipalPlane),
    Placed {
        frame: OrthogonalPlaneFrame,
        /// Whether the decoder constructs the u axis of `frame`.
        constructed: bool,
    },
    Offset {
        reference: Option<PlaneReference>,
        distance: Length,
        /// The normal and the u axis that the plane stores.
        stored: Option<(Vector3, Vector3)>,
    },
}

/// What an offset plane is offset from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlaneReference {
    Feature(FeatureId),
    Support(OrthogonalPlaneFrame),
    Face,
}

/// The profile of a swept feature.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Profile {
    Unread,
    /// The record that the feature names.
    Record(String),
    /// The sketch of the profile stream that the feature encloses.
    Sketch(SketchId),
}

impl Node {
    /// The planar sketch that the sketch feature binds.
    pub(crate) fn sketch(&self) -> Option<&SketchId> {
        match &self.role {
            Role::Sketch(sketch) => sketch.as_ref(),
            _ => None,
        }
    }

    /// The planar sketch that the node owns, and whether the node is a block
    /// definition.
    pub(crate) fn owned_sketch(&self) -> Option<(&SketchId, bool)> {
        match &self.role {
            Role::Sketch(sketch) => Some((sketch.as_ref()?, false)),
            Role::Block(sketch) => Some((sketch.as_ref()?, true)),
            _ => None,
        }
    }

    pub(crate) fn spatial_sketch(&self) -> Option<&SpatialSketchId> {
        match &self.role {
            Role::SpatialSketch(sketch) => sketch.as_ref(),
            _ => None,
        }
    }

    /// Whether the node is a sketch feature that binds no sketch.
    pub(crate) fn is_unbound_sketch(&self) -> bool {
        self.role == Role::Sketch(None)
    }
}

/// The nodes of `histories`, which the lanes enriched, with the `datums` that
/// they state.
pub(crate) fn read(
    histories: &[FeatureHistory],
    datums: &Datums,
    lanes: &[FeatureInputLane],
) -> Result<Vec<Node>, CodecError> {
    let adjacent = adjacent_extrusion_profiles(histories, lanes);
    let block_hosts = sketch_block_hosts(histories, lanes);
    let paths = sweep_reference_paths(histories, lanes);
    let mut nodes = Vec::new();
    for history in histories {
        let mut natives = HashMap::new();
        let mut ids = HashMap::new();
        for (source, binding) in unique_source_bindings(history)? {
            if let Some(binding) = binding {
                natives.insert(source_lookup_key(source), binding.native);
                ids.insert(source_lookup_key(source), binding.neutral);
            }
        }
        for feature in &history.features {
            ids.insert(feature.id.clone(), neutral_feature_id(&feature.id)?);
        }
        let by_source = history
            .features
            .iter()
            .filter_map(|feature| Some((feature.source_id?, feature)))
            .collect();
        let metadata = HistoryMetadata::new(&history.features);
        let lookup = Lookup {
            history,
            datums,
            lanes,
            natives,
            ids,
            by_source,
        };
        for feature in &history.features {
            if metadata.contains(feature) {
                continue;
            }
            let id = neutral_feature_id(&feature.id)?;
            let references = referenced_sources(&feature.properties)
                .filter_map(|reference| lookup.ids.get(reference))
                .filter(|named| **named != id)
                .cloned()
                .collect();
            let mut role = lookup.role(feature)?;
            match &mut role {
                Role::Extrude(profile) if *profile == Profile::Unread => {
                    if let Some(sketch) = adjacent.get(feature.id.as_str()) {
                        *profile = Profile::Record((*sketch).to_owned());
                    }
                }
                Role::Sweep { path, .. } => *path |= paths.contains_key(&feature.id),
                Role::Instance { host, .. } => {
                    *host = block_hosts
                        .get(feature.id.as_str())
                        .map(|id| neutral_feature_id(id))
                        .transpose()?;
                }
                _ => {}
            }
            nodes.push(Node {
                id,
                name: (!feature.name.is_empty()).then(|| feature.name.clone()),
                suppressed: feature.suppressed,
                native_ref: feature.id.clone(),
                role,
                component: None,
                references,
                repeats: None,
            });
        }
    }
    Ok(nodes)
}

/// The records of one history, by the keys that a record names another by.
struct Lookup<'a> {
    history: &'a FeatureHistory,
    datums: &'a Datums,
    lanes: &'a [FeatureInputLane],
    natives: HashMap<String, &'a str>,
    ids: HashMap<String, FeatureId>,
    by_source: HashMap<FeatureSource, &'a Feature>,
}

impl Lookup<'_> {
    fn role(&self, feature: &Feature) -> Result<Role, CodecError> {
        if matches!(
            feature.input_class.as_deref(),
            Some("moBaseBody_c" | "moPlanarSurface_c")
        ) || feature_tree_node_role(feature, &self.history.features).is_some()
        {
            return Ok(Role::Other);
        }
        let class = classify(feature);
        match class {
            Some(FeatureClass::CosmeticThread) => return Ok(Role::Other),
            Some(FeatureClass::Sketch) => {
                return Ok(
                    if feature.kind.eq_ignore_ascii_case("3DSketch")
                        || feature.input_class.as_deref() == Some("mo3DProfileFeature_c")
                    {
                        Role::SpatialSketch(None)
                    } else {
                        Role::Sketch(None)
                    },
                );
            }
            Some(FeatureClass::SketchBlockDefinition) => return Ok(Role::Block(None)),
            Some(FeatureClass::SketchBlockInstance) => {
                return Ok(Role::Instance {
                    block: feature
                        .properties
                        .get("BlockDefinition")
                        .and_then(|source| {
                            Some((source.parse().ok()?, self.ids.get(source)?.clone()))
                        }),
                    host: None,
                    origin: feature
                        .properties
                        .get("BlockOrigin")
                        .and_then(|value| crate::history::literals::parse_point3_mm(value)),
                    placement: sketch_block_placement(feature, self.history, self.lanes),
                });
            }
            _ => {}
        }
        if let Some(plane) = self.plane(feature, class)? {
            return Ok(Role::Plane(plane));
        }
        Ok(match class {
            Some(FeatureClass::Extrude) => Role::Extrude(self.extrude_profile(feature)),
            Some(FeatureClass::Revolve) => Role::Revolve(
                feature
                    .properties
                    .get("Profile")
                    .and_then(|source| self.natives.get(source))
                    .map_or(Profile::Unread, |record| {
                        Profile::Record((*record).to_owned())
                    }),
            ),
            Some(FeatureClass::Sweep) => Role::Sweep {
                profile: feature
                    .properties
                    .get("Profile")
                    .map_or(Profile::Unread, |source| self.record(source)),
                path: feature.properties.contains_key("Path"),
            },
            Some(FeatureClass::Pattern)
                if pattern_form(feature) == Some(NativePatternClass::Linear) =>
            {
                Role::LinearPattern
            }
            _ => Role::Other,
        })
    }

    fn plane(
        &self,
        feature: &Feature,
        class: Option<FeatureClass>,
    ) -> Result<Option<Plane>, CodecError> {
        let object = self.datums.planes.get(&feature.id);
        if let Some(offset) = self.datums.offsets.get(&feature.id) {
            let reference = match &offset.reference {
                Some(OffsetReference::Plane(plane)) => {
                    Some(PlaneReference::Feature(neutral_feature_id(plane)?))
                }
                Some(OffsetReference::Support((origin, normal, u_axis))) => {
                    OrthogonalPlaneFrame::new(*origin, *normal, *u_axis)
                        .map(PlaneReference::Support)
                }
                Some(OffsetReference::Face(_)) => Some(PlaneReference::Face),
                None => None,
            };
            let property = |name: &str| {
                feature
                    .properties
                    .get(name)
                    .and_then(|value| parse_vector3(value))
            };
            return Ok(Some(Plane::Offset {
                reference,
                distance: offset.distance,
                stored: object
                    .and_then(|object| object.frame)
                    .map(|(_, normal, u_axis)| (normal, u_axis))
                    .or_else(|| Some((property("Normal")?, property("UAxis")?))),
            }));
        }
        if let Some(plane) =
            principal_plane_in_history(feature, &self.by_source, &self.history.features)
        {
            return Ok(Some(Plane::Principal(plane)));
        }
        if class != Some(FeatureClass::ReferencePlane) {
            return Ok(None);
        }
        Ok(object.and_then(|object| {
            let (origin, normal, u_axis) = object.frame?;
            Some(Plane::Placed {
                frame: OrthogonalPlaneFrame::new(origin, normal, u_axis)?,
                constructed: object.constructed,
            })
        }))
    }

    fn extrude_profile(&self, feature: &Feature) -> Profile {
        if let Some(source) = feature.properties.get("Profile") {
            return self.record(source);
        }
        let mut children = feature
            .properties
            .get("DissectableChildren")
            .into_iter()
            .flat_map(|children| children.split(','))
            .map(str::trim)
            .filter(|source| !source.is_empty());
        match (children.next(), children.next()) {
            (Some(source), None) => self.record(source),
            _ => Profile::Unread,
        }
    }

    /// The profile that `source` names, by its record where it is a feature's.
    fn record(&self, source: &str) -> Profile {
        Profile::Record(
            self.natives
                .get(source)
                .copied()
                .unwrap_or(source)
                .to_owned(),
        )
    }
}
