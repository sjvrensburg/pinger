"""blender -b SIMDIR/sim.blend --python dump.py -- SIMDIR FRAME... : Mantaflow's phi and velocity as dense arrays (x, y, z), half floats."""
import bpy, sys, json, os
import numpy as np
a = sys.argv[sys.argv.index("--") + 1 :]; d = a[0]; frames = [int(f) for f in a[1:]]
LO, HI = np.array((-1.0, -1.25, -0.12)), np.array((1.0, 0.0, 1.06))
res = json.load(open(d + "/res.json")); H = float((HI - LO).max() / res)
n = np.round((HI - LO) / H).astype(int)
ax = [LO[k] + (np.arange(n[k]) + 0.5) * H for k in range(3)]
pts = np.stack(np.meshgrid(*ax, indexing="ij"), -1).reshape(-1, 3).astype("f")
me = bpy.data.meshes.new("pts"); me.vertices.add(len(pts)); me.vertices.foreach_set("co", pts.ravel())
ob = bpy.data.objects.new("pts", me); bpy.context.scene.collection.objects.link(ob)
ng = bpy.data.node_groups.new("g", "GeometryNodeTree")
ng.interface.new_socket("Geometry", in_out="INPUT", socket_type="NodeSocketGeometry"); ng.interface.new_socket("Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
i, o = ng.nodes.new("NodeGroupInput"), ng.nodes.new("NodeGroupOutput")
vdb = ng.nodes.new("GeometryNodeImportVDB"); geo = i.outputs[0]
info = ng.nodes.new("GeometryNodeObjectInfo"); info.inputs["Object"].default_value = bpy.data.objects["tank"]; info.transform_space = "RELATIVE"
for name, typ, sock in (("phi", "FLOAT", "FLOAT"), ("velocity", "VECTOR", "FLOAT_VECTOR")):
    if name == "phi":
        g = ng.nodes.new("GeometryNodeMeshToSDFGrid"); ng.links.new(info.outputs["Geometry"], g.inputs["Mesh"])
        g.inputs["Voxel Size"].default_value = H; g.inputs["Band Width"].default_value = 4
    else:
        g = ng.nodes.new("GeometryNodeGetNamedGrid"); g.data_type = typ; g.inputs["Name"].default_value = name; ng.links.new(vdb.outputs[0], g.inputs[0])
    s = ng.nodes.new("GeometryNodeSampleGrid"); s.data_type = typ; ng.links.new(g.outputs["SDF Grid" if name == "phi" else "Grid"], s.inputs["Grid"])
    if name == "velocity":
        # Mantaflow's grids start at 0, wherever the tank is.
        at = ng.nodes.new("GeometryNodeInputPosition"); mv = ng.nodes.new("ShaderNodeVectorMath"); mv.operation = "SUBTRACT"; mv.inputs[1].default_value = LO
        ng.links.new(at.outputs[0], mv.inputs[0]); ng.links.new(mv.outputs[0], s.inputs["Position"])
    st = ng.nodes.new("GeometryNodeStoreNamedAttribute"); st.data_type = sock; st.domain = "POINT"; st.inputs["Name"].default_value = "s_" + name
    ng.links.new(geo, st.inputs[0]); ng.links.new(s.outputs[0], st.inputs["Value"]); geo = st.outputs[0]
ng.links.new(geo, o.inputs[0]); ob.modifiers.new("g", "NODES").node_group = ng
os.makedirs(d + "/npz", exist_ok=True)
for f in frames:
    vdb.inputs[0].default_value = f"{d}/cache/data/fluid_data_{f:04d}.vdb"
    bpy.context.scene.frame_set(f); ob.update_tag(); m = ob.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
    p = np.empty(len(pts), "f"); m.attributes["s_phi"].data.foreach_get("value", p)
    v = np.empty(3 * len(pts), "f"); m.attributes["s_velocity"].data.foreach_get("vector", v)
    np.savez(f"{d}/npz/{f:04d}.npz", phi=p.reshape(n).astype("f2"), vel=v.reshape(*n, 3).astype("f2"), h=H)
    if f % 15 == 0 or f == frames[0]: print("DUMP", f, n, "phi", p.min(), p.max(), "wet %.2f" % (p < 0).mean(), "speed max %.2f" % np.abs(v).max(), "levels", [round(float((p.reshape(n)[:, :, k] < 0).mean()), 2) for k in range(1, n[2], 5)])
