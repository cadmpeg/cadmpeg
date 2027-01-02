// SPDX-License-Identifier: Apache-2.0
//! The operands of the mold features. CADIR has no form for the pull direction, the draft and the
//! block of a mold, so they are native options.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::surface::{
    BoundaryFill, CurveDefinition, CurveFeature, ImplicitSection, ImplicitSweep, Patch,
    PatchBounds, PatchEdge,
};
use cadmpeg_ir::design::ops::swept::SpineLimits;
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, NativeOption, NativeOptions, PathRef, SheetOutput, SolidOutput,
};
use cadmpeg_ir::design::selection::Picked;
use cadmpeg_ir::scalar::Angle;

use super::{picks, Reader};
use crate::carchive::molds::WalkedMold;
use crate::carchive::reader::WalkedEntity;
use crate::carchive::references::Named;

const EDGES: &str = "the edges of a mold feature";

fn option(name: &str, value: NativeOption) -> Option<(CodecName, NativeOption)> {
    CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name).zip(Some(value))
}

impl Reader<'_> {
    fn mold_path(&mut self, edges: &[Option<WalkedEntity>]) -> PathRef {
        let picked = edges.iter().map(|edge| self.entity(edge.as_ref()?));
        match picks::named(picked).filter(|_| !edges.is_empty()) {
            Some(picks) => self.selection(picks),
            None => self.unread_picks(EDGES),
        }
    }

    /// The dimensions of the feature and the direction in which the mold opens.
    fn mold_options(&mut self, direction: Option<&WalkedEntity>) -> NativeOptions {
        self.out.molds.push(self.feature.id.clone());
        let mut options = self
            .kept_dimensions()
            .into_iter()
            .collect::<NativeOptions>();
        let direction = direction.and_then(|direction| self.entity(direction));
        if let Some(picks) = picks::named(std::iter::once(direction)) {
            let direction = NativeOption::Selection(self.selection(picks));
            options.extend(option("direction", direction));
        } else {
            self.unread("the direction of a mold feature");
        }
        options
    }
}

/// The face that the feature `source` splits at `edge`, where both sides of the edge are pieces of
/// it.
fn split_face(edge: Option<&WalkedEntity>, source: Option<u32>) -> Option<WalkedEntity> {
    let Some(WalkedEntity::Beside(hops)) = edge else {
        return None;
    };
    let [first, second, ..] = &hops[..] else {
        return None;
    };
    if [first, second].map(|hop| Some(hop.fid)) != [source; 2] {
        return None;
    }
    let [(face, _), (other, _)] = [first.wraps.as_ref()?, second.wraps.as_ref()?];
    (face == other).then(|| WalkedEntity::Identity(face.clone()))
}

/// A parting line: the edges that part the core from the cavity.
pub(super) fn parting_line(mut reader: Reader<'_>, name: NonBlankString) -> FeatureOperation {
    let context = reader.context;
    let (edges, direction, draft) = match context.read.mold(reader.record) {
        Some(WalkedMold::PartingLine {
            edges,
            direction,
            draft,
        }) => (&edges[..], direction.as_ref(), Angle::new(*draft)),
        _ => (&[][..], None, None),
    };
    let mut native_options = reader.mold_options(direction);
    // An edge between two pieces of a face that the parting line splits itself is not in the
    // model before it. The face is.
    let source = reader.record.source_value();
    let (split, edges): (Vec<_>, Vec<_>) = edges
        .iter()
        .map(|edge| split_face(edge.as_ref(), source).ok_or(edge))
        .partition(Result::is_ok);
    let edges = edges.into_iter().filter_map(Result::err).cloned();
    let edges = edges.collect::<Vec<_>>();
    if split.is_empty() || !edges.is_empty() {
        let edges = NativeOption::OrderedSelection(reader.mold_path(&edges));
        native_options.extend(option("edges", edges));
    }
    if !split.is_empty() {
        let faces = split.iter().flatten().map(|face| reader.entity(face));
        if let Some(faces) = picks::named(faces) {
            let faces = NativeOption::Selection(reader.selection(faces));
            native_options.extend(option("split_faces", faces));
        } else {
            reader.unread("the split faces of a parting line");
        }
    }
    let draft = draft.map(|draft| NativeOption::Angle(Dimension::Literal(draft)));
    native_options.extend(draft.and_then(|draft| option("draft", draft)));
    FeatureOperation::Curve(Box::new(CurveFeature {
        native_options,
        ..CurveFeature::new(CurveDefinition::Native(name))
    }))
}

/// A parting surface: a sheet from the edges of a parting line outwards.
pub(super) fn parting_surface(mut reader: Reader<'_>, name: NonBlankString) -> FeatureOperation {
    let context = reader.context;
    let (edges, direction) = match context.read.mold(reader.record) {
        Some(WalkedMold::PartingSurface { edges, direction }) => (&edges[..], direction.as_ref()),
        _ => (&[][..], None),
    };
    let output = SolidOutput {
        body: Some(BodyForm::Sheet),
        boolean: Some(Boolean::NewBody),
        ..SolidOutput::new()
    };
    FeatureOperation::ImplicitSweep(Box::new(ImplicitSweep {
        native_options: reader.mold_options(direction),
        spine: Some(reader.mold_path(edges)),
        ..ImplicitSweep::new(ImplicitSection::Native(name), SpineLimits::new(), output)
    }))
}

/// The patches of a shut-off surface, one over each loop, where the walk read them. A sole loop
/// gives each of its edges as a segment of the boundary. The edges of several loops are a profile,
/// because each of its closed loops bounds a region of its own.
pub(super) fn shut_off(
    reader: &mut Reader<'_>,
    loops: &[(Named, u32)],
    output: SheetOutput,
) -> FeatureOperation {
    reader.out.molds.push(reader.feature.id.clone());
    let bounds = if let [(edges, _)] = loops {
        let segments = edges.chunks(1);
        let outer = segments.map(|edge| PatchEdge::new(reader.mold_path(edge)));
        PatchBounds::Loops {
            outer: outer.collect(),
            inner: Vec::new(),
        }
    } else {
        let edges = loops.iter().flat_map(|(edges, _)| edges.iter().cloned());
        PatchBounds::Profile(reader.mold_path(&edges.collect::<Vec<_>>()))
    };
    let words = loops.iter().map(|(_, word)| {
        let word = i64::from(*word);
        NativeOption::Integer(Dimension::Literal(word))
    });
    let words = option("loop_words", NativeOption::List(words.collect()));
    FeatureOperation::Patch(Box::new(Patch {
        native_options: words.into_iter().collect(),
        ..Patch::new(bounds, output)
    }))
}

/// A tooling split: the core, the cavity and the parting surfaces part a block, and each of the
/// first two bounds the piece that is a body of the mold. A cell is named by a point in it, and the
/// object holds none, so the cells stay unread and the two lists are native options.
pub(super) fn tooling_split(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    reader.out.molds.push(reader.feature.id.clone());
    let mut native_options = reader
        .kept_dimensions()
        .into_iter()
        .collect::<NativeOptions>();
    let block = match &context.read.children(reader.record)[..] {
        [block] => reader.sketch(&block.id),
        _ => None,
    };
    if let Some(block) = block {
        native_options.extend(option("block", NativeOption::OrderedSelection(block)));
    } else {
        reader.unread("the block sketch of a tooling split");
    }
    let mut surfaces = [Vec::new(), Vec::new(), Vec::new()];
    if let Some(WalkedMold::Split(stored)) = context.read.mold(reader.record) {
        for (picked, named) in surfaces.iter_mut().zip(stored) {
            let named = named.iter().map(|body| reader.entity(body.as_ref()?));
            *picked = named.collect::<Option<Vec<Picked>>>().unwrap_or_default();
        }
    }
    let mut select = |picked: &[Picked], unread: &'static str| {
        let picks = picks::named(picked.iter().cloned().map(Some));
        match picks.filter(|_| !picked.is_empty()) {
            Some(picks) => reader.selection(picks),
            None => reader.unread_picks(unread),
        }
    };
    let whole = surfaces.iter().all(|bodies| !bodies.is_empty());
    let tools = surfaces.concat();
    let tools = select(
        if whole { &tools } else { &[] },
        "the parting, core and cavity surfaces of a tooling split",
    );
    let [core, cavity, _] = &surfaces;
    for (name, bodies) in [("core", core), ("cavity", cavity)] {
        let bodies = select(bodies, "the core and the cavity of a tooling split");
        native_options.extend(option(name, NativeOption::Selection(bodies)));
    }
    let cells = vec![reader.unread_picks("the cells a tooling split keeps")];
    FeatureOperation::BoundaryFill(Box::new(BoundaryFill {
        cells,
        merge: Some(Dimension::Literal(false)),
        boolean: Some(Boolean::NewBody),
        native_options,
        ..BoundaryFill::new(tools)
    }))
}

#[cfg(test)]
mod tests {
    use super::split_face;
    use crate::carchive::reader::{WalkedEntity, WalkedFaceHop};

    #[test]
    fn an_edge_between_two_pieces_of_a_face_gives_the_face() {
        let hop = |fid, own, wraps| WalkedFaceHop {
            class: "moMoldPartingLineSurfIdRep_c".to_owned(),
            fid,
            ts: 1,
            own,
            wraps,
        };
        let face = |own| Box::new(hop(5, vec![own], None));
        let piece = |fid, own, index| hop(fid, Vec::new(), Some((face(own), vec![index])));
        for (first, second, known) in [
            (piece(9, 3, 1), piece(9, 3, 2), true),
            // The pieces of two faces, and a piece that another feature makes.
            (piece(9, 3, 1), piece(9, 4, 2), false),
            (piece(9, 3, 1), piece(8, 3, 2), false),
        ] {
            let edge = WalkedEntity::Beside(vec![first, second]);
            let split = known.then(|| WalkedEntity::Identity(face(3)));
            assert_eq!(split_face(Some(&edge), Some(9)), split);
        }
        assert_eq!(split_face(None, Some(9)), None);
    }
}
