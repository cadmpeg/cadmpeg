// SPDX-License-Identifier: Apache-2.0
//! Point cloud references and per-point value counts.

use std::collections::BTreeSet;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

use super::{record_finding, record_missing};

pub(super) fn check_point_clouds(ir: &CadIr, findings: &mut Vec<Finding>) {
    let model = &ir.model;
    if model.point_clouds.is_empty() {
        return;
    }
    let index = ModelIndex::new_model_only(ir);
    for cloud in &model.point_clouds {
        let id = Some(cloud.id.as_str());
        let definition = &cloud.definition;
        let held = index.product_definitions(definition.as_str(), StandardIndex);
        match held.map(|held| &held.storage) {
            None => record_missing(
                findings,
                Check::ReferentialIntegrity,
                cloud.id.as_str(),
                definition.as_str(),
                cadmpeg_ir::rule!(
                    "point_clouds.references-missing-product-definition",
                    "references missing product definition `{definition}`"
                ),
            ),
            Some(Storage::External(_)) => record_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                id,
                cadmpeg_ir::rule!(
                    "point_clouds.held-external-product-definition",
                    "is held by external product definition `{definition}`"
                ),
            ),
            Some(_) => {}
        }
        let points = cloud.positions.len();
        if points == 0 {
            record_finding(
                findings,
                Check::PayloadIntegrity,
                Severity::Error,
                id,
                cadmpeg_ir::rule!(
                    "point_clouds.point-cloud-holds-no-point",
                    "a point cloud holds no point"
                ),
            );
        }
        for (what, count) in [
            ("normals", cloud.normals.len()),
            ("colors", cloud.colors.len()),
        ] {
            if count != 0 && count != points {
                record_finding(
                    findings,
                    Check::PayloadIntegrity,
                    Severity::Error,
                    id,
                    cadmpeg_ir::rule!("point_clouds.points", "{count} {what} for {points} points"),
                );
            }
        }
        let mut names = BTreeSet::new();
        for channel in &cloud.channels {
            if !names.insert(channel.name.as_str()) {
                record_finding(
                    findings,
                    Check::PayloadIntegrity,
                    Severity::Error,
                    id,
                    cadmpeg_ir::rule!(
                        "point_clouds.channel-occurs-twice",
                        "channel `{}` occurs twice",
                        channel.name
                    ),
                );
            }
            if channel.values.len() != points {
                record_finding(
                    findings,
                    Check::PayloadIntegrity,
                    Severity::Error,
                    id,
                    cadmpeg_ir::rule!(
                        "point_clouds.channel-holds-values-points",
                        "channel `{}` holds {} values for {points} points",
                        channel.name,
                        channel.values.len()
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
