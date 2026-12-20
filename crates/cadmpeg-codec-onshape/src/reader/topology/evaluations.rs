// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_core::{decode::DecodeContext, json, CodecError};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::{ids::ProductDefinitionId, CadIr};
use serde_json::Value;

use super::{cross, optional_rows, point as xyz, rows, text, unit, vector, Inputs};
use crate::loss::OnshapeLossCode;
use crate::reader::id;

impl Inputs<'_> {
    pub(in crate::reader) fn evaluations(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        scope: &ProductDefinitionId,
    ) -> Result<(), CodecError> {
        let current: Vec<Value> = ir
            .design
            .scopes
            .iter()
            .filter(|s| s.definition == *scope)
            .flat_map(|s| &s.current)
            .filter_map(|state| json::to_value(&state.at).ok())
            .collect();
        let mut emitted: Vec<Value> = Vec::new();
        let mut partial = false;
        let mut previous = json!({"kind":"start","value":id("container", "Part Studio")});
        for (ordinal, feature) in self.features.iter().enumerate() {
            let Some(native) = feature.get("featureId").and_then(Value::as_str) else {
                continue;
            };
            let feature_id = id("feature", native);
            let Some(decoded) = ir
                .design
                .features
                .iter()
                .find(|f| f.id.as_str() == feature_id)
            else {
                continue;
            };
            let changes_state = !decoded.definition.operation.cannot_change_state()
                && !matches!(decoded.suppressed, Some(Dimension::Literal(true)));
            if self.indices.contains(&ordinal)
                && !current.contains(&previous)
                && !emitted.contains(&previous)
            {
                emitted.push(previous.clone());
                let result = self
                    .bundle
                    .json(&format!("{}/bodydetails/{ordinal}.json", self.prefix))
                    .map_err(|e| e.to_string())
                    .and_then(|response| {
                        crate::reader::microversion(response, "microversionId", self.mid)?;
                        records(response, scope, &mut self.sampling_report.borrow_mut())
                    });
                match result {
                    Ok((records, owners)) => {
                        if !partial
                            && records
                                .get("bodies")
                                .and_then(Value::as_array)
                                .is_some_and(|b| !b.is_empty())
                        {
                            partial = true;
                            self.sampling_report.borrow_mut().push_coded(
                                "Part Studio rollback states",
                                OnshapeLossCode::EvaluationBoundaryPartial,
                                "rollback evaluation groups each body in one general region and shell; face boundaries are not stated, and an edge on an open carrier without stated end vertices is left out",
                            );
                        }
                        let count = records.as_object().map_or(0, |arenas| {
                            arenas
                                .values()
                                .filter_map(Value::as_array)
                                .map(Vec::len)
                                .sum::<usize>()
                        });
                        ctx.charge_entities(
                            cadmpeg_core::decode::u64_from_index(count) + 1,
                            "Onshape rollback evaluation",
                        )?;
                        let evaluation = json!({
                            "id":id("evaluation", &format!("{}:{ordinal}", self.prefix)),
                            "scope":scope,"of":{"kind":"state","value":previous},
                            "status":"current","content":{"base":{"kind":"empty"},
                            "delta":{"records":records,"removed":[],"names":[],"owners":owners,
                            "members":{},"instance_bodies":[],"poses":[]}}
                        });
                        ir.design.evaluations.push(
                            json::from_value(evaluation)
                                .map_err(|e| CodecError::malformed(e.to_string()))?,
                        );
                    }
                    Err(reason) => self.sampling_report.borrow_mut().push_coded(
                        native,
                        OnshapeLossCode::EvaluationUnresolved,
                        reason,
                    ),
                }
            }
            if changes_state {
                previous = json!({"kind":"after","value":{"kind":"feature","value":feature_id}});
            }
        }
        Ok(())
    }
}

fn records(
    response: &Value,
    scope: &ProductDefinitionId,
    report: &mut crate::reader::Report,
) -> Result<(Value, Value), String> {
    let mut topology = cadmpeg_ir::document::Topology::default();
    let mut owners = serde_json::Map::new();
    for body in rows(response, "bodies")? {
        let native = text(body, "id")?;
        let body_id = id("body", native);
        let region = id("region", native);
        let shell = id("shell", native);
        owners.insert(body_id.clone(), json!(scope));
        add(&mut topology.bodies, json!({"id":body_id,"kind":"general"}))?;
        add(
            &mut topology.regions,
            json!({"id":region,"body":body_id,"shells":[shell]}),
        )?;
        let mut vertices = std::collections::BTreeSet::new();
        for vertex in optional_rows(body, "vertices")? {
            let native = text(vertex, "id")?;
            let position = vector(
                vertex
                    .get("point")
                    .ok_or("rollback vertex point is missing")?,
                1000.0,
            )?;
            add(
                &mut topology.points,
                json!({"id":id("point", native),"position":xyz(position)}),
            )?;
            add(
                &mut topology.vertices,
                json!({"id":id("vertex", native),"point":id("point", native)}),
            )?;
            vertices.insert(native);
        }
        let mut members = Vec::new();
        for edge in optional_rows(body, "edges")? {
            let edge_id = id("edge", text(edge, "id")?);
            let curve_id = id("curve", text(edge, "id")?);
            let curve = edge.get("curve").unwrap_or(&Value::Null);
            let geometry = retained_carrier(curve, false, report);
            let ends = match optional_rows(edge, "vertices")?
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .as_deref()
            {
                Some([start, end]) if vertices.contains(start) && vertices.contains(end) => {
                    json!({"start":id("vertex", start),"end":id("vertex", end)})
                }
                Some([closed]) if vertices.contains(closed) => {
                    json!({"start":id("vertex", closed),"end":id("vertex", closed)})
                }
                _ => Value::Null,
            };
            if ends.is_null()
                && geometry.pointer("/value/kind").and_then(Value::as_str) != Some("circle")
            {
                continue;
            }
            add(
                &mut topology.curves,
                json!({"id":curve_id,"geometry":geometry}),
            )?;
            let mut record = json!({"id":edge_id,"carrier":{"curve":curve_id}});
            if !ends.is_null() {
                record["ends"] = ends;
            }
            add(&mut topology.edges, record)?;
            members.push(json!({"kind":"wire_edge","id":edge_id}));
        }
        add(
            &mut topology.shells,
            json!({"id":shell,"region":region,"members":members,"unstated":"members"}),
        )?;
        for face in optional_rows(body, "faces")? {
            let face_id = id("face", text(face, "id")?);
            let surface_id = id("surface", text(face, "id")?);
            let surface = face.get("surface").unwrap_or(&Value::Null);
            add(
                &mut topology.surfaces,
                json!({"id":surface_id,"geometry":retained_carrier(surface, true, report)}),
            )?;
            add(
                &mut topology.faces,
                json!({"id":face_id,"shell":shell,"surface":surface_id,
                "sense":if face.get("orientation").and_then(Value::as_bool) == Some(false) {"reversed"} else {"forward"},
                "loops":{"kind":"partial_unspecified","loops":[]}}),
            )?;
        }
    }
    Ok((
        json::to_value(topology).map_err(|e| e.to_string())?,
        Value::Object(owners),
    ))
}

fn add<T: serde::de::DeserializeOwned>(arena: &mut Vec<T>, value: Value) -> Result<(), String> {
    arena.push(json::from_value(value).map_err(|e| e.to_string())?);
    Ok(())
}

fn carrier(row: &Value, surface: bool) -> Result<Value, String> {
    let point = |key| {
        vector(
            row.get(key).ok_or("rollback carrier point is missing")?,
            1000.0,
        )
    };
    let direction = |key| {
        unit(vector(
            row.get(key)
                .ok_or("rollback carrier direction is missing")?,
            1.0,
        )?)
    };
    let reference = |axis: [f64; 3]| {
        unit(cross(
            axis,
            if axis[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            },
        ))
    };
    let geometry = match (surface, text(row, "type")?) {
        (true, "PLANE") => {
            let normal = direction("normal")?;
            json!({"kind":"plane","origin":xyz(point("origin")?),"normal":xyz(normal),"u_axis":xyz(reference(normal)?)})
        }
        (true, "CYLINDER") => {
            let axis = direction("axis")?;
            json!({"kind":"cylinder","origin":xyz(point("origin")?),"axis":xyz(axis),"ref_direction":xyz(reference(axis)?),"radius":crate::reader::number(row,"radius")?*1000.0})
        }
        (false, "LINE") => {
            json!({"kind":"line","origin":xyz(point("origin")?),"direction":xyz(direction("direction")?)})
        }
        (false, "CIRCLE") => {
            let axis = if row.get("normal").is_some() {
                direction("normal")?
            } else {
                direction("direction")?
            };
            json!({"kind":"circle","center":xyz(point("origin")?),"axis":xyz(axis),"ref_direction":xyz(reference(axis)?),"radius":crate::reader::number(row,"radius")?*1000.0})
        }
        _ => return Err("rollback carrier type is not supported".into()),
    };
    Ok(json!({"kind":"solved","value":geometry}))
}

fn retained_carrier(row: &Value, surface: bool, report: &mut crate::reader::Report) -> Value {
    carrier(row, surface).unwrap_or_else(|reason| {
        report.push_coded(
            "rollback carrier",
            OnshapeLossCode::EvaluationUnresolved,
            reason,
        );
        json!({"kind":"solved","value":{"kind":"unknown"}})
    })
}
