# cadmpeg-mechanism

Fills the physical records of a `CadIr` that a simulation needs: rigid bodies, colliders, mass properties, the joints that hold grounded components, articulations, and a physics scene. A record that the document holds is not changed.

`complete` reads the assembly structure, the joints, the grounded components, and the measured volume of each body. A writer of a robot format or a simulation format then writes these records as it writes the records of any source.

See [Simulation records](https://github.com/cadmpeg/cadmpeg/blob/main/docs/simulation.md).
