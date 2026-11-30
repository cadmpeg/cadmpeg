// SPDX-License-Identifier: Apache-2.0
//! A hole stated from the record its properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{InputRole, PostStep, Relation, Subject};
use cadmpeg_ir::design::ops::dressup::{
    Bore, CenterSource, Cone, DepthTo, Hole, HoleBottom, HoleHead, HolePositions, HoleShape,
    StandardSize, ThreadLength, ThreadSpec,
};
use cadmpeg_ir::design::options::{Hand, NativeOptions};
use cadmpeg_ir::scalar::{Angle, InteriorAngle, PositiveLength, SlopeAngle};

use crate::design::hole::{ReadBottom, ReadCut, ReadFit, ReadHole, ReadThread, ReadThreadDepth};

use super::{
    kinds, Construction, ConstructionInput, Dimension, FeatureOperation, InputReference, Length,
    Limit, LossNote, NativeOption, Stating,
};

fn hole_label(
    value: Option<&str>,
    key: cadmpeg_ir::design::names::CodecName,
    options: &mut cadmpeg_ir::design::options::NativeOptions,
) -> Option<cadmpeg_core::text::NonBlankString> {
    let text = value?;
    if let Some(value) = cadmpeg_core::text::NonBlankString::new(text.to_owned()) {
        Some(value)
    } else {
        if let Some(blank) = cadmpeg_ir::design::options::BlankText::new(text.to_owned()) {
            options.insert(key, NativeOption::Blank(blank));
        }
        None
    }
}

/// The design hole of `read`, and whether a stored operand is not in it.
pub(super) fn state(
    read: &ReadHole,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let (points, partial) = stating.profile(&read.profile);
    if partial {
        dropped.push("hole profile");
    }
    let centers = [
        (read.centers.points, CenterSource::Points),
        (read.centers.circles, CenterSource::Circles),
        (read.centers.arcs, CenterSource::Arcs),
    ]
    .into_iter()
    .filter_map(|(selected, source)| selected.then_some(source))
    .collect();
    let positive = |name: &str, v: PositiveLength| stating.dimension(name, v, v.get());
    let interior = |name: &str, v: InteriorAngle| stating.dimension(name, v, v.get());
    let head = match read.cut {
        ReadCut::Plain => HoleHead::Plain,
        ReadCut::Counterbore { diameter, depth } => HoleHead::Counterbore {
            diameter: Some(positive("HoleCutDiameter", diameter)),
            depth: Some(positive("HoleCutDepth", depth)),
        },
        ReadCut::Countersink { diameter, angle } => HoleHead::Countersink(Cone {
            diameter: Some(positive("HoleCutDiameter", diameter)),
            depth: None,
            angle: Some(interior("HoleCutCountersinkAngle", angle)),
        }),
        ReadCut::Counterdrill {
            diameter,
            depth,
            angle,
        } => HoleHead::Counterdrill {
            diameter: Some(positive("HoleCutDiameter", diameter)),
            depth: Some(positive("HoleCutDepth", depth)),
            angle: Some(interior("HoleCutCountersinkAngle", angle)),
        },
    };
    let bottom = match read.bottom {
        ReadBottom::Flat => HoleBottom::Flat,
        ReadBottom::Angled { angle, to_tip } => HoleBottom::DrillPoint {
            angle: Some(interior("DrillPointAngle", angle)),
            depth_to: Some(if to_tip {
                DepthTo::Tip
            } else {
                DepthTo::Shoulder
            }),
        },
    };
    let mut native_options = BTreeMap::new();
    let taper = read.taper.and_then(|angle| {
        let slope = SlopeAngle::new(std::f64::consts::FRAC_PI_2 - angle.get())?;
        let source = Angle::new(angle.get())?;
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:TaperedAngle"),
            NativeOption::Angle(stating.dimension("TaperedAngle", source, source.get())),
        );
        dropped.push("hole taper parameter relationship");
        Some(Dimension::Literal(slope))
    });
    let (standard, thread) = match &read.thread {
        None => (None, None),
        Some(read) => thread(read, stating, &mut native_options),
    };
    if let Some(allow) = read.allow_multi.stored() {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:AllowMultiFace"),
            NativeOption::Bool(stating.flag("AllowMultiFace", allow)),
        );
    }
    let extent = match read.depth {
        Some(depth) => {
            let depth = Length::from(depth);
            Limit::Amount(stating.dimension("Depth", depth, depth.get()))
        }
        None => Limit::ThroughAll,
    };
    let direction = read
        .direction
        .map(|resolved| Construction::<kinds::Direction> {
            inputs: vec![ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Perpendicular,
                }),
                reference: Some(InputReference::Picks(points.clone())),
                value: None,
                reversed: None,
            }],
            after: if read.reversed {
                Vec::new()
            } else {
                vec![PostStep::Flip(Dimension::Literal(true))]
            },
            solution: None,
            mode: None,
            resolved: Some(resolved),
            resolved_in: BTreeMap::new(),
        });
    stating.note(&dropped, losses);
    let operation = FeatureOperation::Hole(Box::new(Hole {
        positions: HolePositions::Points {
            points,
            centers: Some(centers),
        },
        start: None,
        direction,
        shape: HoleShape::Bore(Bore {
            diameter: Some(positive("Diameter", read.diameter)),
            head: Some(head),
            taper,
            bottom: Some(bottom),
            near_chamfer: None,
            neck_chamfer: None,
            far_chamfer: None,
        }),
        extent: Some(extent),
        standard,
        thread,
        targets: super::targets(&stating.anchor),
        series: Vec::new(),
        native_options,
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

/// The size or the thread `read` states of the bore. The thread properties a
/// clearance hole keeps are native options.
fn thread(
    read: &ReadThread,
    stating: &Stating<'_>,
    native_options: &mut NativeOptions,
) -> (Option<StandardSize>, Option<ThreadSpec>) {
    native_options.insert(
        cadmpeg_ir::codec_name!("fcstd:CosmeticThread"),
        NativeOption::Bool(stating.flag("CosmeticThread", read.cosmetic)),
    );
    if let Some(clearance) = read.clearance {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:CustomThreadClearance"),
            NativeOption::Length(stating.dimension(
                "CustomThreadClearance",
                clearance,
                clearance.get(),
            )),
        );
    }
    let size = hole_label(
        read.designation.as_deref(),
        cadmpeg_ir::codec_name!("fcstd:ThreadSize"),
        native_options,
    )
    .map(Dimension::Literal);
    let modeled = stating.flag("ModelThread", read.modeled);
    let mut standard = |class: &Option<String>, key| StandardSize {
        standard: read.standard.clone(),
        kind: None,
        size: size.clone(),
        class: hole_label(class.as_deref(), key, native_options),
    };
    match &read.fit {
        ReadFit::Threaded {
            class,
            pitch,
            major_diameter,
        } => {
            let length = |name: &str, v: PositiveLength| stating.dimension(name, v, v.get());
            (
                None,
                Some(ThreadSpec {
                    standard: Some(standard(
                        class,
                        cadmpeg_ir::codec_name!("fcstd:ThreadClass"),
                    )),
                    major_diameter: major_diameter.map(|v| length("ThreadDiameter", v)),
                    minor_diameter: None,
                    pitch_diameter: None,
                    pitch: pitch.map(|v| length("ThreadPitch", v)),
                    hand: Some(if read.left_handed {
                        Hand::Left
                    } else {
                        Hand::Right
                    }),
                    length: Some(match read.depth {
                        ReadThreadDepth::HoleDepth => ThreadLength::Full,
                        ReadThreadDepth::Blind(depth) => {
                            ThreadLength::Blind(length("ThreadDepth", depth))
                        }
                        ReadThreadDepth::Standard => ThreadLength::Standard,
                    }),
                    modeled: Some(modeled),
                }),
            )
        }
        ReadFit::Clearance { fit } => {
            let size = standard(fit, cadmpeg_ir::codec_name!("fcstd:ThreadFit"));
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:ModelThread"),
                NativeOption::Bool(modeled),
            );
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:ThreadDirection"),
                NativeOption::Integer(Dimension::Literal(i64::from(read.left_handed))),
            );
            let depth = match read.depth {
                ReadThreadDepth::HoleDepth => 0,
                ReadThreadDepth::Blind(depth) => {
                    let depth = Length::from(depth);
                    native_options.insert(
                        cadmpeg_ir::codec_name!("fcstd:ThreadDepth"),
                        NativeOption::Length(stating.dimension("ThreadDepth", depth, depth.get())),
                    );
                    1
                }
                ReadThreadDepth::Standard => 2,
            };
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:ThreadDepthType"),
                NativeOption::Integer(Dimension::Literal(depth)),
            );
            (Some(size), None)
        }
    }
}
