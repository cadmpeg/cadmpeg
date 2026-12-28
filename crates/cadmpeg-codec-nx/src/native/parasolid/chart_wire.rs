// SPDX-License-Identifier: Apache-2.0
//! Original chart fields derived from the checked physical source record.

use super::ParasolidChartRecord;
use cadmpeg_ir::math::Point3;
use cadmpeg_parasolid::xt::carrier::intersection::chart_samples::{
    ChartPreamble, SourceChartData, MISSING_PARAMETER,
};
use cadmpeg_parasolid::xt::carrier::intersection::{ChartFraming, ChartPointLayout, SupportUvLane};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub(super) struct ChartWire {
    id: String,
    stream_ordinal: u32,
    xmt: cadmpeg_parasolid::xmt::NonNullXmt,
    count: u32,
    base_parameter: f64,
    base_scale: f64,
    chart_count: u32,
    chordal_error: f64,
    angular_error: f64,
    parameter_errors: [f64; 2],
    points: Vec<[f64; 3]>,
    native_parameters: Option<Vec<f64>>,
    ext_support_uv: [Option<Vec<[f64; 2]>>; 2],
    point_layout: ChartPointLayout,
    framing: ChartFraming,
    inflated_offset: u64,
}

struct ChartColumn<'a, F> {
    source: &'a SourceChartData,
    missing: &'static str,
    get: F,
}

impl<T: Serialize, F: Fn(&SourceChartData, usize) -> Option<T>> Serialize for ChartColumn<'_, F> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let count = usize::try_from(self.source.count()).map_err(serde::ser::Error::custom)?;
        let mut column = serializer.serialize_seq(Some(count))?;
        for index in 0..count {
            let value = (self.get)(self.source, index)
                .ok_or_else(|| serde::ser::Error::custom(self.missing))?;
            column.serialize_element(&value)?;
        }
        column.end()
    }
}

impl Serialize for ParasolidChartRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let support_uv = self
            .data
            .support_uv_ref()
            .map(|lane| lane.map(SupportUvLane::as_slice));
        let points = ChartColumn {
            source: &self.data,
            missing: "chart point missing from counted source",
            get: |source: &SourceChartData, index| {
                source
                    .point_at(index)
                    .map(|point| [point.x, point.y, point.z])
            },
        };
        let native_parameters =
            (self.data.point_layout() == ChartPointLayout::Ext11).then_some(ChartColumn {
                source: &self.data,
                missing: "chart parameter missing from counted source",
                get: SourceChartData::native_parameter_at,
            });
        let mut wire = serializer.serialize_struct("ChartWire", 16)?;
        wire.serialize_field("id", &self.id)?;
        wire.serialize_field("stream_ordinal", &self.stream_ordinal)?;
        wire.serialize_field("xmt", &self.xmt)?;
        wire.serialize_field("count", &self.data.count())?;
        wire.serialize_field("base_parameter", &self.preamble.base_parameter())?;
        wire.serialize_field("base_scale", &self.preamble.base_scale())?;
        wire.serialize_field("chart_count", &self.data.count())?;
        wire.serialize_field(
            "chordal_error",
            &self
                .preamble
                .chordal_error()
                .map_or(MISSING_PARAMETER, cadmpeg_ir::scalar::NonNegativeReal::get),
        )?;
        wire.serialize_field("angular_error", &self.preamble.angular_error())?;
        wire.serialize_field("parameter_errors", &[MISSING_PARAMETER, MISSING_PARAMETER])?;
        wire.serialize_field("points", &points)?;
        wire.serialize_field("native_parameters", &native_parameters)?;
        wire.serialize_field("ext_support_uv", &support_uv)?;
        wire.serialize_field("point_layout", &self.data.point_layout())?;
        wire.serialize_field("framing", &self.framing)?;
        wire.serialize_field("inflated_offset", &self.inflated_offset)?;
        wire.end()
    }
}
impl TryFrom<ChartWire> for ParasolidChartRecord {
    type Error = &'static str;
    fn try_from(wire: ChartWire) -> Result<Self, Self::Error> {
        if wire.parameter_errors != [MISSING_PARAMETER, MISSING_PARAMETER] {
            return Err("parameter_errors: both slots must encode the missing-parameter value");
        }
        let points = wire
            .points
            .into_iter()
            .map(|[x, y, z]| Point3::new(x, y, z))
            .collect();
        let data = match (wire.point_layout, wire.native_parameters, wire.ext_support_uv) {
            (ChartPointLayout::Xyz3, None, [None, None]) => SourceChartData::xyz3(points)?,
            (ChartPointLayout::Ext11, Some(parameters), support_uv) => SourceChartData::ext11(points, parameters, support_uv)?,
            _ => return Err("point_layout/native_parameters/ext_support_uv: fields do not match the Hvec layout"),
        };
        if wire.count != data.count() {
            return Err("count: does not match points length");
        }
        if wire.chart_count != data.count() {
            return Err("chart_count: does not match points length");
        }
        Ok(Self {
            id: wire.id,
            stream_ordinal: wire.stream_ordinal,
            xmt: wire.xmt,
            preamble: ChartPreamble::new(
                wire.base_parameter,
                wire.base_scale,
                wire.chordal_error,
                wire.angular_error,
            )?,
            data,
            framing: wire.framing,
            inflated_offset: wire.inflated_offset,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::ParasolidChartRecord;
    use crate::test_support::test_wire::{assert_canonical_wire, assert_rejects_edit};

    #[test]
    fn chart_fields_keep_wire_order_and_reject_mismatched_layouts() {
        for (layout, parameters, uv) in [
            ("xyz3", "null", "[null,null]"),
            ("ext11", "[2.0,5.0]", "[[[0.0,1.0],[2.0,3.0]],null]"),
        ] {
            let json = format!(
                r#"{{"id":"chart","stream_ordinal":0,"xmt":2,"count":2,"base_parameter":2.0,"base_scale":1.0,"chart_count":2,"chordal_error":0.01,"angular_error":0.1,"parameter_errors":[-31415800000000.0,-31415800000000.0],"points":[[0.0,0.0,0.0],[1.0,0.0,0.0]],"native_parameters":{parameters},"ext_support_uv":{uv},"point_layout":"{layout}","framing":"direct","inflated_offset":10}}"#
            );
            for identity in [0, 1] {
                assert_rejects_edit::<ParasolidChartRecord>(&json, "/xmt", identity, "xmt");
            }
            assert_canonical_wire::<ParasolidChartRecord>(&json);
            for (field, invalid) in [
                ("count", cadmpeg_core::json!(1)),
                ("chart_count", cadmpeg_core::json!(1)),
                ("parameter_errors", cadmpeg_core::json!([0.0, 0.0])),
                ("base_scale", cadmpeg_core::json!(0.0)),
                ("native_parameters", cadmpeg_core::json!([2.0])),
                ("ext_support_uv", cadmpeg_core::json!([[[0.0, 0.0]], null])),
            ] {
                assert_rejects_edit::<ParasolidChartRecord>(
                    &json,
                    &format!("/{field}"),
                    invalid,
                    field,
                );
            }
        }
    }
}
