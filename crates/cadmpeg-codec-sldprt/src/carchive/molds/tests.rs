// SPDX-License-Identifier: Apache-2.0

use super::{molds, WalkedMold, DIRECTION, EDGE};
use crate::carchive::reader::{Trace, WalkedEntity};
use crate::test_support::carchive::read_with;

/// The objects of a mold feature as they are laid out in a stream.
#[derive(Default)]
struct Layout {
    bytes: Vec<u8>,
    trace: Vec<Trace>,
    /// The place, the end and the number of each component.
    components: Vec<(usize, usize, u32)>,
}

impl Layout {
    fn object(&mut self, class: &str) {
        self.trace.push(Trace {
            class: class.into(),
            at: self.bytes.len(),
            body: self.bytes.len() + 2,
        });
        self.bytes.extend([1, 0x80]);
    }

    fn component(&mut self, class: &str, number: u32) {
        let at = self.bytes.len();
        self.object(class);
        self.bytes.extend([9; 4]);
        self.components.push((at, self.bytes.len(), number));
    }

    fn edges(&mut self, numbers: &[u32]) {
        self.edges_apart(numbers, 0);
    }

    fn edges_apart(&mut self, numbers: &[u32], zeros: usize) {
        let count = u16::try_from(numbers.len()).unwrap();
        self.bytes.extend(count.to_le_bytes());
        for number in numbers {
            self.component(EDGE, *number);
            self.bytes.extend(vec![0; zeros]);
        }
    }

    fn direction(&mut self, number: u32) {
        self.object(DIRECTION);
        self.bytes.extend([1, 0, 0, 0, 1, 0]);
        self.object("moPlaneRef_w");
        self.component("moCompRefPlane_c", number);
    }

    fn read(mut self) -> Vec<(usize, Option<WalkedMold>)> {
        self.bytes.extend([0; 16]);
        read_with(&self.bytes, None, |reader| {
            reader.trace = self.trace;
            for (at, end, number) in self.components {
                reader.ends.insert(at, end);
                reader
                    .entities
                    .insert(at, Some(WalkedEntity::Datum(number)));
            }
            molds(reader)
        })
    }
}

fn named(numbers: &[u32]) -> Vec<Option<WalkedEntity>> {
    let named = numbers.iter();
    named
        .map(|number| Some(WalkedEntity::Datum(*number)))
        .collect()
}

#[test]
fn a_parting_line_holds_its_edges_its_direction_and_its_draft() {
    for (closing, known) in [(0_u32, true), (7, false)] {
        let mut layout = Layout::default();
        layout.object("moMoldPartingLineData_c");
        layout.bytes.extend([0x52, 0x31]);
        layout.edges(&[1, 2, 3]);
        layout.direction(4);
        layout.bytes.extend(3_u32.to_le_bytes());
        layout.bytes.extend(0.05_f64.to_le_bytes());
        layout.bytes.extend(closing.to_le_bytes());
        layout.object("moCompAtomBody_c");
        let line = WalkedMold::PartingLine {
            edges: named(&[1, 2, 3]),
            direction: Some(WalkedEntity::Datum(4)),
            draft: 0.05,
        };
        assert_eq!(layout.read(), [(0, known.then_some(line))]);
    }
}

#[test]
fn a_shut_off_surface_holds_the_edges_and_the_word_of_each_loop() {
    // Zero bytes follow each edge, and the word stands at most 128 of them after the last.
    for (between, tail, known) in [(0, 62, true), (8, 58, true), (0, 129, false)] {
        let mut layout = Layout::default();
        layout.object("moMoldShutOffSrfData_c");
        // An index that does not fit in fifteen bits.
        layout
            .bytes
            .extend(crate::word::LONG_TAG_WORD.to_le_bytes());
        layout.bytes.extend(40_000_u32.to_le_bytes());
        layout.bytes.extend(2_u16.to_le_bytes());
        for (edges, word) in [(&[1, 2][..], 2_u32), (&[3], 1)] {
            layout.object("moldLoopLink_c");
            layout.edges_apart(edges, between);
            layout.bytes.extend(vec![0; tail - between]);
            layout.bytes.extend(word.to_le_bytes());
        }
        let loops = vec![(named(&[1, 2]), 2), (named(&[3]), 1)];
        let shut_off = WalkedMold::ShutOff(loops);
        assert_eq!(layout.read(), [(0, known.then_some(shut_off))]);
    }
}

#[test]
fn a_parting_surface_holds_the_edges_before_its_dimensions() {
    for (dimension_first, known) in [(false, true), (true, false)] {
        let mut layout = Layout::default();
        layout.object("moMoldPartingGeom_c");
        let name = layout.bytes.len();
        layout.component("moCompFace_c", 9);
        if dimension_first {
            layout.object("moDisplayDistanceDim_c");
        }
        layout.bytes.extend([1, 0, 0, 0, 0x52, 0x31]);
        layout.edges(&[1, 2]);
        layout.object("moDisplayDistanceDim_c");
        layout.direction(4);
        let surface = WalkedMold::PartingSurface {
            edges: named(&[1, 2]),
            direction: Some(WalkedEntity::Datum(4)),
        };
        assert_eq!(layout.read(), [(name, known.then_some(surface))]);
    }
}

#[test]
fn a_tooling_split_holds_three_lists_of_surface_bodies() {
    for (last, known) in [("moCompSurfaceBody_c", true), ("moCompSolidBody_c", false)] {
        let mut layout = Layout::default();
        layout.object("moMoldCoreCavitySolidsData_c");
        layout.bytes.extend([0x52, 0x31]);
        let body = "moCompSurfaceBody_c";
        let lists = [(&[1][..], body), (&[2, 3], body), (&[4], last)];
        for (bodies, class) in lists {
            let count = u16::try_from(bodies.len()).unwrap();
            layout.bytes.extend(count.to_le_bytes());
            for body in bodies {
                layout.component(class, *body);
                let identifiers = [2_u32, 177, 178, u32::MAX, 177, 1];
                let identifiers = identifiers.iter().flat_map(|word| word.to_le_bytes());
                layout.bytes.extend(identifiers);
            }
        }
        let split = WalkedMold::Split([named(&[1]), named(&[2, 3]), named(&[4])]);
        assert_eq!(layout.read(), [(0, known.then_some(split))]);
    }
}
