"""blender -b --python sim.py -- OUTDIR RES FRAMES : bake the flood of a cabin (metres; the console is the wall y=0)."""
import bpy, sys, math, os, json
out, res, frames = sys.argv[sys.argv.index("--") + 1 :]
res, frames = int(res), int(frames)
out = os.path.abspath(out); os.makedirs(out, exist_ok=True); json.dump(res, open(out + "/res.json", "w"))  # dump.py reads it
bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene
sc.render.fps = 30
sc.frame_start, sc.frame_end = 1, frames

def box(name, lo, hi):
    c = [(a + b) / 2 for a, b in zip(lo, hi)]
    bpy.ops.mesh.primitive_cube_add(size=1, location=c)
    o = bpy.context.object
    o.name, o.scale = name, [b - a for a, b in zip(lo, hi)]
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    return o

D = box("tank", (-1.0, -1.25, -0.12), (1.0, 0.0, 1.06))
m = D.modifiers.new("f", "FLUID"); m.fluid_type = "DOMAIN"; d = m.domain_settings
d.domain_type = "LIQUID"; d.resolution_max = res; d.cache_directory = out + "/cache"
d.cache_type = "ALL"; d.cache_frame_start, d.cache_frame_end = 1, frames
d.use_adaptive_timesteps = True; d.timesteps_max = 12; d.timesteps_min = 2; d.cfl_condition = 4
d.use_collision_border_top = False
d.simulation_method = "APIC"; d.use_mesh = True; d.mesh_scale = 2
d.mesh_particle_radius = 1.6; d.use_speed_vectors = True
d.use_spray_particles = d.use_foam_particles = d.use_bubble_particles = False
d.sndparticle_combined_export = "SPRAY_FOAM_BUBBLES"; d.particle_scale = 1
d.sndparticle_sampling_wavecrest = 260; d.sndparticle_sampling_trappedair = 120
d.sndparticle_life_min, d.sndparticle_life_max = 20, 60
d.sndparticle_potential_min_energy, d.sndparticle_potential_max_energy = 1.0, 20.0
d.sndparticle_bubble_buoyancy, d.sndparticle_bubble_drag = 0.6, 0.6

def jet(name, lo, hi, vel, start, stop=None):
    o = box(name, lo, hi); f = o.modifiers.new("f", "FLUID"); f.fluid_type = "FLOW"; s = f.flow_settings
    s.flow_type = "LIQUID"; s.flow_behavior = "INFLOW"; s.use_initial_velocity = True
    s.velocity_coord = vel; s.subframes = 2
    s.use_inflow = False; s.keyframe_insert("use_inflow", frame=1)
    s.use_inflow = True; s.keyframe_insert("use_inflow", frame=max(2, round(start * 30)))
    if stop: s.use_inflow = False; s.keyframe_insert("use_inflow", frame=round(stop * 30))
    o.hide_render = True

STOP = 2.75
jet("right", (0.86, -0.40, 0.52), (0.99, -0.27, 0.65), (-10, -0.8, -0.8), 0.07, STOP)
jet("left", (-0.99, -0.46, 0.54), (-0.86, -0.33, 0.67), (10, -0.4, 0.2), 0.95, STOP)
jet("top", (0.10, -0.38, 0.92), (0.23, -0.25, 1.05), (-1.5, -0.5, -9), 1.7, STOP)
# The rest of the boat fills too: it wells up from the footwell, under the jets.
jet("wella", (-0.95, -1.20, -0.11), (-0.1, -0.15, 0.0), (0.7, 0.4, 3.7), 0.15, STOP)
jet("wellb", (0.1, -1.20, -0.11), (0.95, -0.15, 0.0), (-0.9, 0.3, 4.3), 0.15, STOP)
# A puddle to start with.
o = box("puddle", (-0.9, -1.1, -0.12), (0.9, -0.1, -0.06)); f = o.modifiers.new("f", "FLUID"); f.fluid_type = "FLOW"
f.flow_settings.flow_type = "LIQUID"; f.flow_settings.flow_behavior = "GEOMETRY"; o.hide_render = True
bpy.context.view_layer.objects.active = D; D.select_set(True)
bpy.ops.wm.save_as_mainfile(filepath=out + "/sim.blend")
with bpy.context.temp_override(object=D, active_object=D, scene=sc):
    bpy.ops.fluid.bake_all()
bpy.ops.wm.save_as_mainfile(filepath=out + "/sim.blend")
print("BAKED")
