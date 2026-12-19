// pn-view shaders: instanced flat-shaded parts, selection outline, screen-space lines.

struct Globals {
    view_proj: mat4x4<f32>,
    // xyz: eye position (world, mm). w: world units per pixel at unit view depth.
    eye: vec4<f32>,
    // x, y: viewport size in pixels. z: 1 = encode to sRGB in the shader (gamma framebuffer).
    viewport: vec4<f32>,
    // x: selection outline width (px). y: line width scale (pixels per point).
    params: vec4<f32>,
    // x: clip height (world Z, mm). y: 1 = clipping enabled.
    clip: vec4<f32>,
    // Directions *towards* the lights (world space, unit). w: intensity.
    key: vec4<f32>,
    fill: vec4<f32>,
    // Selection accent colour, linear RGB.
    accent: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;

fn encode(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    if (g.viewport.z < 0.5) {
        return x;
    }
    let lo = x * 12.92;
    let hi = 1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, x <= vec3<f32>(0.0031308));
}

// ---------------------------------------------------------------------------------------------
// Parts

struct MeshIn {
    @location(0) pos: vec3<f32>,
    @location(1) m0: vec4<f32>,
    @location(2) m1: vec4<f32>,
    @location(3) m2: vec4<f32>,
    @location(4) m3: vec4<f32>,
    @location(5) color: vec3<f32>,
    @location(6) flags: u32,
};

struct MeshOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) color: vec3<f32>,
    @location(2) @interpolate(flat) flags: u32,
};

@vertex
fn vs_mesh(in: MeshIn) -> MeshOut {
    let model = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3);
    let world = model * vec4<f32>(in.pos, 1.0);
    var out: MeshOut;
    out.pos = g.view_proj * world;
    out.world = world.xyz;
    out.color = in.color;
    out.flags = in.flags;
    return out;
}

struct Shaded {
    color: vec4<f32>,
    // 1 if this fragment is the inside of a part seen through the cut.
    interior: f32,
};

fn shade_part(in: MeshOut, front_facing: bool) -> Shaded {
    // Derivatives first, while control flow is still uniform.
    let dx = dpdx(in.world);
    let dy = dpdy(in.world);

    let clip_on = g.clip.y > 0.5;
    if (clip_on && in.world.z > g.clip.x) {
        discard;
    }

    let selected = (in.flags & 1u) != 0u;
    let hovered = (in.flags & 2u) != 0u;
    let mirrored = (in.flags & 4u) != 0u;

    var base = in.color;
    if (selected) {
        // A lighter version of the part's own colour; the accent outline does the rest.
        base = mix(base, vec3<f32>(1.0), 0.22) + g.accent.rgb * 0.05;
    } else if (hovered) {
        base = base * 1.12 + vec3<f32>(0.015);
    }

    var out: Shaded;
    // With the clip plane on, a back face is the inside of a part seen through the cut:
    // flat and darker, so the cut reads as a solid section.
    if (clip_on && (front_facing == mirrored)) {
        out.color = vec4<f32>(encode(base * 0.30 + vec3<f32>(0.004)), 1.0);
        out.interior = 1.0;
        return out;
    }

    let to_eye = g.eye.xyz - in.world;
    let v = to_eye / max(length(to_eye), 1e-6);
    let c = cross(dx, dy);
    let cl = length(c);
    var n = v;
    if (cl > 0.0) {
        n = c / cl;
    }
    // Flat normal facing the viewer (also makes open or inverted meshes shade sensibly).
    if (dot(n, v) < 0.0) {
        n = -n;
    }

    // Hemisphere ambient (sky above, darker ground bounce below) ...
    let hemi = mix(0.20, 0.40, n.z * 0.5 + 0.5);
    // ... a key light over the viewer's left shoulder and a weak fill from the right ...
    let key = max(dot(n, g.key.xyz), 0.0) * g.key.w;
    let fill = max(dot(n, g.fill.xyz), 0.0) * g.fill.w;
    // ... and a slight view-dependent rim so silhouettes separate from the dark background.
    let ndv = max(dot(n, v), 0.0);
    let rim = pow(1.0 - ndv, 3.0);

    var col = base * (hemi + key + fill);
    col = col + (base * 0.5 + vec3<f32>(0.5)) * rim * 0.10;
    out.color = vec4<f32>(encode(col), 1.0);
    out.interior = 0.0;
    return out;
}

// Used while the clip plane is off: plain colour output, early depth test stays on.
@fragment
fn fs_mesh(in: MeshOut, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
    return shade_part(in, front_facing).color;
}

struct ClipOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// Used while the clip plane is on. A cut interior is pulled a hair towards the viewer, so that
// where the floor of one part lies exactly on the top of another (stacked parts), the section
// shows the part's own interior and not the neighbour through it.
@fragment
fn fs_mesh_clip(in: MeshOut, @builtin(front_facing) front_facing: bool) -> ClipOut {
    let s = shade_part(in, front_facing);
    var out: ClipOut;
    out.color = s.color;
    out.depth = max(in.pos.z - 3.0e-5 * s.interior, 0.0);
    return out;
}

// ---------------------------------------------------------------------------------------------
// Selection outline: the selected instance again, pushed out along its smooth normals by a
// constant number of pixels, back faces only.

struct OutlineIn {
    @location(0) pos: vec3<f32>,
    @location(1) m0: vec4<f32>,
    @location(2) m1: vec4<f32>,
    @location(3) m2: vec4<f32>,
    @location(4) m3: vec4<f32>,
    @location(5) color: vec3<f32>,
    @location(6) flags: u32,
    @location(7) normal: vec3<f32>,
};

struct OutlineOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) world_z: f32,
};

@vertex
fn vs_outline(in: OutlineIn) -> OutlineOut {
    let model = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3);
    let world = model * vec4<f32>(in.pos, 1.0);
    let nw = (model * vec4<f32>(in.normal, 0.0)).xyz;
    let nl = length(nw);
    var n = vec3<f32>(0.0);
    if (nl > 0.0) {
        n = nw / nl;
    }
    let depth = max((g.view_proj * world).w, 0.0);
    let p = world.xyz + n * (g.params.x * g.eye.w * depth);
    var out: OutlineOut;
    out.pos = g.view_proj * vec4<f32>(p, 1.0);
    out.world_z = world.z;
    return out;
}

@fragment
fn fs_outline(in: OutlineOut) -> @location(0) vec4<f32> {
    if (g.clip.y > 0.5 && in.world_z > g.clip.x) {
        discard;
    }
    return vec4<f32>(encode(g.accent.rgb), 1.0);
}

// ---------------------------------------------------------------------------------------------
// Lines: one instance per segment, expanded to a screen-space quad with a feathered edge.

struct LineIn {
    @builtin(vertex_index) vi: u32,
    // xyz: start (world). w: width in pixels.
    @location(0) a: vec4<f32>,
    // xyz: end (world). w: kind (0 = plain, 1 = lies on the clip plane).
    @location(1) b: vec4<f32>,
    @location(2) color: vec4<f32>,
    // Screen-space offsets of the two ends in pixels (x right, y up): xy start, zw end.
    @location(3) off: vec4<f32>,
};

struct LineOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    // x: signed distance from the centre line (px). y: half width (px).
    @location(1) edge: vec2<f32>,
};

@vertex
fn vs_line(in: LineIn) -> LineOut {
    var out: LineOut;
    out.color = in.color;
    out.edge = vec2<f32>(0.0, 1.0);
    // Outside the clip volume: the primitive is culled.
    out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);

    var pa = in.a.xyz;
    var pb = in.b.xyz;
    if (in.b.w > 0.5) {
        if (g.clip.y < 0.5) {
            return out;
        }
        pa.z = g.clip.x;
        pb.z = g.clip.x;
    }
    var ca = g.view_proj * vec4<f32>(pa, 1.0);
    var cb = g.view_proj * vec4<f32>(pb, 1.0);
    // Clip the segment against the near plane (z = 0 in clip space) before the divide.
    if (ca.z < 0.0 && cb.z < 0.0) {
        return out;
    }
    if (ca.z < 0.0) {
        ca = mix(ca, cb, ca.z / (ca.z - cb.z));
    } else if (cb.z < 0.0) {
        cb = mix(cb, ca, cb.z / (cb.z - ca.z));
    }
    if (ca.w < 1e-6 || cb.w < 1e-6) {
        return out;
    }

    let half_vp = g.viewport.xy * 0.5;
    let sa = ca.xy / ca.w * half_vp + in.off.xy * g.params.y;
    let sb = cb.xy / cb.w * half_vp + in.off.zw * g.params.y;
    var dir = sb - sa;
    let dl = length(dir);
    if (dl > 1e-5) {
        dir = dir / dl;
    } else {
        dir = vec2<f32>(1.0, 0.0);
    }
    let nrm = vec2<f32>(-dir.y, dir.x);

    // Two triangles: (a-, a+, b-), (b-, a+, b+).
    let at_b = (in.vi == 2u) || (in.vi == 3u) || (in.vi == 5u);
    let side = select(-1.0, 1.0, (in.vi == 1u) || (in.vi == 4u) || (in.vi == 5u));
    let half_w = in.a.w * 0.5 * g.params.y;
    let reach = half_w + 1.0;
    var s = sa - dir * 0.5;
    var c = ca;
    if (at_b) {
        s = sb + dir * 0.5;
        c = cb;
    }
    s = s + nrm * side * reach;
    // Lines sit a hair behind coplanar surfaces so a part resting on the floor hides the grid.
    let z = c.z + 4.0e-5 * c.w;
    out.pos = vec4<f32>(s / half_vp * c.w, z, c.w);
    out.edge = vec2<f32>(side * reach, half_w);
    return out;
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    let cover = clamp(in.edge.y + 0.5 - abs(in.edge.x), 0.0, 1.0);
    return vec4<f32>(encode(in.color.rgb), in.color.a * cover);
}
