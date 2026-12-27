// SPDX-License-Identifier: Apache-2.0
//! Reads the nodes of a part's history: the role of each feature, what the
//! sketch passes read of it, and the sketches that bind to it.

use crate::classification::FeatureClass;
use crate::design_read::nodes::{Node, Plane, PlaneReference, Profile, Role};
use crate::history::classify::{HistoryMetadata, HistoryRoles, PrincipalPlanes};
use crate::history::project::pattern::{pattern_form, NativePatternClass};
use crate::history::project::{
    neutral_feature_id, referenced_sources, source_lookup_key, unique_source_bindings,
};
use crate::records::classify;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::resolved_features::component_paths::{adjacent_extrusion_profiles, sketch_block_hosts};
use crate::resolved_features::datums::{Datums, OffsetReference, Plane as DatumPlane};
use crate::resolved_features::reference_geometry::sketch_block_placement;
use crate::resolved_features::scalars::named_lanes;
use crate::resolved_features::scalars::NamedLane;
use crate::resolved_features::terminations::sweep_reference_paths;
use crate::sole::sole;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::units::OrthogonalPlaneFrame;
use std::collections::HashMap;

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
        let metadata = HistoryMetadata::new(&history.features);
        let lookup = Lookup {
            roles: HistoryRoles::new(&history.features),
            history,
            datums,
            lanes,
            named_lanes: std::cell::OnceCell::new(),
            natives,
            ids,
            principal_planes: PrincipalPlanes::new(&history.features),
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
                references,
                repeats: None,
            });
        }
    }
    Ok(nodes)
}

struct Lookup<'a> {
    roles: HistoryRoles<'a>,
    history: &'a FeatureHistory,
    datums: &'a Datums,
    lanes: &'a [FeatureInputLane],
    named_lanes: std::cell::OnceCell<Vec<NamedLane<'a>>>,
    natives: HashMap<String, &'a str>,
    ids: HashMap<String, FeatureId>,
    principal_planes: PrincipalPlanes<'a>,
}

impl Lookup<'_> {
    fn role(&self, feature: &Feature) -> Result<Role, CodecError> {
        if matches!(
            feature.input_class.as_deref(),
            Some("moBaseBody_c" | "moPlanarSurface_c")
        ) || self.roles.role(feature).is_some()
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
                    placement: sketch_block_placement(
                        feature,
                        self.history,
                        self.named_lanes.get_or_init(|| named_lanes(self.lanes)),
                    ),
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
            return Ok(Some(Plane::Offset {
                reference,
                distance: offset.distance,
                stored: object.and_then(DatumPlane::axes),
            }));
        }
        if let Some(plane) = self.principal_planes.of(feature) {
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
        match sole(
            feature
                .properties
                .get("DissectableChildren")
                .into_iter()
                .flat_map(|children| children.split(','))
                .map(str::trim)
                .filter(|source| !source.is_empty()),
        ) {
            Some(source) => self.record(source),
            _ => Profile::Unread,
        }
    }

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
