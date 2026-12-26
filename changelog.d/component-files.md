IGES export writes each occurrence of an assembly at its place, and places transformed solids into their geometry, because common readers leave out the transformation of a Type 186.
IGES export keeps faces at a pole edge whose curve is one point, and faces with a vertex up to 0.01 mm beside the end of its curve.
SolidWorks assemblies no longer show the bodies of components that the assembly cuts as extra bodies at the origin (`assembly.cut-components-not-placed`).
BREP and FCStd export write parameter curves for faces on curved surfaces.
IGES export fits a spline to a surface or an edge that is stated only by its construction.
IGES export leaves out the parameter curve of an edge on an analytic surface where the two do not agree point by point, because readers fit it anew and change the area of the face.
