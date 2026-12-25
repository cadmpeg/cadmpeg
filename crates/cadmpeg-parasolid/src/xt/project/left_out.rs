// SPDX-License-Identifier: Apache-2.0
//! The topology records that projection leaves out of the document.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::unknown::part::{dropped_with, Cause};

use crate::xt::give_up::{PartStream, PendingParts};
use crate::xt::issue::XtLoss;
use crate::xt::node_kind::NodeKind;
use crate::xt::topology::{Graph, Node};

pub(super) struct LeftOut<'parts, 'stream> {
    parts: &'parts mut PendingParts,
    stream: &'stream PartStream,
    ids: BTreeMap<(NodeKind, u32), Identity>,
    /// The record that each dropped record needs.
    needs: BTreeMap<Identity, Identity>,
    /// The scope and kind texts that name a given-up FACE, LOOP, or EDGE by
    /// its document id, without a part.
    named: NamedRecords,
}

pub(super) struct NamedRecords {
    pub(super) scope: crate::xt::identity::XtIdScope,
    pub(super) kinds: [&'static str; 3],
}

impl<'parts, 'stream> LeftOut<'parts, 'stream> {
    pub(super) fn new(
        parts: &'parts mut PendingParts,
        stream: &'stream PartStream,
        graph: &Graph,
        named: NamedRecords,
    ) -> Self {
        let ids = parts
            .records_of(stream.index)
            .filter(|((kind, xmt), _)| graph.get(*kind, *xmt).is_none())
            .map(|(key, id)| (key, id.clone()))
            .collect();
        Self {
            parts,
            stream,
            ids,
            needs: BTreeMap::new(),
            named,
        }
    }

    pub(super) fn get(&self, kind: NodeKind, xmt: u32) -> Option<&Identity> {
        self.ids.get(&(kind, xmt))
    }

    pub(super) fn get_xmt(&self, xmt: u32) -> Option<&Identity> {
        self.ids
            .iter()
            .find_map(|((_, left_out), id)| (*left_out == xmt).then_some(id))
    }

    pub(super) fn give_up(
        &mut self,
        kind: NodeKind,
        node: &Node,
        why: XtLoss,
    ) -> Result<Identity, CodecError> {
        if let Some(id) = self.ids.get(&(kind, node.xmt())) {
            return Ok(id.clone());
        }
        let named = &self.named;
        let named_kind = match kind {
            NodeKind::Face => Some(named.kinds[0]),
            NodeKind::Loop => Some(named.kinds[1]),
            NodeKind::Edge => Some(named.kinds[2]),
            _ => None,
        }
        .map(|text| {
            named
                .scope
                .id_from_display_kind::<Identity>(text, node.xmt())
        });
        let id = match named_kind {
            Some(record) => {
                self.parts
                    .push_named_record(self.stream, node, record?, (Cause::Undecoded, why))
            }
            None => self
                .parts
                .push_record(self.stream, node, (Cause::Undecoded, why))?,
        };
        self.ids.insert((kind, node.xmt()), id.clone());
        Ok(id)
    }

    pub(super) fn drop_with(
        &mut self,
        (kind, xmt): (NodeKind, u32),
        record: impl Into<Identity>,
        needs: &Identity,
    ) {
        if self.ids.contains_key(&(kind, xmt)) {
            return;
        }
        let record = record.into();
        self.parts.charge(dropped_with(record.clone(), needs));
        self.needs.insert(record.clone(), needs.clone());
        self.ids.insert((kind, xmt), record);
    }

    /// Names `record`, which projection states partial because it loses the
    /// left-out record `key`, among the records that the charge of `key`
    /// marks.
    pub(super) fn mark(&mut self, key: (NodeKind, u32), record: impl Into<Identity>) {
        let Some(mut root) = self.ids.get(&key).cloned() else {
            return;
        };
        for _ in 0..=self.needs.len() {
            match self.needs.get(&root) {
                Some(needs) => root = needs.clone(),
                None => break,
            }
        }
        self.parts.mark(root, record.into());
    }

    pub(super) fn drop_with_or_give_up(
        &mut self,
        (kind, node): (NodeKind, &Node),
        record: impl Into<Identity>,
        needs: Option<(NodeKind, u32)>,
        why: impl FnOnce() -> XtLoss,
    ) -> Result<(), CodecError> {
        match needs.and_then(|(kind, xmt)| self.get(kind, xmt)).cloned() {
            Some(needs) => self.drop_with((kind, node.xmt()), record, &needs),
            None => {
                self.give_up(kind, node, why())?;
            }
        }
        Ok(())
    }

    pub(super) fn drop_built(
        &mut self,
        record: impl Into<Identity>,
        needs: Option<(NodeKind, u32)>,
    ) {
        if let Some(needs) = needs.and_then(|(kind, xmt)| self.get(kind, xmt)).cloned() {
            self.parts.charge(dropped_with(record, &needs));
        }
    }
}
