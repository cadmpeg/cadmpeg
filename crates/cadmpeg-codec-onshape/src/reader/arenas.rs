// SPDX-License-Identifier: Apache-2.0
//! The arenas of the earlier design model, copied from the records of a Part
//! Studio.
//!
//! Conversion reads them. Nothing in this reader does.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::document::{CadIr, Model};
use cadmpeg_ir::features::evaluation::{FeatureInputTopology, FeatureResultTopology};
use cadmpeg_ir::features::parameters::DesignParameter;
use cadmpeg_ir::features::Feature;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::sketches::{Sketch, SketchConstraint, SketchEntity, SketchId};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use super::expression::{Dimension, SourceText};
use super::history::History;
use super::operation::Operation;
use super::parameter::{Kind, Parameter};
use super::sketch::{Locus, LocusKind, Relation, SolvedEntity, SolvedRelation, SolvedSketch};
use super::topology::{point, InputState};
use super::{id, Mapping};

mod operation;

/// The pinned design-reference payload schema.
const REFERENCE_SCHEMA: &str = "dutchman.design-reference/2";

/// The wire payload of one captured neutral design. Fields stay in key order.
/// `ir` is the CADIR wire form, which leaves out the arenas of
/// `ArenaName::WIRE_OMITTED`; `omitted` states those arenas, feature history
/// among them, keyed by arena.
#[derive(Serialize)]
struct DesignReference<'a> {
    bodies: Vec<Value>,
    ir: &'a CadIr,
    name: &'a str,
    omitted: Value,
    schema: &'static str,
    step: &'a str,
}

/// The payload of the referenced studio `ir`, which makes `bodies`, each an
/// identity and a name. The name of a sole body without one is written into
/// the payload.
pub(super) fn design_reference(
    ir: &CadIr,
    bodies: &[(String, &str)],
    name: &str,
    step: &str,
) -> Option<String> {
    let named;
    let ir = match (bodies, ir.geometry.bodies.as_slice()) {
        ([(_, stated)], [body]) if body.name.as_ref().is_none_or(|name| name.trim().is_empty()) => {
            let mut ir = ir.clone();
            if let Some(body) = ir.geometry.bodies.first_mut() {
                body.name = Some((*stated).to_owned());
            }
            named = ir;
            &named
        }
        _ => ir,
    };
    serde_json::to_string(&DesignReference {
        bodies: bodies
            .iter()
            .map(|(id, name)| json!({"id": id, "name": name}))
            .collect(),
        ir,
        name,
        omitted: ir.model.omitted_arenas_value().ok()?,
        schema: REFERENCE_SCHEMA,
        step,
    })
    .ok()
}

/// What the feature arena holds of a feature.
pub(super) struct FeatureCopy<'a> {
    pub(super) native: &'a str,
    /// The stored feature type.
    pub(super) kind: &'a str,
    pub(super) ordinal: usize,
    pub(super) name: &'a str,
    pub(super) suppressed: Option<bool>,
    pub(super) dependencies: Vec<String>,
    pub(super) operation: Operation,
    pub(super) outputs: Vec<BodyId>,
    /// The bodies of the feature's result.
    pub(super) result: Option<Vec<String>>,
    /// The captured design of the referenced studio.
    pub(super) reference: Option<String>,
    /// The stored identity and name of a body the feature makes.
    pub(super) historical: Option<(String, String)>,
}

impl FeatureCopy<'_> {
    fn row(&self, definition: &Value) -> Value {
        let mut row = json!({"id": id("feature", self.native), "ordinal": self.ordinal,
            "name": self.name, "dependencies": [], "source_properties": {}, "source_content": [],
            "outputs": [], "definition": definition});
        if let Some(suppressed) = self.suppressed {
            row["suppressed"] = json!(suppressed);
        }
        row
    }

    fn feature(&self) -> Mapping<Feature> {
        let mut properties = operation::properties(&self.operation);
        if let Some(reference) = &self.reference {
            properties.insert("design_reference".into(), json!(reference));
        }
        if let Some((id, name)) = &self.historical {
            let bodies = json!([{"id": id, "name": name}]);
            properties.insert("historical_bodies".into(), json!(bodies.to_string()));
        }
        let mut row = self.row(&operation::row(&self.operation));
        row["dependencies"] = json!(self.dependencies);
        row["source_properties"] = Value::Object(properties);
        row["outputs"] = json!(self.outputs);
        parse(row)
    }

    /// The copy of the feature, kept native where the arena cannot state it.
    fn arena(&self) -> Mapping<Feature> {
        self.feature().or_else(|reason| {
            parse(self.row(&operation::native(&format!(
                "Onshape {}: {reason}",
                self.kind
            ))))
        })
    }

    fn result(&self) -> Mapping<Option<FeatureResultTopology>> {
        let Some(bodies) = &self.result else {
            return Ok(None);
        };
        let members: Vec<_> = bodies
            .iter()
            .map(|id| json!({"kind": "body", "id": id}))
            .collect();
        parse(
            json!({"id": id("result", self.native), "output_of": id("feature", self.native),
            "members": members}),
        )
        .map(Some)
    }
}

/// The record that `row` states.
fn parse<T: DeserializeOwned>(row: Value) -> Mapping<T> {
    json::from_value(row)
        .map_err(|e| format!("the resolved construction is not supported yet ({e})"))
}

/// Copies the records of a Part Studio to the arenas, which stay empty where
/// they cannot hold one of the records.
pub(super) fn fill(
    features: &[FeatureCopy<'_>],
    history: &History,
    sketches: &[SolvedSketch],
    model: &mut Model,
) {
    if copy(features, history, sketches, model).is_err() {
        model.features.clear();
        model.feature_result_topologies.clear();
        model.feature_input_topologies.clear();
        model.parameters.clear();
        model.sketches.clear();
        model.sketch_entities.clear();
        model.sketch_constraints.clear();
    }
}

fn copy(
    features: &[FeatureCopy<'_>],
    history: &History,
    sketches: &[SolvedSketch],
    model: &mut Model,
) -> Mapping<()> {
    for feature in features {
        model.features.push(feature.arena()?);
        model.feature_result_topologies.extend(feature.result()?);
    }
    for parameter in &history.parameters {
        model.parameters.push(parameter.arena()?);
    }
    for state in &history.states {
        model.feature_input_topologies.push(state.arena()?);
    }
    for sketch in sketches {
        for entity in sketch.all_entities() {
            model.sketch_entities.push(entity.arena(&sketch.id)?);
        }
        model.sketches.push(sketch.arena()?);
        for relation in &sketch.relations {
            model.sketch_constraints.extend(relation.arena(&sketch.id)?);
        }
    }
    Ok(())
}

impl InputState {
    fn arena(&self) -> Mapping<FeatureInputTopology> {
        let samples: Vec<_> = self
            .samples
            .iter()
            .map(|sample| {
                json!({"edge": sample.edge, "interior": point(sample.interior),
                    "start": point(sample.start), "end": point(sample.end),
                    "tangent": point(sample.tangent), "faces": sample.faces, "supports": []})
            })
            .collect();
        parse(
            json!({"id": self.id, "input_of": self.feature, "bodies": self.bodies,
            "faces": self.faces, "edges": self.edges, "vertices": [], "edge_geometry": samples,
            "face_owners": [], "face_geometry": [], "body_writers": [], "native_ref": self.record}),
        )
    }
}

impl Parameter {
    fn arena(&self) -> Mapping<DesignParameter> {
        let kind = match self.dimension {
            Dimension::Length => "length",
            Dimension::Angle => "angle",
            Dimension::Scalar => "real",
        };
        let mut properties = match &self.definition.text {
            SourceText::Rendered => json!({}),
            SourceText::Source(text) => json!({"source_expression": text}),
            SourceText::Untranslated => json!({"untranslated_expression": "true"}),
        };
        if matches!(self.kind, Kind::Variable { .. }) || self.value.is_none() {
            properties["quantity_kind"] = json!(kind);
        }
        match &self.kind {
            Kind::Variable { display_unit, .. } => {
                properties["retain_without_sketches"] = json!("true");
                if let Some(unit) = display_unit {
                    properties["display_unit"] = json!(unit);
                }
            }
            Kind::Quantity(role) => properties["source_kind"] = json!(role),
            Kind::SketchDimension => {}
        }
        let mut record = json!({"id": self.id, "ordinal": self.ordinal, "name": self.name,
            "expression": self.definition.expression,
            "dependencies": self.definition.dependencies, "properties": properties});
        if let Some(owner) = &self.owner {
            record["owner"] = json!(owner);
        }
        if let Some(value) = self.value {
            record["value"] = json!({"kind": kind, "value": value});
        }
        parse(record)
    }
}

impl SolvedEntity {
    fn arena(&self, sketch: &SketchId) -> Mapping<SketchEntity> {
        Ok(SketchEntity::new(
            self.id.clone(),
            sketch.clone(),
            parse(self.geometry.json())?,
        )
        .with_construction(self.construction)
        .with_endpoint_refs(self.endpoint_refs.clone()))
    }
}

fn locus(locus: &Locus) -> Value {
    let kind = match locus.kind {
        LocusKind::Entity => "entity",
        LocusKind::Start => "start",
        LocusKind::End => "end",
        LocusKind::Center => "center",
    };
    json!({"kind": kind, "value": locus.entity})
}

impl SolvedRelation {
    /// The arena holds no copy of a constraint the reader does not read.
    fn arena(&self, sketch: &SketchId) -> Mapping<Option<SketchConstraint>> {
        let pair =
            |kind: &str, first, second| json!({"kind": kind, "first": first, "second": second});
        let single = |kind: &str, of| json!({"kind": kind, "entity": of});
        let definition = match &self.relation {
            Relation::Fixed { of } => single("fixed", of),
            Relation::Horizontal { of } => single("horizontal", of),
            Relation::Vertical { of } => single("vertical", of),
            Relation::Parallel { first, second } => pair("parallel", first, second),
            Relation::Perpendicular { first, second } => pair("perpendicular", first, second),
            Relation::Tangent { first, second } => pair("tangent", first, second),
            Relation::Equal { first, second } => pair("equal", first, second),
            Relation::Concentric { first, second } => pair("concentric", first, second),
            Relation::Coincident { first, second } => {
                json!({"kind": "coincident_loci", "loci": [locus(first), locus(second)]})
            }
            Relation::OnOrigin { point, origin } => {
                json!({"kind": "point_coordinate_values", "point": locus(point), "values": origin})
            }
            Relation::Midpoint { point, carrier } => {
                json!({"kind": "midpoint", "point": locus(point), "entity": carrier})
            }
            Relation::Length { of, value } => {
                json!({"kind": "distance", "entities": [of], "parameter": value})
            }
            Relation::Distance {
                first,
                second,
                value,
            } => {
                json!({"kind": "distance_loci", "first": locus(first), "second": locus(second), "parameter": value})
            }
            Relation::Angle {
                first,
                second,
                value,
            } => {
                json!({"kind": "angle", "first": first, "second": second, "parameter": value})
            }
            Relation::Radius { of, value } => {
                json!({"kind": "radius", "entity": of, "parameter": value})
            }
            Relation::Diameter { of, value } => {
                json!({"kind": "diameter", "entity": of, "parameter": value})
            }
            Relation::Native => return Ok(None),
        };
        parse(json!({"id": self.id, "sketch": sketch, "definition": definition})).map(Some)
    }
}

impl SolvedSketch {
    fn arena(&self) -> Mapping<Sketch> {
        let mut sketch = json!({
            "id": self.id,
            "placement": {"kind": "resolved", "frame": self.frame.json()},
            "profiles": [],
        });
        if let Some(name) = &self.name {
            sketch["name"] = json!(name);
        }
        parse(sketch)
    }
}
