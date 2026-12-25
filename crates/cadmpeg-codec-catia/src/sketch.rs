// SPDX-License-Identifier: Apache-2.0
//! Transfer of source-closed CATIA sketch relations.

pub(crate) mod constraints;
pub(crate) mod contours;
pub(crate) mod frame;
pub(crate) mod geometry;
pub(crate) mod outer_sheet;
pub(crate) mod record;

use std::collections::HashMap;

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;

use crate::decode::ModelingGraphScope;
use crate::design_feature::DesignFeatureTransfer;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::{CatiaDesignObject, CatiaNative};
use record::SketchRecord;

/// Read the placement, the curves, and the constraints of each admitted
/// sketch.
pub(crate) fn transfer<'a>(
    ctx: &DecodeContext<'_>,
    native: &'a CatiaNative,
    named: &NamedRecords<'a>,
    feature_transfer: &mut DesignFeatureTransfer,
    graph_scope: &ModelingGraphScope,
) -> Result<(), CodecError> {
    let records = SketchRecords {
        named,
        design_objects: unique_index(
            native
                .design_objects
                .iter()
                .map(|object| (object.id.as_str(), object)),
        ),
        graph_scope,
    };
    frame::transfer(&records, feature_transfer);
    geometry::transfer(ctx, &records, feature_transfer)?;
    constraints::transfer(ctx, &records, feature_transfer)
}

/// The records of the modeling graphs.
struct SketchRecords<'n, 'a> {
    named: &'n NamedRecords<'a>,
    /// `None` marks an identity that two or more objects carry.
    design_objects: HashMap<&'a str, Option<&'a CatiaDesignObject>>,
    graph_scope: &'n ModelingGraphScope,
}

impl<'n, 'a> SketchRecords<'n, 'a> {
    fn sketch(&self, sketch: &SketchRecord) -> Option<&'n NamedRecord<'a>> {
        let native_ref = sketch.native_ref.as_str();
        let record = self.named.of_object(native_ref).or_else(|| {
            let object = self.design_objects.get(native_ref).copied().flatten()?;
            self.named.of_object(object.owner_record.as_deref()?)
        })?;
        self.graph_scope
            .contains(&record.object.parent)
            .then_some(record)
    }

    fn compact_sketch(&self, sketch: &SketchRecord) -> Option<&'n NamedRecord<'a>> {
        sketch.compact.then(|| self.sketch(sketch)).flatten()
    }
}
