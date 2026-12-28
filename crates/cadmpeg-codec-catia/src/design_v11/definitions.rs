// SPDX-License-Identifier: Apache-2.0
//! The definitions of points, planes, axis systems, and lines (`catia.md`
//! §7.3.3, Datums).

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{InputRole, Relation, ScalarDimension, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::operands::{value, Reader, Value};
use super::placements::{against, definition_record, second_axis, settled_definition, FACES};
use crate::classes;
use crate::math::degrees_to_radians;
use crate::native::named_records::NamedRecord;
use crate::operation::{Definition, Input, Operands, Operation, Pick, Reference, ScalarKind};

const EXPLICIT: &str = "GSMInternal";

const LATER_DIRECTIONS: &[&str] = &["Direction2", "ExtremumType2", "Direction3", "ExtremumType3"];

const WHOLE_COINCIDENT: (Subject, Relation) = (Subject::Whole, Relation::Coincident);

fn input(
    (subject, relation): (Subject, Relation),
    reference: Option<Reference>,
    value: Option<ScalarDimension>,
) -> Input {
    Input {
        role: InputRole { subject, relation },
        reference,
        value,
        reversed: None,
    }
}

impl Value {
    fn length(self) -> Option<Dimension<Length>> {
        self.dimension(ScalarKind::Length, Length::new)
    }

    fn real(self) -> Option<Dimension<FiniteReal>> {
        self.dimension(ScalarKind::Real, FiniteReal::new)
    }

    /// The value as a dimension of `kind`: its parameter, or its number where
    /// a definition stores a length for a ratio or a ratio for a length.
    fn dimension<Q>(self, kind: ScalarKind, number: fn(f64) -> Option<Q>) -> Option<Dimension<Q>> {
        match self.kind {
            own if own == kind => Some(Dimension::Parameter(self.id)),
            ScalarKind::Length | ScalarKind::Real => number(self.stored).map(Dimension::Literal),
            ScalarKind::Angle | ScalarKind::Integer => None,
        }
    }

    fn signed(self, opposite: bool) -> Option<Dimension<Length>> {
        let stored = self.stored;
        Some(match self.length()? {
            Dimension::Parameter(id) if opposite => Dimension::Negated(id),
            Dimension::Literal(_) if opposite => Dimension::Literal(Length::new(-stored)?),
            length => length,
        })
    }
}

#[derive(Default)]
struct Inputs {
    inputs: Vec<Input>,
    unread: bool,
}

impl Inputs {
    fn push(&mut self, input: Option<Input>) {
        match input {
            Some(input) => self.inputs.push(input),
            None => self.unread = true,
        }
    }
}

pub(super) fn support_element(support: &NamedRecord<'_>) -> Option<(u32, bool)> {
    [("GenerElts", true), ("SupportElts", false)]
        .into_iter()
        .find_map(|(name, same)| Some((Reader::chosen(support, name)?, same)))
}

impl<'a> Reader<'_, 'a> {
    pub(super) fn datum(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let entity_id = record.entity.entity_id;
        let position = self
            .places
            .of(entity_id)
            .filter(|position| position.at.places(record.class()));
        let mut inputs = Inputs::default();
        let mut assumed = position.is_some_and(|position| position.assumed);
        if record.class() == classes::AXIS_SYSTEM {
            self.axis_system(record, &mut inputs)?;
        } else {
            match definition_record(self.named, record) {
                Some(definition) if definition.class() == EXPLICIT => {
                    inputs.unread = position.is_none();
                }
                Some(definition) => {
                    assumed |= !settled_definition(self.named, definition);
                    self.defined(definition, &mut inputs)?;
                }
                None => inputs.unread = true,
            }
        }
        let options = if record.class() == classes::EXTREMUM {
            self.named_options(record, LATER_DIRECTIONS)?
        } else {
            Vec::new()
        };
        if position.is_none() {
            self.open.unplaced.push(record.object.id.clone());
        }
        if assumed && (position.is_some() || !inputs.inputs.is_empty()) {
            self.open.definitions.push(record.object.id.clone());
        }
        Ok(Operands {
            datum: Some(Box::new(Definition {
                inputs: inputs.inputs,
                at: position.map(|position| position.at),
                complete: !inputs.unread,
            })),
            options,
            ..Operands::default()
        })
    }

    pub(super) fn support(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let element = self
            .named
            .target(record, "AbsoluteAxis")
            .and_then(support_element);
        let mut sources = BTreeMap::new();
        for source in self
            .sketch(record)?
            .into_iter()
            .flat_map(|sketch| &sketch.projections)
            .filter_map(|projection| projection.source)
        {
            if let Entry::Vacant(entry) = sources.entry(source) {
                if let Some(target) = self.target(source)? {
                    entry.insert(target);
                }
            }
        }
        Ok(Operands {
            support: element
                .map(|(element, _)| self.target(element))
                .transpose()?
                .flatten(),
            sources,
            ..Operands::default()
        })
    }

    fn axis_system(&self, record: &NamedRecord<'a>, inputs: &mut Inputs) -> Result<(), CodecError> {
        let selection = axis_selection(record);
        inputs.unread |= selection.is_none() || record.fields().entity("RefAxisSystem").is_some();
        let selection = selection
            .unwrap_or_else(|| AXIS_SYSTEM_PARTS.map(|(name, _)| record.fields().entity(name)));
        for ((_, (subject, relation)), entity_id) in AXIS_SYSTEM_PARTS.into_iter().zip(selection) {
            let target = entity_id
                .map(|entity_id| self.target(entity_id))
                .transpose()?
                .flatten();
            let point = subject != Subject::Origin
                && entity_id
                    .and_then(|entity_id| self.named.record(self.graph, entity_id))
                    .is_some_and(|record| is_point(record.class()));
            let relation = if point {
                Relation::Coincident
            } else {
                relation
            };
            inputs.inputs.extend(target.map(|target| {
                let picks = Reference::Picks(vec![Pick::Record(target)]);
                input((subject, relation), Some(picks), None)
            }));
        }
        let [origin, axes @ ..] = selection.map(|part| part.is_some());
        if let Some([ox, oy, oz, xx, xy, xz, yx, yy, yz, zx, zy, zz]) =
            self.values::<12>(record, "_Coord")?
        {
            if !origin {
                inputs.push(position([ox, oy, oz]).map(|value| {
                    input((Subject::Origin, Relation::Coordinates), None, Some(value))
                }));
            }
            let stored = [
                (Subject::XAxis, [xx, xy, xz]),
                (Subject::YAxis, [yx, yy, yz]),
                (Subject::ZAxis, [zx, zy, zz]),
            ];
            for ((subject, axis), selected) in stored.into_iter().zip(axes) {
                if !selected {
                    inputs.push(
                        components(axis).map(|value| {
                            input((subject, Relation::Coordinates), None, Some(value))
                        }),
                    );
                }
            }
        } else {
            inputs.unread = true;
        }
        Ok(())
    }
}

fn is_point(class: &str) -> bool {
    matches!(classes::operation(class), Operation::Point)
        || (class.starts_with("Feature") && class.ends_with("VERTEX"))
        || matches!(class, "2DPoint" | "GSMZeroDim")
}

impl<'a> Reader<'_, 'a> {
    fn reference(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Reference>, CodecError> {
        Ok(self
            .only(record, name)?
            .map(|target| Reference::Picks(vec![Pick::Record(target)])))
    }

    fn on(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
        role: (Subject, Relation),
    ) -> Result<Option<Input>, CodecError> {
        Ok(self
            .reference(record, name)?
            .map(|reference| input(role, Some(reference), None)))
    }

    fn values<const N: usize>(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<[Value; N]>, CodecError> {
        let mut values = Vec::with_capacity(N);
        for &entity_id in record.fields().entities(name) {
            let found = self
                .named
                .record(self.graph, entity_id)
                .map(value)
                .transpose()?
                .flatten();
            let Some(found) = found else {
                return Ok(None);
            };
            values.push(found);
        }
        Ok(values.try_into().ok())
    }

    fn coordinate_frame(
        &self,
        record: &NamedRecord<'a>,
        point: bool,
    ) -> Result<Option<Reference>, CodecError> {
        let frame = self.only(record, "RefAxis")?.map(Pick::Record);
        let origin = if point {
            self.only(record, "RefPoint")?.map(Pick::Record)
        } else {
            None
        };
        if frame.is_none() && origin.is_none() {
            return Ok(None);
        }
        let frame = frame.unwrap_or(Pick::Principal(PrincipalEntity::Frame));
        Ok(Some(Reference::Picks(
            std::iter::once(frame).chain(origin).collect(),
        )))
    }

    fn between(
        &self,
        definition: &NamedRecord<'a>,
        [first, second]: [&str; 2],
    ) -> Result<Option<Input>, CodecError> {
        let ends = self
            .only(definition, first)?
            .zip(self.only(definition, second)?);
        let ratio = self
            .values::<1>(definition, "Ratio")?
            .and_then(|[ratio]| ratio.real());
        Ok(match ends {
            Some((first, second)) if first == second => Some(input(
                WHOLE_COINCIDENT,
                Some(Reference::Picks(vec![Pick::Record(first)])),
                None,
            )),
            ends => ends.zip(ratio).map(|((first, second), ratio)| {
                input(
                    (Subject::Whole, Relation::Midway),
                    Some(Reference::Picks(vec![
                        Pick::Record(first),
                        Pick::Record(second),
                    ])),
                    Some(ScalarDimension::Ratio(ratio)),
                )
            }),
        })
    }

    fn angle_to(
        &self,
        definition: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Input>, CodecError> {
        let angle = self
            .values::<1>(definition, "Angle")?
            .and_then(|[angle]| angle_dimension(angle, against(definition)));
        let reference = self.reference(definition, name)?;
        Ok(reference.zip(angle).map(|(reference, angle)| {
            input(
                (Subject::Whole, Relation::Angle),
                Some(reference),
                Some(ScalarDimension::Angle(angle)),
            )
        }))
    }

    fn defined(&self, definition: &NamedRecord<'a>, inputs: &mut Inputs) -> Result<(), CodecError> {
        match definition.class() {
            "GSMPlaneOffset" => {
                let distance = self
                    .values::<1>(definition, "Distance")?
                    .and_then(|[distance]| {
                        distance.signed(against(definition) != self.faces(definition, "RefPlane"))
                    })
                    .map(ScalarDimension::Length);
                let reference = self.reference(definition, "RefPlane")?;
                inputs.push(reference.zip(distance).map(|(reference, distance)| {
                    input(
                        (Subject::Whole, Relation::Offset),
                        Some(reference),
                        Some(distance),
                    )
                }));
            }
            "GSMPlaneAngle" => {
                inputs.push(self.on(definition, "Direction", WHOLE_COINCIDENT)?);
                inputs.push(self.angle_to(definition, "RefPlane")?);
            }
            "GSMPlaneBetween" => {
                inputs.push(self.between(definition, ["Element1", "Element2"])?);
                inputs.unread |= against(definition);
            }
            "GSMPlane1Curve" => {
                inputs.push(self.on(definition, "Element1", WHOLE_COINCIDENT)?);
            }
            "GSMPlaneNormal" => {
                inputs.push(self.on(
                    definition,
                    "Curve",
                    (Subject::Whole, Relation::Perpendicular),
                )?);
                inputs.push(self.on(definition, "RefPoint", WHOLE_COINCIDENT)?);
            }
            "GSMPlaneTangent" => {
                inputs.push(self.on(definition, "Support", (Subject::Whole, Relation::Tangent))?);
                inputs.push(self.on(definition, "RefPoint", WHOLE_COINCIDENT)?);
            }
            "GSMPlaneOffsetPt" => {
                inputs.push(self.on(
                    definition,
                    "RefPlane",
                    (Subject::Whole, Relation::Parallel),
                )?);
                inputs.push(self.on(definition, "RefPoint", WHOLE_COINCIDENT)?);
            }
            "GSMPlane2Lines" => {
                for name in ["Element1", "Element2"] {
                    inputs.push(self.on(definition, name, WHOLE_COINCIDENT)?);
                }
            }
            "GSMPlane3Points" => {
                for name in ["Element1", "Element2", "Element3"] {
                    inputs.push(self.on(definition, name, WHOLE_COINCIDENT)?);
                }
            }
            "GSMPlaneMean" => {
                let elements = self.targets(definition, "Elements")?;
                let mean = native_relation("mean_plane")
                    .filter(|_| !elements.is_empty())
                    .map(|mean| {
                        input(
                            (Subject::Whole, mean),
                            Some(Reference::Picks(
                                elements.into_iter().map(Pick::Record).collect(),
                            )),
                            None,
                        )
                    });
                inputs.push(mean);
            }
            "GSMPlaneEquation" => self.equation(definition, inputs)?,
            "GSMPointCoord" => {
                let frame = self.coordinate_frame(definition, true)?;
                let at = self.values::<3>(definition, "Values")?.and_then(position);
                inputs.push(
                    at.map(|at| input((Subject::Whole, Relation::Coordinates), frame, Some(at))),
                );
            }
            "GSMPointOnPlane" => {
                inputs.push(self.on(definition, "Support", WHOLE_COINCIDENT)?);
                let at = match self.values::<2>(definition, "Values")? {
                    Some([h, v]) => h.length().zip(v.length()),
                    None => None,
                };
                let frame = self.measured_on(definition)?;
                inputs.push(
                    at.zip(frame)
                        .zip(Length::new(0.0))
                        .map(|(((x, y), frame), zero)| {
                            input(
                                (Subject::Whole, Relation::Coordinates),
                                Some(frame),
                                Some(ScalarDimension::Position {
                                    x,
                                    y,
                                    z: Dimension::Literal(zero),
                                }),
                            )
                        }),
                );
            }
            "GSMPointOnCurve" => self.on_curve(definition, inputs)?,
            "GSMPointOnSurface" => {
                inputs.push(self.on(definition, "Support", WHOLE_COINCIDENT)?);
                inputs.unread = true;
            }
            classes::EXTREMUM => self.extremum(definition, inputs)?,
            "GSMPointCenter" => {
                inputs.push(self.on(definition, "Curve", (Subject::Whole, Relation::Center))?);
            }
            "GSMPointBetween" => {
                inputs.push(self.between(definition, ["FirstPoint", "SecondPoint"])?);
                inputs.unread |=
                    against(definition) || Self::chosen(definition, "Support").is_some();
            }
            "GSMPointTangent" => {
                inputs.push(self.on(definition, "Curve", WHOLE_COINCIDENT)?);
                let direction = self.direction(definition, "Direction")?;
                inputs.push(direction.zip(native_relation("curve_tangent")).map(
                    |(direction, tangent)| input((Subject::Whole, tangent), Some(direction), None),
                ));
            }
            "GSMLinePtPt" => {
                for name in ["FirstPoint", "SecondPoint"] {
                    inputs.push(self.on(definition, name, WHOLE_COINCIDENT)?);
                }
                for (name, extension) in [("FirstPoint", "Length1"), ("SecondPoint", "Length2")] {
                    let reference = self.reference(definition, name)?;
                    let length = self.values::<1>(definition, extension)?;
                    inputs.push(reference.zip(length).map(|(reference, [length])| {
                        input(
                            (Subject::Whole, Relation::Limit),
                            Some(reference),
                            length.length().map(ScalarDimension::Length),
                        )
                    }));
                }
            }
            "GSMLinePtDir" => {
                inputs.push(self.on(definition, "RefPoint", WHOLE_COINCIDENT)?);
                let direction = self.direction(definition, "Direction")?;
                inputs.push(direction.map(|direction| Input {
                    reversed: Some(against(definition)),
                    ..input((Subject::Whole, Relation::Parallel), Some(direction), None)
                }));
                self.lengths(definition, inputs)?;
            }
            "GSMLineNormal" => {
                inputs.push(self.on(definition, "RefPoint", WHOLE_COINCIDENT)?);
                inputs.push(
                    self.on(
                        definition,
                        "RefSkin",
                        (Subject::Whole, Relation::Perpendicular),
                    )?
                    .map(|normal| Input {
                        reversed: Some(against(definition)),
                        ..normal
                    }),
                );
                self.lengths(definition, inputs)?;
            }
            "GSMLineAngle" => {
                inputs.push(self.on(definition, "RefPoint", WHOLE_COINCIDENT)?);
                inputs.push(self.on(definition, "Support", WHOLE_COINCIDENT)?);
                inputs.push(self.angle_to(definition, "Curve")?);
                self.lengths(definition, inputs)?;
            }
            "GSMAxisLine" => {
                inputs.push(self.on(definition, "Element", (Subject::Whole, Relation::AxisOf))?);
            }
            _ => inputs.unread = true,
        }
        Ok(())
    }

    fn faces(&self, record: &NamedRecord<'a>, name: &str) -> bool {
        self.select(record, name)
            .is_some_and(|target| FACES.contains(&target.class()))
    }

    fn lengths(&self, definition: &NamedRecord<'a>, inputs: &mut Inputs) -> Result<(), CodecError> {
        let Some(lengths) = self.values::<2>(definition, "Values")? else {
            inputs.unread = true;
            return Ok(());
        };
        for length in lengths {
            inputs.push(length.length().map(|length| {
                input(
                    (Subject::Whole, Relation::Limit),
                    None,
                    Some(ScalarDimension::Length(length)),
                )
            }));
        }
        Ok(())
    }

    fn equation(
        &self,
        definition: &NamedRecord<'a>,
        inputs: &mut Inputs,
    ) -> Result<(), CodecError> {
        let frame = self.coordinate_frame(definition, false)?;
        let normal = self.values::<3>(definition, "Ratio")?;
        if Self::chosen(definition, "RefPoint").is_some() {
            inputs.push(normal.and_then(components).map(|normal| {
                input(
                    (Subject::Whole, Relation::Parallel),
                    Some(Reference::Direction(vec![input(
                        (Subject::Whole, Relation::Coordinates),
                        frame,
                        Some(normal),
                    )])),
                    None,
                )
            }));
            inputs.push(self.on(definition, "RefPoint", WHOLE_COINCIDENT)?);
            return Ok(());
        }
        let constant = self
            .values::<1>(definition, "Length")?
            .and_then(|[constant]| constant.length());
        let plane = match (normal, constant) {
            (Some([a, b, c]), Some(d)) => a
                .real()
                .zip(b.real())
                .zip(c.real())
                .map(|((a, b), c)| ScalarDimension::PlaneEquation { a, b, c, d }),
            _ => None,
        };
        inputs.push(
            plane.map(|plane| input((Subject::Whole, Relation::Coordinates), frame, Some(plane))),
        );
        Ok(())
    }

    fn on_curve(
        &self,
        definition: &NamedRecord<'a>,
        inputs: &mut Inputs,
    ) -> Result<(), CodecError> {
        let along = definition.properties().integer("OnCurveType") == Some(ALONG_DIRECTION);
        let at = self
            .values::<1>(definition, "Values")?
            .filter(|_| !along)
            .and_then(|[at]| match at.kind {
                ScalarKind::Real => at.real().map(ScalarDimension::Ratio),
                ScalarKind::Length => at.length().map(ScalarDimension::Length),
                ScalarKind::Angle | ScalarKind::Integer => None,
            });
        let Some(at) = at else {
            inputs.unread = true;
            inputs.push(self.on(definition, "Support", WHOLE_COINCIDENT)?);
            return Ok(());
        };
        let picks = match self.only(definition, "Support")? {
            Some(curve) => std::iter::once(curve)
                .chain(self.only(definition, "RefPoint")?)
                .map(Pick::Record)
                .collect(),
            None => Vec::new(),
        };
        inputs.push((!picks.is_empty()).then(|| Input {
            reversed: Some(against(definition)),
            ..input(
                (Subject::Whole, Relation::AtParameter),
                Some(Reference::Picks(picks)),
                Some(at),
            )
        }));
        Ok(())
    }

    fn extremum(
        &self,
        definition: &NamedRecord<'a>,
        inputs: &mut Inputs,
    ) -> Result<(), CodecError> {
        inputs.push(self.on(definition, "Reference", WHOLE_COINCIDENT)?);
        let relation = match definition.properties().integer("ExtremumType") {
            Some(1) => CodecName::new(&cadmpeg_ir::codec_id!("catia"), "maximum_along"),
            Some(-1) => CodecName::new(&cadmpeg_ir::codec_id!("catia"), "minimum_along"),
            _ => None,
        };
        let direction = self.direction(definition, "Direction")?;
        inputs.push(relation.zip(direction).map(|(relation, direction)| {
            input(
                (Subject::Whole, Relation::Native(relation)),
                Some(direction),
                None,
            )
        }));
        inputs.unread |= definition.fields().contains("Direction2");
        Ok(())
    }

    fn direction(
        &self,
        definition: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Reference>, CodecError> {
        let Some(direction) = self.select(definition, name) else {
            return Ok(None);
        };
        if direction.class() != "GSMDirection" {
            return self.reference(definition, name);
        }
        if Self::chosen(direction, "ElementDir").is_some() {
            return self.reference(direction, "ElementDir");
        }
        let mut ratios = Vec::with_capacity(3);
        for name in ["RatioX", "RatioY", "RatioZ"] {
            ratios.extend(self.values::<1>(direction, name)?.into_iter().flatten());
        }
        let Some(ratios) = ratios.try_into().ok().and_then(components) else {
            return Ok(None);
        };
        let frame = self.coordinate_frame(direction, false)?;
        Ok(Some(Reference::Direction(vec![input(
            (Subject::Whole, Relation::Coordinates),
            frame,
            Some(ratios),
        )])))
    }

    fn measured_on(&self, definition: &NamedRecord<'a>) -> Result<Option<Reference>, CodecError> {
        let Some(support) = self.on(definition, "Support", WHOLE_COINCIDENT)? else {
            return Ok(None);
        };
        let Some(direction) = self.direction(definition, "Direction")? else {
            return Ok(None);
        };
        let origin = self
            .reference(definition, "RefPoint")?
            .unwrap_or_else(|| Reference::Picks(vec![Pick::Principal(PrincipalEntity::Origin)]));
        let mut frame = vec![
            support,
            input((Subject::Origin, Relation::Projection), Some(origin), None),
            input(
                (Subject::XAxis, Relation::Projection),
                Some(direction),
                None,
            ),
        ];
        frame.extend(second_axis(definition).and_then(|axis| {
            let axis = axis.as_raw();
            let [x, y, z] =
                [axis.x, axis.y, axis.z].map(|at| FiniteReal::new(at).map(Dimension::Literal));
            Some(input(
                (Subject::YAxis, Relation::Coordinates),
                None,
                Some(ScalarDimension::Components {
                    x: x?,
                    y: y?,
                    z: z?,
                }),
            ))
        }));
        Ok(Some(Reference::Frame(frame)))
    }
}

const AXIS_SYSTEM_PARTS: [(&str, (Subject, Relation)); 4] = [
    ("_Origin", (Subject::Origin, Relation::Coincident)),
    ("_XAxis", (Subject::XAxis, Relation::Parallel)),
    ("_YAxis", (Subject::YAxis, Relation::Parallel)),
    ("_ZAxis", (Subject::Whole, Relation::Parallel)),
];

fn axis_selection(record: &NamedRecord<'_>) -> Option<[Option<u32>; 4]> {
    let fields = AXIS_SYSTEM_PARTS.map(|(name, _)| record.fields().entity(name));
    let listed = record.fields().entities("_Elts");
    if listed
        .iter()
        .all(|entity_id| fields.contains(&Some(*entity_id)))
    {
        return Some(fields);
    }
    if fields.iter().any(Option::is_some) {
        return None;
    }
    let mode = record.properties().integer("_Mode")?;
    let mut elements = listed.iter().copied();
    let parts = [1, 2, 4, 8].map(|part| {
        if mode & part == 0 {
            Some(None)
        } else {
            elements.next().map(Some)
        }
    });
    let [origin, x, y, z] = parts;
    let parts = [origin?, x?, y?, z?];
    elements.next().is_none().then_some(parts)
}

fn native_relation(name: &str) -> Option<Relation> {
    CodecName::new(&cadmpeg_ir::codec_id!("catia"), name).map(Relation::Native)
}

const ALONG_DIRECTION: i32 = 1;

fn position(values: [Value; 3]) -> Option<ScalarDimension> {
    triple(values, Value::length).map(|[x, y, z]| ScalarDimension::Position { x, y, z })
}

fn components(values: [Value; 3]) -> Option<ScalarDimension> {
    triple(values, Value::real).map(|[x, y, z]| ScalarDimension::Components { x, y, z })
}

fn triple<Q>(
    [x, y, z]: [Value; 3],
    read: fn(Value) -> Option<Dimension<Q>>,
) -> Option<[Dimension<Q>; 3]> {
    Some([read(x)?, read(y)?, read(z)?])
}

fn angle_dimension(angle: Value, opposite: bool) -> Option<Dimension<Angle>> {
    (angle.kind == ScalarKind::Angle && Angle::new(degrees_to_radians(angle.stored)).is_some())
        .then_some(if opposite {
            Dimension::Negated(angle.id)
        } else {
            Dimension::Parameter(angle.id)
        })
}

#[cfg(test)]
mod tests;
