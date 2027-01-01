### Fixed

- Write a revolve whose axis comes from an element that SolidCraft cannot name, such as a model edge, two planes, or a line of a sketch that is not written. The revolve keeps its stored axis as a free line, and `writer.revolve-axis-baked` names each link that is not written. The writer replaced the revolve with fixed geometry.
- Write a revolve to Fusion whose axis does not come from a line of its profile sketch, where the stored axis lies in the plane of that sketch. The revolve turns about the line of the sketch on the stored axis, or about a construction line that the writer adds there, and `writer.revolve-axis-substituted` names each link that is not written.
- Report `writer.revolve-axis-substituted` when a revolve is written to Fusion from its stored axis and the source reference of that axis was not read. The writer dropped that link without a report.
