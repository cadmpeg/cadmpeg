// SPDX-License-Identifier: Apache-2.0
//! Component placements and component patterns in the v11 design layer
//! (§6.7).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::assembly::{ComponentInstance, ComponentPattern, Place, PlaceSet};
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::scalar::FiniteReal;

use super::body::Source;

/// The occurrences that the scope places. A source whose record joins no
/// occurrence is an insert member of its own.
pub(super) fn place(source: &mut Source<'_>) -> Option<FeatureOperation> {
    if source.scope.kind_name() == "CutPaste" {
        let intent = source.scope.occurrence_transfer_intent.as_ref()?;
        let mut options = NativeOptions::new();
        let mode = match intent.mode {
            crate::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Copy => "copy",
            crate::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Reparent => "reparent",
        };
        options.insert(
            cadmpeg_ir::codec_name!("f3d:mode"),
            NativeOption::Text(Dimension::Literal(NonBlankString::new(mode)?)),
        );
        for (name, value) in [
            ("relation", intent.relation_record_index.map(u64::from)),
            ("occurrence", intent.occurrence_record_index.map(u64::from)),
            ("component", intent.component_record_index),
            (
                "source_owner",
                intent.source_owner_component_record_index.map(u64::from),
            ),
            (
                "target_owner",
                intent.target_owner_component_record_index.map(u64::from),
            ),
        ] {
            if let Some(value) = value.and_then(|value| i64::try_from(value).ok()) {
                let key =
                    cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name)?;
                options.insert(key, NativeOption::Integer(Dimension::Literal(value)));
            }
        }
        if let Some(transform) = intent.target_transform {
            let rows = transform
                .rows()
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|value| {
                            FiniteReal::new(value)
                                .map(|value| NativeOption::Real(Dimension::Literal(value)))
                        })
                        .collect::<Option<Vec<_>>>()
                        .map(NativeOption::List)
                })
                .collect::<Option<Vec<_>>>()?;
            options.insert(
                cadmpeg_ir::codec_name!("f3d:target_transform_cm"),
                NativeOption::List(rows),
            );
        }
        source
            .unread
            .push("the transferred occurrence and earlier placement");
        return Some(FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("f3d:CutPaste"),
            native_options: options,
            source_settings: NativeOptions::new(),
        });
    }
    let placed = source.scope.placed_occurrences.as_ref()?;
    let occurrences = placed
        .occurrences
        .iter()
        .filter(|occurrence| source.read.places_occurrence(occurrence))
        .cloned()
        .collect::<Vec<_>>();
    if occurrences.len() != placed.occurrences.len() {
        const COMPONENT: &str = "a placed component";
        if occurrences.is_empty() {
            source.unread.push(COMPONENT);
        } else {
            source.unstated(COMPONENT);
        }
    }
    let source_settings = NativeOptions::from([(
        cadmpeg_ir::codec_name!("f3d:item_kind"),
        NativeOption::Text(Dimension::Literal(NonBlankString::new(
            source.scope.kind_name(),
        )?)),
    )]);
    Some(match occurrences.as_slice() {
        [] => {
            let sources = placed.unjoined.len() + placed.occurrences.len();
            FeatureOperation::unresolved(if sources > 1 {
                OperationFamily::PlaceSet
            } else {
                OperationFamily::Place
            })
        }
        [occurrence] if placed.complete() => FeatureOperation::Place(Box::new(Place {
            occurrence: occurrence.clone(),
            placement: None,
            scale: None,
            base: None,
            constraints: Vec::new(),
            packaged: None,
            native_options: NativeOptions::new(),
            source_settings,
        })),
        _ => {
            let mut native_options = NativeOptions::new();
            if !placed.complete() {
                let records = placed
                    .unjoined
                    .iter()
                    .filter_map(|record| i64::try_from(*record).ok())
                    .map(|record| NativeOption::Integer(Dimension::Literal(record)))
                    .collect();
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:insert_members"),
                    NativeOption::List(records),
                );
            }
            FeatureOperation::PlaceSet(Box::new(PlaceSet {
                occurrences,
                native_options,
                source_settings,
            }))
        }
    })
}

/// A pattern whose seed and instances are component occurrences.
pub(super) fn pattern(
    layout: PatternLayout,
    index: impl Fn(u32) -> Option<InstanceIndex>,
    native_options: NativeOptions,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const SEED: &str = "the seed component";
    let placed = source.scope.placed_occurrences.as_ref();
    let seed = placed
        .and_then(|placed| placed.occurrences.first())
        .and_then(|seed| source.read.component(seed, source.component));
    let seeds = source.selection(seed.into_iter().collect(), SEED);
    let generated = placed.map_or(&[][..], |placed| placed.occurrences.get(1..).unwrap_or(&[]));
    let instances = (1..)
        .zip(generated)
        .filter(|(_, occurrence)| source.read.places_occurrence(occurrence))
        .filter_map(|(position, occurrence)| {
            Some(ComponentInstance {
                index: index(position)?,
                occurrences: vec![occurrence.clone()],
            })
        })
        .collect::<Vec<_>>();
    let stored = placed.map_or(0, |placed| placed.occurrences.len() + placed.unjoined.len());
    if instances.len() + 1 < stored.max(2) {
        source.unstated("an instance of the pattern");
    }
    FeatureOperation::ComponentPattern(Box::new(ComponentPattern {
        seeds,
        layout,
        instances,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

#[cfg(test)]
mod tests;
