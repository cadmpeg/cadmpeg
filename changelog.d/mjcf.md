### Highlights

#### MuJoCo models

`cadmpeg convert assembly.f3d -o assembly.xml` writes an assembly as a MuJoCo model. Each part that moves is a body with its joints, limits, mass, and geometry. Gears, belts, racks, and screws move together, closed loops stay closed, and drives become actuators. Mates become joints first, as with `--simulation`. The model is one file.
