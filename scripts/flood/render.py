"""blender -b SIM.blend --python render.py -- OUT W H SAMPLES MODE FRAME...
MODE look: with a picture of the console (SIMDIR/console.png), to judge the water. light: the water's own light, the console dark (linear half EXR).
uv: what part of the console each pixel sees: R, G = where * how much, B = how much."""
import bpy, sys, math, os
import numpy as np
a = sys.argv[sys.argv.index("--") + 1 :]
out, w, h, spp, mode = a[0], int(a[1]), int(a[2]), int(a[3]), a[4]
frames = [int(f) for f in a[5:]]; uv = mode == "uv"
sc = bpy.context.scene; c = sc.cycles
sc.render.engine = "CYCLES"; c.device = os.environ.get("DEVICE", "CPU"); c.samples = spp; c.use_denoising = not uv; c.use_adaptive_sampling = True
c.max_bounces = 9; c.transparent_max_bounces = 32; c.transmission_bounces = 8; c.diffuse_bounces = 0 if uv else 2; c.glossy_bounces = 2; c.volume_bounces = 0
c.caustics_reflective = c.caustics_refractive = False; c.sample_clamp_indirect = 4
if c.device == "GPU":
    pr = bpy.context.preferences.addons["cycles"].preferences; pr.compute_device_type = "HIP"; pr.use_hiprt = False; pr.get_devices()
    for x in pr.devices: x.use = x.type == "HIP"
sc.render.resolution_x, sc.render.resolution_y = w, h
sc.render.use_motion_blur = True; sc.render.motion_blur_shutter = 0.55
sc.view_settings.view_transform = "Standard"
D = bpy.data.objects["tank"]; here = os.path.dirname(bpy.data.filepath)
DIST = 1.02; EYE = np.array((0, -DIST, 0.5))
cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam")); sc.collection.objects.link(cam); sc.camera = cam
cam.location = EYE; cam.rotation_euler = (math.pi / 2, 0, 0); cam.data.angle = 2 * math.atan(0.5 * 1.778 / DIST); cam.data.clip_start = 0.02
# In focus is the console. Bubbles close to the eye melt into a white haze.
cam.data.dof.use_dof = True; cam.data.dof.focus_distance = 1.0; cam.data.dof.aperture_fstop = 1.7

def light(name, loc, rot, size, col):
    l = bpy.data.lights.new(name, "AREA"); l.size = size; l.color = col
    o = bpy.data.objects.new(name, l); o.location = loc; o.rotation_euler = rot; sc.collection.objects.link(o); o.visible_camera = o.visible_transmission = False
    return l
lamp = light("lamp", (-0.3, -0.75, 1.55), (-0.1, 0, 0), 0.5, (0.90, 0.97, 1.0))
red = light("red", (0.5, -0.85, 1.5), (-0.2, 0.25, 0), 0.35, (1.0, 0.06, 0.03))
glow = light("glow", (0, -0.01, 0.32), (-math.pi / 2, 0, 0), 1.3, (0.2, 0.8, 0.9))
def lights(f):
    t = f / 30; s = min(max(t - 0.1, 0) / 0.9, 1); s = s * s * (3 - 2 * s)
    u = min(max(t - 2.6, 0) / 2.0, 1)
    lamp.energy = (33 - 11 * s) * (1 - 0.8 * u); red.energy = 11 * s * (1 - 0.5 * u); glow.energy = 3.0 * (1 - 0.6 * s)
    if uv: lamp.energy = red.energy = glow.energy = 0
W = bpy.data.worlds.new("w"); sc.world = W; W.use_nodes = True
W.node_tree.nodes["Background"].inputs[0].default_value = (0, 0, 0, 1) if uv else (0.018, 0.022, 0.026, 1)

def mat(name):
    m = bpy.data.materials.new(name); m.use_nodes = True; nt = m.node_tree; nt.nodes.clear()
    return m, nt, nt.nodes.new("ShaderNodeOutputMaterial"), lambda t, **k: node(nt, t, k), lambda x, y: nt.links.new(x, y)
def node(nt, t, k):
    n = nt.nodes.new("ShaderNode" + t)
    for q, v in k.items(): setattr(n, q, v)
    return n

bpy.ops.mesh.primitive_plane_add(size=1, location=(0, 0.004, 0.5), rotation=(math.pi / 2, 0, 0))
Q = bpy.context.object; Q.scale = (1.778, 1.0, 1)
M, nt, o, N, L = mat("console"); e = N("Emission")
if mode == "look":
    t = N("TexImage"); t.image = bpy.data.images.load(here + "/console.png"); g = N("Gamma"); g.inputs[1].default_value = 2.2
    L(t.outputs[0], g.inputs[0]); L(g.outputs[0], e.inputs[0])
elif uv:
    tc = N("TexCoord"); s = N("SeparateXYZ"); k = N("CombineColor"); L(tc.outputs["UV"], s.inputs[0]); L(s.outputs[0], k.inputs[0]); L(s.outputs[1], k.inputs[1]); k.inputs[2].default_value = 1; L(k.outputs[0], e.inputs[0])
else: e.inputs[0].default_value = (0, 0, 0, 1)
L(e.outputs[0], o.inputs[0]); Q.data.materials.append(M)

# Water. Light goes through it to what is behind; where it flies fast it is all spray, and not drawn.
M, nt, o, N, L = mat("water")
rf = N("BsdfRefraction"); rf.inputs["IOR"].default_value = 1.33; rf.inputs["Roughness"].default_value = 0.0 if uv else 0.03
gl = N("BsdfGlossy"); gl.inputs["Roughness"].default_value = 0.10
if uv: gl.inputs["Color"].default_value = (0, 0, 0, 1)
fr = N("Fresnel"); fr.inputs[0].default_value = 1.33; m1 = N("MixShader"); L(fr.outputs[0], m1.inputs[0]); L(rf.outputs[0], m1.inputs[1]); L(gl.outputs[0], m1.inputs[2])
tr = N("BsdfTransparent"); tr2 = N("BsdfTransparent"); tr2.inputs[0].default_value = (0.8, 0.93, 0.95, 1)
at = N("Attribute", attribute_name="fast")
rg = N("MapRange"); rg.inputs["From Min"].default_value = 2.4; rg.inputs["From Max"].default_value = 3.8; L(at.outputs["Fac"], rg.inputs["Value"])
m2 = N("MixShader"); L(rg.outputs[0], m2.inputs[0]); L(m1.outputs[0], m2.inputs[1]); L(tr.outputs[0], m2.inputs[2])
lp = N("LightPath"); m3 = N("MixShader"); L(lp.outputs["Is Shadow Ray"], m3.inputs[0]); L(m2.outputs[0], m3.inputs[1]); L(tr2.outputs[0], m3.inputs[2]); L(m3.outputs[0], o.inputs["Surface"])
ab = N("VolumeAbsorption"); ab.inputs["Color"].default_value = (0.5, 0.5, 0.5, 1) if uv else (0.12, 0.62, 0.68, 1); ab.inputs["Density"].default_value = 0.9 if uv else 1.1
L(ab.outputs[0], o.inputs["Volume"])
D.data.materials.clear(); D.data.materials.append(M)
water = M; D.hide_render = True
LO = np.array((-1.0, -1.25, -0.12))
def skin(f):
    """This frame's surface, and how far it is torn to spray (fast)."""
    old = bpy.data.objects.get("skin")
    if old: q = old.data; bpy.data.objects.remove(old, do_unlink=True); bpy.data.meshes.remove(q)
    me = bpy.data.meshes.new_from_object(D.evaluated_get(bpy.context.evaluated_depsgraph_get()))
    z = np.load(f"{here}/npz/{min(f, 135):04d}.npz"); hh = float(z["h"]); sp = np.linalg.norm(z["vel"].astype("f4"), axis=-1) * hh * 2.5
    # The fastest within three cells: outside the water the speed is 0, and the rim of a jet would stay behind as a dark ring.
    for axis in range(3):
        for _ in range(3): up, dn = np.roll(sp, 1, axis), np.roll(sp, -1, axis); sp = np.maximum(sp, np.maximum(up, dn))
    n = len(me.vertices); x = np.empty(3 * n, "f4"); me.vertices.foreach_get("co", x); ijk = ((x.reshape(-1, 3) - LO) / hh - 0.5).round().astype(int)
    for k in range(3): ijk[:, k] = ijk[:, k].clip(0, sp.shape[k] - 1)
    me.attributes.new("fast", "FLOAT", "POINT").data.foreach_set("value", sp[tuple(ijk.T)].astype("f4"))
    me.materials.clear(); me.materials.append(water); me.polygons.foreach_set("use_smooth", np.ones(len(me.polygons), bool)); me.update()
    sc.collection.objects.link(bpy.data.objects.new("skin", me))

M, nt, o, N, L = mat("foam")
if uv: df = N("BsdfDiffuse"); df.inputs[0].default_value = (0, 0, 0, 1); L(df.outputs[0], o.inputs[0])
else:
    df = N("BsdfDiffuse"); tl = N("BsdfTranslucent"); ad = N("MixShader"); ad.inputs[0].default_value = 0.45
    for n in (df, tl): n.inputs[0].default_value = (0.95, 0.975, 0.98, 1)
    L(df.outputs[0], ad.inputs[1]); L(tl.outputs[0], ad.inputs[2])
    # What many scatterings between bubbles would bring, and the path length here does not.
    em = N("Emission"); em.inputs[0].default_value = (0.75, 0.88, 0.93, 1); em.inputs[1].default_value = 0.035; s = N("AddShader"); L(ad.outputs[0], s.inputs[0]); L(em.outputs[0], s.inputs[1]); L(s.outputs[0], o.inputs[0])
foam = M

def cloud(f):
    old = bpy.data.objects.get("cloud")
    if old: q = old.data; bpy.data.objects.remove(old, do_unlink=True); bpy.data.pointclouds.remove(q)
    P = np.load(f"{here}/pts/{f:04d}.npy"); x = P[:, :3]; far = np.linalg.norm(x - EYE, axis=1); k = (far > 0.17) & (x[:, 1] > -1.1); P = P[k]
    if not len(P): return
    pc = bpy.data.pointclouds.new("cloud"); pc.resize(len(P)); pc.attributes["position"].data.foreach_set("vector", P[:, :3].ravel())
    rad = pc.attributes.get("radius") or pc.attributes.new("radius", "FLOAT", "POINT"); rad.data.foreach_set("value", P[:, 6].copy())
    pc.attributes.new("velocity", "FLOAT_VECTOR", "POINT").data.foreach_set("vector", P[:, 3:6].ravel())
    pc.materials.append(foam); sc.collection.objects.link(bpy.data.objects.new("cloud", pc))

im = sc.render.image_settings
if mode == "look": im.file_format = "PNG"; im.color_mode = "RGB"
else: im.file_format = "OPEN_EXR"; im.color_mode = "RGB"; im.color_depth = "16"
for f in frames:
    if os.path.exists(f"{out}/{f:04d}.exr"): continue
    sc.frame_set(min(f, 135)); lights(f); cloud(f)
    if mode != "light": skin(f)  # Its edges would be dark lines in the foam; it only bends what is behind it.
    sc.render.filepath = f"{out}/{f:04d}"; bpy.ops.render.render(write_still=True)
