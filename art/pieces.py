"""The things in the window, modelled from nothing: dark machined metal, light
ink, and one green light that means safe.
Blender -b -t 2 -P art/pieces.py -- OUT SIZE SAMPLES name…"""
import math
import os
import sys

import bpy
from mathutils import Vector

out, size, samples, *names = sys.argv[sys.argv.index('--') + 1:]
V = Vector


def lin(h):
    c = [int(h[i:i + 2], 16) / 255 for i in (1, 3, 5)]
    return [x / 12.92 if x <= .04045 else ((x + .055) / 1.055) ** 2.4 for x in c] + [1]


def mat(name):
    if name in bpy.data.materials:
        return bpy.data.materials[name]
    colour, metal, rough, glow = {
        'body': ('#3f6df0', .35, .3, 0), 'dark': ('#1a2550', .3, .36, 0), 'edge': ('#c3d0f2', .9, .24, 0),
        'ink': ('#dcdcd6', 0, .42, 0), 'green': ('#12b866', 0, .3, .5), 'lamp': ('#1fe07c', 0, .4, .75),
        'red': ('#ee4a1f', 0, .35, .3), 'screen': ('#0e1530', 0, .16, 0),
    }[name]
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    s = m.node_tree.nodes['Principled BSDF'].inputs
    s['Base Color'].default_value = lin(colour)
    s['Metallic'].default_value, s['Roughness'].default_value = metal, rough
    if glow:
        s['Emission Color'].default_value, s['Emission Strength'].default_value = lin(colour), glow
    return m


def done(o, m, bevel=0., seg=5):
    if bevel:
        b = o.modifiers.new('b', 'BEVEL')
        b.width, b.segments, b.limit_method = bevel, seg, 'ANGLE'
    bpy.ops.object.shade_smooth()
    if bevel:
        o.modifiers.new('n', 'WEIGHTED_NORMAL')
    o.data.materials.append(mat(m))
    return o


def slab(w, d, h, m, at=(0, 0, 0), r=.1, edge=.03):
    """A block with rounded corners seen from above, then soft edges."""
    bpy.ops.mesh.primitive_cube_add(size=1, location=at)
    o = bpy.context.object
    o.scale = (w, d, h)
    bpy.ops.object.transform_apply(location=False, rotation=False)
    a = o.data.attributes.new('bevel_weight_edge', 'FLOAT', 'EDGE')
    for e in o.data.edges:
        p, q = (o.data.vertices[i].co for i in e.vertices)
        a.data[e.index].value = float(abs(p.z - q.z) > 1e-5)
    b = o.modifiers.new('r', 'BEVEL')
    b.width, b.segments, b.limit_method = min(r, w / 2.05, d / 2.05), 12, 'WEIGHT'
    return done(o, m, edge)


def drum(r, h, m, at=(0, 0, 0), turn=(0, 0, 0), edge=.03, n=96):
    bpy.ops.mesh.primitive_cylinder_add(vertices=n, radius=r, depth=h, location=at, rotation=turn)
    return done(bpy.context.object, m, edge)


def ring(r, w, m, at=(0, 0, 0), turn=(0, 0, 0)):
    bpy.ops.mesh.primitive_torus_add(major_radius=r, minor_radius=w, major_segments=96, minor_segments=24, location=at, rotation=turn)
    return done(bpy.context.object, m)


def ball(r, m, at):
    bpy.ops.mesh.primitive_uv_sphere_add(radius=r, segments=64, ring_count=32, location=at)
    return done(bpy.context.object, m)


def wire(points, w, m):
    c = bpy.data.curves.new('w', 'CURVE')
    c.dimensions, c.bevel_depth, c.bevel_resolution, c.use_fill_caps = '3D', w, 8, True
    s = c.splines.new('BEZIER')
    s.bezier_points.add(len(points) - 1)
    for p, q in zip(s.bezier_points, points):
        p.co, p.handle_left_type, p.handle_right_type = q, 'AUTO', 'AUTO'
    s.resolution_u = 24
    c.materials.append(mat(m))
    o = bpy.data.objects.new('w', c)
    bpy.context.collection.objects.link(o)
    for q in (points[0], points[-1]):
        ball(w, m, q)


FRONT = (math.pi / 2, 0, 0)


def logo():
    # Work goes on along the white line; the green one is its spare copy.
    slab(2, 2, .34, 'dark', r=.46, edge=.06)
    slab(1.84, 1.84, .06, 'body', (0, 0, .16), r=.4, edge=.02)
    z = .3
    wire([(-.38, -.42, z), (-.38, 0, z), (-.38, .46, z)], .12, 'ink')
    wire([(-.38, -.3, z), (-.1, -.1, z), (.3, .02, z), (.4, .34, z)], .12, 'green')
    for x, y, m in ((-.38, .48, 'ink'), (-.38, -.48, 'ink'), (.42, .46, 'lamp')):
        drum(.27, .2, 'ink' if m == 'ink' else 'green', (x, y, z + .02), edge=.06)
        drum(.13, .22, 'dark' if m == 'ink' else 'ink', (x, y, z + .02), edge=.02)


def vault():
    slab(1.7, 1.5, 1.7, 'body', (0, 0, .85), r=.16, edge=.05)
    slab(1.42, .1, 1.42, 'dark', (0, -.74, .85), r=.04, edge=.03)
    drum(.6, .16, 'body', (0, -.82, .85), FRONT, .04)
    ring(.6, .035, 'edge', (0, -.88, .85), FRONT)
    ring(.33, .045, 'edge', (0, -1.02, .85), FRONT)
    drum(.13, .3, 'edge', (0, -.98, .85), FRONT)
    for i in range(3):
        a = math.radians(90 + i * 120)
        wire([(0, -1.02, .85), (.33 * math.cos(a), -1.02, .85 + .33 * math.sin(a))], .035, 'edge')
    for i in range(12):
        a = math.radians(i * 30)
        drum(.028, .05, 'edge', (.5 * math.cos(a), -.91, .85 + .5 * math.sin(a)), FRONT, .008, 24)
    drum(.05, .06, 'lamp', (.58, -.8, 1.42), FRONT, .01, 32)
    for x in (-.6, .6):
        slab(.28, .9, .12, 'dark', (x, 0, -.04), .04)


def disk():
    slab(1.25, 1.85, .2, 'body', (0, 0, .1), .2, .05)
    slab(1.02, .012, .012, 'dark', (0, .2, .2), .005, .002)
    slab(.34, .1, .08, 'dark', (0, .93, .1), .03, .01)
    drum(.045, .03, 'lamp', (.44, -.74, .2), edge=.006, n=32)
    wire([(-.44, -.74, .2), (-.14, -.74, .2)], .02, 'ink')


def key():
    ring(.42, .12, 'edge', (0, .62, .12))
    drum(.12, .1, 'lamp', (0, .62, .1), edge=.03)
    slab(.2, 1.5, .18, 'edge', (0, -.52, .12), .05)
    for y, w in ((-1.14, .34), (-.86, .24), (-.58, .34)):
        slab(w, .15, .16, 'edge', (w / 2 + .04, y, .12), .03)


def repo():
    slab(1.2, 1.2, .3, 'body', (0, 0, .15), .16, .05)
    slab(1.2, 1.2, .3, 'dark', (0, 0, .5), .16, .05)
    slab(1.2, 1.2, .3, 'ink', (0, 0, .85), .16, .05)
    wire([(-.3, -.3, 1), (-.3, .3, 1)], .035, 'dark')
    wire([(-.3, -.18, 1), (0, -.06, 1), (.26, .24, 1)], .035, 'dark')
    for x, y, m in ((-.3, -.3, 'dark'), (-.3, .3, 'dark'), (.26, .26, 'green')):
        drum(.1, .07, m, (x, y, 1), edge=.02, n=48)


def clock():
    drum(.95, .3, 'body', (0, 0, .15), edge=.07)
    drum(.8, .04, 'dark', (0, 0, .3), edge=.01)
    for i in range(12):
        a = math.radians(i * 30)
        o = slab(.045, .15 if i % 3 == 0 else .08, .03, 'ink', (.66 * math.sin(a), .66 * math.cos(a), .33), .015, .004)
        o.rotation_euler.z = -a
    wire([(0, 0, .37), (-.26, .22, .37)], .04, 'ink')
    wire([(0, 0, .41), (.16, .52, .41)], .03, 'lamp')
    drum(.075, .14, 'edge', (0, 0, .39), edge=.02, n=48)


def laptop():
    slab(2.1, 1.4, .1, 'body', (0, 0, .05), .13, .03)
    slab(1.8, .6, .02, 'dark', (0, .22, .1), .05, .004)
    slab(.62, .38, .012, 'dark', (0, -.42, .1), .05, .003)
    keep = set(bpy.data.objects)
    slab(2.1, 1.35, .07, 'body', (0, .675, 0), .13, .025)
    slab(1.94, 1.19, .02, 'screen', (0, .675, .035), .08, .004)
    for i, (x, w, m) in enumerate(((-.7, .5, 'ink'), (-.5, .7, 'edge'), (-.5, .46, 'green'), (-.7, .3, 'ink'))):
        slab(w, .05, .012, m, (x + w / 2, 1.02 - i * .19, .048), .02, .003)
    e = bpy.data.objects.new('lid', None)
    bpy.context.collection.objects.link(e)
    for o in set(bpy.data.objects) - keep - {e}:
        o.parent = e
    e.location, e.rotation_euler.x = (0, .68, .1), math.radians(72)


def buoy():
    ring(.68, .24, 'ink', (0, 0, .24))
    for i in range(4):
        a = math.radians(45 + i * 90)
        o = slab(.52, .3, .5, 'red', (.68 * math.cos(a), .68 * math.sin(a), .24), .05, .12)
        o.rotation_euler.z = a


# How each one is looked at: from the side, from above.
VIEW = {'logo': (0, 90), 'vault': (28, 20), 'disk': (32, 42), 'key': (40, 52), 'repo': (45, 32), 'clock': (16, 58), 'laptop': (26, 26), 'buoy': (24, 50)}

for name in names or VIEW:
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    globals()[name]()
    bpy.context.view_layer.update()
    pts = [o.matrix_world @ V(c) for o in scene.objects if o.type in ('MESH', 'CURVE') for c in o.bound_box]
    lo, hi = (V(f(p[i] for p in pts) for i in range(3)) for f in (min, max))
    mid, reach = (lo + hi) / 2, (hi - lo).length
    side, up = (math.radians(a) for a in VIEW[name])
    way = V((math.sin(side) * math.cos(up), -math.cos(side) * math.cos(up), math.sin(up)))
    cam = bpy.data.objects.new('cam', bpy.data.cameras.new('cam'))
    scene.collection.objects.link(cam)
    scene.camera = cam
    cam.data.type = 'ORTHO'
    cam.rotation_euler = (0, 0, 0) if up > 1.5 else way.to_track_quat('Z', 'Y').to_euler()
    cam.location = mid + way * 12
    bpy.context.view_layer.update()
    seen = [cam.matrix_world.inverted() @ p for p in pts]
    cam.data.ortho_scale = 2.06 * max(max(abs(p.x), abs(p.y)) for p in seen)

    def light(at, power, wide, colour):
        d = bpy.data.lights.new('l', 'AREA')
        d.energy, d.size, d.color = power, wide, lin(colour)[:3]
        o = bpy.data.objects.new('l', d)
        scene.collection.objects.link(o)
        o.location = mid + V(at)
        o.rotation_euler = V(at).to_track_quat('Z', 'Y').to_euler()

    light((-3.2, -2.4, 4.6), 300, 2.6, '#ffffff')
    light((4, 1.8, 2.6), 200, 1.4, '#e6f0ff')
    light((1.5, -5, 1), 90, 3.5, '#ffffff')
    world = bpy.data.worlds.new('w')
    scene.world = world
    world.use_nodes = True
    world.node_tree.nodes['Background'].inputs[0].default_value = lin('#9aa3ad')
    world.node_tree.nodes['Background'].inputs[1].default_value = .55
    r = scene.render
    r.engine, r.film_transparent, r.resolution_x, r.resolution_y = 'CYCLES', True, int(size), int(size)
    r.image_settings.file_format, r.image_settings.color_mode = 'PNG', 'RGBA'
    scene.cycles.samples, scene.cycles.device, scene.cycles.use_denoising = int(samples), 'CPU', True
    scene.view_settings.view_transform = 'Standard'
    r.filepath = os.path.join(out, name + '.png')
    bpy.ops.render.render(write_still=True)
    print('made', name, flush=True)
