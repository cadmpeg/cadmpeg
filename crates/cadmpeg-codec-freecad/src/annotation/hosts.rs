// SPDX-License-Identifier: Apache-2.0
//! The drawing record or the annotation that each annotation object lies on.

use std::collections::HashMap;
use std::hash::Hash;
use std::ops::ControlFlow;

use cadmpeg_ir::drawings::DrawingId;

use crate::drawing::{role_of, LinkTargets, Role};
use crate::native::{AnnotationRuntimeType, DrawingRecord, SemanticAnnotationRecord};

/// What an annotation lies on.
#[derive(Debug, Clone)]
pub(crate) enum On {
    Drawing { id: DrawingId, role: Role },
    Annotation { object: String },
}

/// What an annotation lies on, and whether its stored position is measured
/// from there.
#[derive(Debug, Clone)]
pub(crate) struct Host {
    pub(crate) on: On,
    pub(crate) positions: bool,
}

/// The host of each annotation object that has one.
pub(crate) struct Hosts(HashMap<String, Host>);

impl Hosts {
    pub(crate) fn new(
        drawings: &[DrawingRecord],
        annotations: &[SemanticAnnotationRecord],
        targets: &LinkTargets,
    ) -> Self {
        let listers = listers(drawings, targets);
        let kinds = annotations
            .iter()
            .map(|record| (record.object.as_str(), record.kind))
            .collect::<HashMap<_, _>>();
        let listed = |record: &SemanticAnnotationRecord, positions| {
            listers
                .get(record.object.as_str())
                .map(|on| Host {
                    on: on.clone(),
                    positions,
                })
                .filter(|_| !is_model_space(record.kind))
        };
        let mut hosts = HashMap::new();
        for record in annotations {
            let link = record
                .references
                .get(parent_property(record.kind))
                .and_then(|links| links.first()?.as_ref());
            let host = match link {
                Some(link) => match targets.drawing(link) {
                    Some((_, Role::Template)) => listed(record, false),
                    Some((id, role)) => Some(Host {
                        on: On::Drawing {
                            id: id.clone(),
                            role: *role,
                        },
                        positions: true,
                    }),
                    None => link
                        .object()
                        .filter(|_| link.document().is_none())
                        .and_then(|object| kinds.get_key_value(object))
                        .filter(|(_, kind)| !is_model_space(**kind))
                        .map(|(object, kind)| Host {
                            on: On::Annotation {
                                object: (*object).to_owned(),
                            },
                            positions: is_positioned(*kind) && is_positioned(record.kind),
                        })
                        .or_else(|| listed(record, false)),
                },
                None => listed(record, stands_alone(record.kind)),
            };
            if let Some(host) = host {
                hosts.insert(record.object.clone(), host);
            }
        }
        let mut reached = HashMap::new();
        let unframed = annotations
            .iter()
            .filter(|record| {
                let drawing = follow(record.object.as_str(), &mut reached, |object| {
                    match hosts.get(object).map(|host| &host.on) {
                        Some(On::Drawing { .. }) => ControlFlow::Break(Some(())),
                        Some(On::Annotation { object }) => ControlFlow::Continue(object.as_str()),
                        None => ControlFlow::Break(None),
                    }
                });
                drawing.is_none()
            })
            .collect::<Vec<_>>();
        for record in unframed {
            match listed(record, false) {
                Some(host) => hosts.insert(record.object.clone(), host),
                None => hosts.remove(&record.object),
            };
        }
        Self(hosts)
    }

    pub(crate) fn of(&self, object: &str) -> Option<&Host> {
        self.0.get(object)
    }

    /// Whether the annotation object states where it lies.
    pub(crate) fn places(&self, object: &str) -> bool {
        self.0.contains_key(object)
    }
}

/// The page or the clip that lists each object. A clip that lists an object
/// places it, where a page lists it too.
fn listers(drawings: &[DrawingRecord], targets: &LinkTargets) -> HashMap<String, On> {
    let mut listers = HashMap::new();
    for wanted in [Role::Clip, Role::Sheet] {
        for record in drawings {
            if role_of(record.kind.as_str()) != Some(wanted) {
                continue;
            }
            let Some(id) = targets.id(&record.object) else {
                continue;
            };
            let links = record.relationships.get("Views").into_iter().flatten();
            for object in links.flatten().filter_map(|link| link.object()) {
                listers
                    .entry(object.to_owned())
                    .or_insert_with(|| On::Drawing {
                        id: id.clone(),
                        role: wanted,
                    });
            }
        }
    }
    listers
}

/// What the chain of `step` that starts at `start` ends in. `known` keeps the
/// answer for each link, so each link is followed once. A chain that returns
/// to a link ends in nothing.
pub(crate) fn follow<K: Copy + Eq + Hash, A: Copy>(
    start: K,
    known: &mut HashMap<K, Option<A>>,
    step: impl Fn(K) -> ControlFlow<Option<A>, K>,
) -> Option<A> {
    let mut chain = Vec::new();
    let mut link = start;
    let answer = loop {
        if let Some(answer) = known.get(&link) {
            break *answer;
        }
        known.insert(link, None);
        chain.push(link);
        match step(link) {
            ControlFlow::Break(answer) => break answer,
            ControlFlow::Continue(next) => link = next,
        }
    };
    for link in chain {
        known.insert(link, answer);
    }
    answer
}

/// The property whose first link names what the annotation lies on.
fn parent_property(kind: AnnotationRuntimeType) -> &'static str {
    use AnnotationRuntimeType as Kind;
    match kind {
        Kind::DrawViewDimension | Kind::DrawViewDimExtent | Kind::LandmarkDimension => {
            "References2D"
        }
        Kind::DrawViewBalloon => "SourceView",
        Kind::DrawLeaderLine | Kind::DrawLeaderLinePython => "LeaderParent",
        Kind::DrawRichAnno | Kind::DrawRichAnnoPython => "AnnoParent",
        Kind::DrawWeldSymbol | Kind::DrawWeldSymbolPython => "Leader",
        Kind::Annotation
        | Kind::AnnotationLabel
        | Kind::DrawViewAnnotation
        | Kind::DrawViewAnnotationPython
        | Kind::DrawViewSymbol
        | Kind::DrawViewSymbolPython
        | Kind::DrawViewImage
        | Kind::DrawViewImagePython => "Owner",
    }
}

fn is_model_space(kind: AnnotationRuntimeType) -> bool {
    matches!(
        kind,
        AnnotationRuntimeType::Annotation | AnnotationRuntimeType::AnnotationLabel
    )
}

/// Whether the annotation's stored position is where it is drawn. A
/// dimension's and a balloon's is where the label is, and what they hold is
/// not drawn from there.
fn is_positioned(kind: AnnotationRuntimeType) -> bool {
    use AnnotationRuntimeType as Kind;
    !matches!(
        kind,
        Kind::DrawViewDimension
            | Kind::DrawViewDimExtent
            | Kind::LandmarkDimension
            | Kind::DrawViewBalloon
    )
}

/// Whether an annotation with no parent is placed on the page that lists it.
fn stands_alone(kind: AnnotationRuntimeType) -> bool {
    use AnnotationRuntimeType as Kind;
    matches!(
        kind,
        Kind::DrawViewDimension
            | Kind::DrawViewDimExtent
            | Kind::LandmarkDimension
            | Kind::DrawViewAnnotation
            | Kind::DrawViewAnnotationPython
            | Kind::DrawRichAnno
            | Kind::DrawRichAnnoPython
            | Kind::DrawViewSymbol
            | Kind::DrawViewSymbolPython
            | Kind::DrawViewImage
            | Kind::DrawViewImagePython
    )
}
