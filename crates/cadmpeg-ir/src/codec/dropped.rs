// SPDX-License-Identifier: Apache-2.0
//! The decode wrapper's names for the records each give-up drops (§3.3).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;

use super::DecodeResult;
use crate::unknown::part::{charged, name_released, needs, Cause, GivenUpRecord};

struct Charge {
    at: usize,
    named: String,
    dropped: BTreeSet<String>,
    marked: BTreeSet<String>,
    stated: Vec<String>,
    changed: bool,
}

impl DecodeResult {
    /// Names in each give-up loss every record dropped with its
    /// give-up, once for the whole report (§3.3): each record a decoder
    /// dropped only because it needs a given-up record, as its
    /// `record.dropped-with` note states, and each record of the document
    /// that needs a given-up record, which the wrapper drops or marks as the
    /// CADIR reader does. A record reached from two give-ups is named by the
    /// first in the report. A record with a give-up loss of its own keeps
    /// it. A `record.dropped-with` note whose needed record no give-up
    /// reaches becomes a `record.undecoded` of its own record. The notes
    /// leave the report.
    ///
    /// # Errors
    ///
    /// A resource refusal for the release or for the restated loss text.
    pub(super) fn name_dropped_records(
        &mut self,
        ctx: &DecodeContext<'_>,
    ) -> Result<(), CodecError> {
        let mut edges = Vec::new();
        self.report.losses.retain(|loss| {
            let edge = needs(loss);
            if let Some((record, needs)) = edge {
                edges.push((record.as_str().to_owned(), needs.as_str().to_owned()));
            }
            edge.is_none()
        });
        let mut charges = self
            .report
            .losses
            .iter()
            .enumerate()
            .filter_map(|(at, loss)| {
                let (named, dropped) = charged(loss)?;
                Some(Charge {
                    at,
                    named: named.as_str().to_owned(),
                    dropped: dropped.iter().cloned().collect(),
                    marked: BTreeSet::new(),
                    stated: Vec::new(),
                    changed: false,
                })
            })
            .collect::<Vec<_>>();
        if charges.is_empty() && edges.is_empty() {
            return Ok(());
        }
        let mut needed_by = BTreeMap::<String, Vec<String>>::new();
        for (record, needs) in &edges {
            needed_by
                .entry(needs.clone())
                .or_default()
                .push(record.clone());
        }
        let mut owner = BTreeMap::<String, usize>::new();
        for (index, charge) in charges.iter().enumerate() {
            for id in std::iter::once(&charge.named).chain(&charge.dropped) {
                owner.entry(id.clone()).or_insert(index);
            }
        }
        for index in 0..charges.len() {
            reach(&mut charges, index, &needed_by, &mut owner);
        }
        let dependents = edges
            .iter()
            .map(|(record, _)| record.as_str())
            .collect::<BTreeSet<_>>();
        for pass in [false, true] {
            for (record, needs) in &edges {
                if owner.contains_key(record)
                    || (!pass && dependents.contains(needs.as_str()) && !owner.contains_key(needs))
                {
                    continue;
                }
                let id = crate::ids::Identity::new(record.as_str())?;
                self.report.losses.push(
                    GivenUpRecord::new(
                        id,
                        Cause::Undecoded,
                        format_args!("it needs {needs}, which no give-up of the decode names"),
                    )
                    .loss(),
                );
                owner.insert(record.clone(), charges.len());
                charges.push(Charge {
                    at: self.report.losses.len() - 1,
                    named: record.clone(),
                    dropped: BTreeSet::new(),
                    marked: BTreeSet::new(),
                    stated: Vec::new(),
                    changed: false,
                });
                let index = charges.len() - 1;
                reach(&mut charges, index, &needed_by, &mut owner);
            }
        }
        let mut ids = Vec::new();
        let mut listed = BTreeSet::new();
        for charge in &charges {
            for id in std::iter::once(&charge.named).chain(&charge.dropped) {
                if listed.insert(id.clone()) {
                    ids.push(crate::give_up::GivenUp::unnamed(id.clone()));
                }
            }
        }
        let before = cfg!(debug_assertions).then(|| record_ids(&self.ir));
        let mut releases = Vec::new();
        crate::give_up::release_lost(
            ctx,
            &mut self.ir,
            &ids,
            crate::give_up::References::default(),
            &mut releases,
        )?;
        let mut removed_annotations = Vec::new();
        for (id, released) in releases {
            removed_annotations.extend(released.dropped.iter().cloned());
            let Some(&index) = owner.get(&id) else {
                continue;
            };
            let stated = released.stated();
            let charge = &mut charges[index];
            for record in released.dropped {
                if !owner.contains_key(&record) {
                    owner.insert(record.clone(), index);
                    charge.dropped.insert(record);
                    charge.changed = true;
                }
            }
            charge.changed |= !released.marked.is_empty() || !stated.is_empty();
            charge.marked.extend(released.marked);
            charge.stated.extend(stated);
        }
        if !removed_annotations.is_empty() {
            let mut dropped = std::collections::HashSet::with_hasher(
                crate::identity_hash::FastBuildHasher::default(),
            );
            dropped.extend(removed_annotations.iter().map(String::as_str));
            self.source_fidelity
                .annotations
                .remove_records_batch(&dropped);
        }
        if let Some(before) = before {
            let after = record_ids(&self.ir);
            let unlisted = before
                .difference(&after)
                .filter(|id| !owner.contains_key(*id))
                .collect::<Vec<_>>();
            debug_assert!(
                unlisted.is_empty(),
                "each record the release removes is on the dropped list of a give-up: \
                 {unlisted:?}"
            );
        }
        for charge in charges.into_iter().filter(|charge| charge.changed) {
            let loss = &mut self.report.losses[charge.at];
            name_released(loss, charge.dropped, charge.marked, charge.stated);
            ctx.retain_bytes(u64_from_index(loss.message.len()), "given-up record loss")?;
        }
        Ok(())
    }
}

fn record_ids(ir: &crate::CadIr) -> BTreeSet<String> {
    ir.arenas()
        .record_ids()
        .into_values()
        .flat_map(|(_, ids)| ids)
        .map(str::to_owned)
        .collect()
}

fn reach(
    charges: &mut [Charge],
    index: usize,
    needed_by: &BTreeMap<String, Vec<String>>,
    owner: &mut BTreeMap<String, usize>,
) {
    let charge = &mut charges[index];
    let mut frontier = std::iter::once(charge.named.clone())
        .chain(charge.dropped.iter().cloned())
        .collect::<Vec<_>>();
    while let Some(id) = frontier.pop() {
        for record in needed_by.get(&id).into_iter().flatten() {
            if owner.contains_key(record) {
                continue;
            }
            owner.insert(record.clone(), index);
            charge.dropped.insert(record.clone());
            charge.changed = true;
            frontier.push(record.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ContentDigest, DecodeBody, DecodeResult, Decoded, Strictness};
    use crate::annotations::AnnotationBuilder;
    use crate::attributes::{AttributeTarget, SourceAttribute};
    use crate::hash::digest::Sha256Digest;
    use crate::ids::{AttributeId, Identity, PointId};
    use crate::math::Point3;
    use crate::report::decode::DecodeTransfer;
    use crate::scalar::FinitePoint3;
    use crate::topology::Point;
    use crate::unknown::part::{Cause, GivenUpRecord};
    use crate::{CadIr, Exactness, SourceFidelity};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

    #[test]
    fn name_dropped_records_prunes_annotations_of_released_records() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();

        let dropped_pt = PointId::mint("test:model:point#1").unwrap();
        let kept_pt = PointId::mint("test:model:point#2").unwrap();
        let dropped_attr = AttributeId::mint("test:model:attribute#1").unwrap();
        let pos = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap();

        let mut ir = CadIr::empty();
        ir.geometry
            .points
            .push(Point::new(dropped_pt.clone(), pos, None));
        ir.geometry
            .points
            .push(Point::new(kept_pt.clone(), pos, None));
        ir.model.attributes.push(SourceAttribute::new(
            dropped_attr.clone(),
            AttributeTarget::Point(dropped_pt.clone()).into(),
            "Property".into(),
        ));

        let mut builder = AnnotationBuilder::new();
        for id in [dropped_pt.as_str(), dropped_attr.as_str(), kept_pt.as_str()] {
            builder
                .annotate(id, "test:stream", 0_u64, "record", Exactness::Derived)
                .unwrap();
        }
        let mut body = DecodeBody::new(DecodeTransfer::at(DecodeDepth::Design, true));
        body.losses.push(
            GivenUpRecord::new(
                Identity::new(dropped_pt.as_str()).unwrap(),
                Cause::Unreadable,
                format_args!("synthetic give-up"),
            )
            .loss(),
        );
        let source_fidelity =
            SourceFidelity::with_annotations(builder.build(), Sha256Digest::digest(b"test"));

        let result = DecodeResult::from_decoded(
            &ctx,
            Decoded {
                ir,
                body,
                source_fidelity,
            },
            crate::format_id!("test"),
            &Strictness::default(),
            ContentDigest::Omit,
        )
        .unwrap();

        assert_eq!(result.ir().geometry.points.len(), 1);
        assert_eq!(result.ir().geometry.points[0].id, kept_pt);
        assert!(result.ir().model.attributes.is_empty());

        let annotations = &result.source_fidelity().annotations;
        assert!(!annotations.provenance.contains_key(dropped_pt.as_str()));
        assert!(!annotations.exactness().contains_key(dropped_pt.as_str()));
        assert!(!annotations.provenance.contains_key(dropped_attr.as_str()));
        assert!(!annotations.exactness().contains_key(dropped_attr.as_str()));
        assert!(annotations.provenance.contains_key(kept_pt.as_str()));
        assert!(annotations.exactness().contains_key(kept_pt.as_str()));
    }
}
