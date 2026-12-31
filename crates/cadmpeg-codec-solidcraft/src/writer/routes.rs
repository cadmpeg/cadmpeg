// SPDX-License-Identifier: Apache-2.0
//! Cable routes.

use cadmpeg_core::json;
use cadmpeg_ir::design::route::{CableRoute, CableSection, InstalledCable, RouteAnchor};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use serde_json::Value;

use super::records::{restore, Left, Record, Written};

fn point(point: FinitePoint3) -> Value {
    let point = point.get();
    json!([point.x, point.y, point.z])
}

fn unit(direction: UnitVector3) -> Value {
    let direction = Vector3::from(direction);
    json!([direction.x, direction.y, direction.z])
}

fn anchor(written: &Written<'_>, anchor: &RouteAnchor) -> Record {
    let mut record = json!({
        "occurrence": written.path(&anchor.path)?, "component": written.component(&anchor.path)?,
        "point": point(anchor.point), "round": anchor.rounded, "slides": anchor.sliding,
    });
    if let Some(radius) = anchor.bend_radius {
        record["radius"] = json!(radius.get());
    }
    if let Some(direction) = anchor.direction {
        record["direction"] = unit(direction);
    }
    if let Some(normal) = anchor.face_normal {
        record["normal"] = unit(normal);
    }
    let mut left = Vec::new();
    // A source names a component of the design that was read.
    let holds = |name: &str| name != "sources";
    restore(&anchor.native_options, &mut record, holds, &mut left);
    Ok((record, left))
}

fn installed(cable: &InstalledCable) -> Value {
    let points = |points: &[FinitePoint3]| points.iter().copied().map(point).collect::<Vec<_>>();
    let spans: Vec<Value> = cable
        .spans
        .iter()
        .map(|span| json!({"length_mm": span.length.get(), "points": points(&span.points)}))
        .collect();
    let mut record = json!({"spans": spans, "anchors": points(&cable.anchors)});
    if !cable.directions.is_empty() {
        let directions = cable.directions.iter();
        record["directions"] = directions
            .map(|direction| direction.map_or(Value::Null, unit))
            .collect();
    }
    record
}

fn route(written: &Written<'_>, route: &CableRoute, id: usize) -> Record {
    written.of_root(&route.scope)?;
    let mut left = Vec::new();
    let mut anchors = Vec::new();
    for stated in &route.anchors {
        let (record, unwritten) = anchor(written, stated)?;
        anchors.push(record);
        left.extend(unwritten);
    }
    let name = route.name.as_ref().map(|name| name.as_str().to_owned());
    let mut record = json!({
        "id": id, "name": name.unwrap_or_else(|| format!("Route{id}")), "anchors": anchors,
    });
    match &route.section {
        Some(CableSection::Round { diameter }) => record["od"] = json!(diameter.get()),
        Some(CableSection::Ribbon { width, thickness }) => {
            record["section"] =
                json!({"kind": "ribbon", "width": width.get(), "thickness": thickness.get()});
        }
        None => {}
    }
    if !route.span_lengths.is_empty() {
        let lengths = route.span_lengths.iter().map(|length| length.get());
        record["lengths"] = lengths.collect();
    }
    if let Some(cable) = &route.installed {
        record["accepted"] = installed(cable);
    }
    let options = route.native_options.iter().chain(&route.source_settings);
    restore(options, &mut record, |_| true, &mut left);
    Ok((record, left))
}

pub(super) fn write(written: &Written<'_>, document: &mut Value, left: &mut Left) {
    let routes = written.ir.design.cable_routes.iter().zip(1_usize..);
    let records: Vec<Value> = routes
        .filter_map(|(stated, id)| left.keep(stated.id.as_str(), route(written, stated, id)))
        .collect();
    if !records.is_empty() {
        document["cable_routes"] = json!(records);
    }
}
