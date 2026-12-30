// SPDX-License-Identifier: Apache-2.0
//! The embedded images of a model stream by name (§3.11).

use std::collections::HashMap;

use cadmpeg_core::collections::{insert_first, FirstStated};

use super::tree::{latin1, RecordKind, SegmentId, SegmentTree, Span};
use super::walk::{Image, Record};

#[derive(Debug, Clone, Copy)]
pub(super) struct ParsedImage<'a> {
    pub(super) offset: usize,
    pub(super) image: Image<'a>,
    /// The reopened segment that holds the image, or `None` for an image in
    /// the segment tree.
    pub(super) reopened_id: Option<u32>,
}

impl PartialEq for ParsedImage<'_> {
    fn eq(&self, other: &Self) -> bool {
        let payload = |image: &Self| (image.image.compression, image.image.data, image.image.alpha);
        payload(self) == payload(other)
    }
}

/// The first image of each name, in one segment and in the whole stream.
#[derive(Default)]
pub(super) struct ImageTable<'a> {
    stream: HashMap<String, FirstStated<ParsedImage<'a>>>,
    segments: HashMap<SegmentId, HashMap<String, FirstStated<ParsedImage<'a>>>>,
}

impl<'a> ImageTable<'a> {
    pub(super) fn insert(&mut self, tree: &SegmentTree<'a>, segment: SegmentId, span: Span) {
        if let Some((name, image)) = parse_image(tree, span, None) {
            let segment = self.segments.entry(segment).or_default();
            insert_first(segment, name.clone(), image);
            insert_first(&mut self.stream, name, image);
        }
    }

    pub(super) fn insert_reopened(&mut self, tree: &SegmentTree<'a>) {
        for object in tree.reopened.values() {
            for record in &object.records {
                if let RecordKind::Image(span) = record.kind {
                    if let Some((name, image)) = parse_image(tree, span, Some(object.id)) {
                        insert_first(&mut self.stream, name, image);
                    }
                }
            }
        }
    }

    pub(super) fn in_segment(
        &self,
        segment: SegmentId,
        name: &str,
    ) -> Option<&FirstStated<ParsedImage<'a>>> {
        self.segments.get(&segment)?.get(name)
    }

    pub(super) fn in_stream(&self, name: &str) -> Option<&FirstStated<ParsedImage<'a>>> {
        self.stream.get(name)
    }
}

fn parse_image<'a>(
    tree: &SegmentTree<'a>,
    span: Span,
    reopened_id: Option<u32>,
) -> Option<(String, ParsedImage<'a>)> {
    let Some(Record::Image(image)) = tree.parse_record(span) else {
        return None;
    };
    let parsed = ParsedImage {
        offset: span.start,
        image,
        reopened_id,
    };
    Some((latin1(image.name), parsed))
}
