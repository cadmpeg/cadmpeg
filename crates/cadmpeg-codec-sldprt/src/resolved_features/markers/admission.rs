//! Admission of feature-input lanes and their sketch-entity markers against
//! the native payload.

use std::collections::HashMap;

use super::{
    admit_sketch_input_entities, marker_line_sides, marker_local_id, marker_object_index,
    sketch_marker_at,
};
use crate::records::{
    FeatureInputLane, FeatureInputLaneWire, FeatureInputRelationInstance,
    FeatureInputRelationInstanceWire, SketchInputEntity, SketchInputEntityWire, SketchInputKind,
};

impl FeatureInputLaneWire {
    pub(crate) fn admit(self) -> Result<FeatureInputLane, cadmpeg_core::CodecError> {
        let relations = self
            .relation_instances
            .into_iter()
            .map(FeatureInputRelationInstanceWire::admit)
            .collect::<Result<Vec<_>, _>>()?;
        let entities = sketch_entities_from_wire(self.sketch_entities, &self.native_payload)
            .map_err(cadmpeg_core::CodecError::malformed)?;
        Ok(FeatureInputLane {
            id: self.id,
            configuration: self.configuration,
            native_payload: (self.native_payload),
            classes: self.classes,
            names: self.names,
            scalars: self.scalars,
            relation_bindings: self.relation_bindings,
            relation_instances: relations,
            body_selections: self.body_selections,
            edge_selections: self.edge_selections,
            surface_selections: self.surface_selections,
            generated_surface_identities: self.generated_surface_identities,
            references: self.references,
            sketch_entities: entities,
        })
    }
}

impl TryFrom<FeatureInputLaneWire> for FeatureInputLane {
    type Error = String;
    fn try_from(wire: FeatureInputLaneWire) -> Result<Self, Self::Error> {
        let sketch_entities =
            sketch_entities_from_wire(wire.sketch_entities, &wire.native_payload)?;
        let relation_instances = wire
            .relation_instances
            .into_iter()
            .map(FeatureInputRelationInstance::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            id: wire.id,
            configuration: wire.configuration,
            native_payload: (wire.native_payload),
            classes: wire.classes,
            names: wire.names,
            scalars: wire.scalars,
            relation_bindings: wire.relation_bindings,
            relation_instances,
            body_selections: wire.body_selections,
            edge_selections: wire.edge_selections,
            surface_selections: wire.surface_selections,
            generated_surface_identities: wire.generated_surface_identities,
            references: wire.references,
            sketch_entities,
        })
    }
}

fn sketch_entities_from_wire(
    wire: Vec<SketchInputEntityWire>,
    payload: &[u8],
) -> Result<Vec<SketchInputEntity>, String> {
    let Some(parent) = wire.first().map(|entity| entity.parent.as_str()) else {
        return Ok(Vec::new());
    };
    let listed = admit_sketch_input_entities(payload, parent)
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter_map(|entity| entity.listed_curve.map(|listed| (entity.offset(), listed)))
        .collect::<HashMap<_, _>>();
    wire.into_iter()
        .map(|entity| {
            let mut entity = SketchInputEntity::try_from_wire(entity, payload)?;
            entity.listed_curve = listed.get(&entity.offset()).copied();
            Ok(entity)
        })
        .collect()
}

impl SketchInputEntity {
    pub(crate) fn try_from_wire(
        wire: SketchInputEntityWire,
        payload: &[u8],
    ) -> Result<Self, String> {
        let mut entity = Self::try_new(
            wire.id,
            wire.parent,
            wire.ordinal,
            wire.offset,
            wire.kind,
            payload,
        )
        .map_err(str::to_string)?;
        if wire.object_index != entity.object_index {
            return Err(
                "SolidWorks feature-input object index does not match its native payload".into(),
            );
        }
        if wire.local_id != entity.local_id {
            return Err(
                "SolidWorks feature-input local object id does not match its native payload".into(),
            );
        }
        entity.feature_ref = wire.feature_ref;
        entity.state_value = wire.state_value;
        entity.coordinates_m = wire.coordinates_m;
        if wire.line_sides != entity.line_sides {
            return Err(
                "SolidWorks feature-input line side words do not match its native payload".into(),
            );
        }
        entity.links = wire.links;
        Ok(entity)
    }

    pub(crate) fn try_new(
        id: String,
        parent: String,
        ordinal: u32,
        offset: u64,
        kind: SketchInputKind,
        payload: &[u8],
    ) -> Result<Self, &'static str> {
        let position = usize::try_from(offset).map_err(|_| "sketch entity offset exceeds usize")?;
        if position >= payload.len() || !sketch_marker_at(payload, position) {
            return Err("sketch entity offset is not a marker in native_payload");
        }
        Ok(Self {
            id,
            parent,
            feature_ref: None,
            ordinal,
            offset,
            object_index: marker_object_index(payload, position),
            local_id: marker_local_id(payload, position),
            kind,
            listed_curve: None,
            state_value: None,
            coordinates_m: None,
            line_sides: marker_line_sides(payload, position),
            links: None,
        })
    }

    pub(crate) fn validate_against_payload(&self, payload: &[u8]) -> Result<(), &'static str> {
        let expected = Self::try_new(
            self.id.clone(),
            self.parent.clone(),
            self.ordinal,
            self.offset,
            self.kind,
            payload,
        )?;
        if self.object_index != expected.object_index {
            return Err("SolidWorks feature-input object index does not match its native payload");
        }
        if self.local_id != expected.local_id {
            return Err(
                "SolidWorks feature-input local object id does not match its native payload",
            );
        }
        if self.line_sides != expected.line_sides {
            return Err("SolidWorks feature-input line side words do not match its native payload");
        }
        Ok(())
    }
}
