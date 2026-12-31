// Draw the checker floor, flat-shaded triangles and depth-tested lines and markers.

struct Frame {
  size: vec2<f32>,
  near: f32,
  range: f32,          // ortho: distances along the view from -range / 2 to range / 2 map to depth 0..1
  right: vec4<f32>,    // w: camera distance
  up: vec4<f32>,       // w: focal length in pixels
  back: vec4<f32>,     // w: depth tolerance of lines, relative
  look_at: vec4<f32>,  // w: depth tolerance of lines, in world units
  colors: vec4<u32>,   // background, floor A, floor B, empty texel
  options: vec4<u32>,  // marker size, highlight colour, flags, line width
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var tex: texture_2d<u32>;
@group(0) @binding(2) var highlight: texture_2d<u32>;

const FLOOR_EXTENT: f32 = 3.0;
const FLAG_PERSP: u32 = 2u;
const FLAG_CUTOUT: u32 = 4u;
const FLAG_BLEND: u32 = 8u;

fn has_flag(flag: u32) -> bool { return (frame.options.z & flag) != 0u; }

fn unpack_rgb(c: u32) -> vec3<f32> {
  return vec3<f32>(f32(c & 255u), f32((c >> 8u) & 255u), f32((c >> 16u) & 255u));
}

fn mix_floor(c: vec3<f32>, d: vec3<f32>, t: f32) -> vec3<f32> {
  return floor(c + (d - c) * t);
}

fn out_color(c: vec3<f32>) -> vec4<f32> {
  return vec4<f32>(c / 255.0, 1.0);
}

// World point in the camera's axes: right, up, and towards the viewer from the point it looks at.
fn to_camera(p: vec3<f32>) -> vec3<f32> {
  let d = p - frame.look_at.xyz;
  return vec3<f32>(dot(d, frame.right.xyz), dot(d, frame.up.xyz), dot(d, frame.back.xyz));
}

// ---- floor -------------------------------------------------------------------------------

@vertex
fn floor_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
  let x = f32(i32(i & 1u) * 4 - 1);
  let y = f32(i32(i >> 1u) * 4 - 1);
  return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn floor_fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
  let bg = out_color(unpack_rgb(frame.colors.x));
  let f = frame.up.w;
  let dist = frame.right.w;
  let xx = (pos.x - frame.size.x * 0.5) / f;
  let yy = -(pos.y - frame.size.y * 0.5) / f;
  let across = frame.right.xyz * xx + frame.up.xyz * yy;
  let back = frame.back.xyz;
  var origin = frame.look_at.xyz + back * dist;
  var dir = across - back;
  if (!has_flag(FLAG_PERSP)) {
    origin = frame.look_at.xyz + across * dist + back * dist * 10.0;
    dir = -back;
  }
  if (dir.y >= -1e-9) { return bg; }
  let t = -origin.y / dir.y;
  if (t <= 0.0) { return bg; }
  let hit = origin.xz + dir.xz * t;
  if (abs(hit.x) >= FLOOR_EXTENT || abs(hit.y) >= FLOOR_EXTENT) { return bg; }
  let cell = floor(hit * 2.0);
  if ((i32(cell.x + cell.y) & 1) == 0) {
    return out_color(unpack_rgb(frame.colors.y));
  }
  return out_color(unpack_rgb(frame.colors.z));
}

// ---- faces -------------------------------------------------------------------------------

struct FaceIn {
  @location(0) pos: vec3<f32>,
  @location(1) uv: vec2<f32>,
  @location(2) light: f32,
}

struct FaceOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) @interpolate(flat) light: f32,
}

// Depth 1 is the nearest; the cleared depth 0 means "no face".
@vertex
fn face_vs(v: FaceIn) -> FaceOut {
  let c = to_camera(v.pos);
  let dist = frame.right.w;
  var o: FaceOut;
  if (has_flag(FLAG_PERSP)) {
    o.pos = vec4<f32>(c.xy * frame.up.w * 2.0 / frame.size, frame.near, dist - c.z);
  } else {
    o.pos = vec4<f32>(c.xy * frame.up.w / dist * 2.0 / frame.size, 0.5 + c.z / frame.range, 1.0);
  }
  o.uv = v.uv;
  o.light = v.light;
  return o;
}

fn texel_at(uv: vec2<f32>) -> vec2<i32> {
  return clamp(vec2<i32>(floor(uv)), vec2<i32>(0), vec2<i32>(textureDimensions(tex)) - 1);
}

fn lit(color: vec3<f32>, light: f32, texel: vec2<i32>) -> vec3<f32> {
  let c = min(floor(color * light), vec3<f32>(255.0));
  if (textureLoad(highlight, texel, 0).r == 0u) { return c; }
  return mix_floor(c, unpack_rgb(frame.options.y), 0.6);
}

struct FacePixel {
  @location(0) color: vec4<f32>,
  @location(1) depth: f32,  // read back by line_fs; depth textures cannot be loaded on OpenGL
}

@fragment
fn face_fs(v: FaceOut) -> FacePixel {
  let texel = texel_at(v.uv);
  let t = textureLoad(tex, texel, 0);
  if (t.a == 0u && has_flag(FLAG_CUTOUT)) { discard; }
  if (t.a < 255u && has_flag(FLAG_BLEND)) { discard; }
  var src = vec3<f32>(t.rgb);
  if (t.a == 0u) { src = unpack_rgb(frame.colors.w); }
  return FacePixel(out_color(lit(src, v.light, texel)), v.pos.z);
}

// The see-through texels, drawn after the solid ones from far to near.
@fragment
fn glass_fs(v: FaceOut) -> @location(0) vec4<f32> {
  let texel = texel_at(v.uv);
  let t = textureLoad(tex, texel, 0);
  if (t.a == 0u || t.a == 255u) { discard; }
  return vec4<f32>(min(floor(vec3<f32>(t.rgb) * v.light), vec3<f32>(255.0)) / 255.0, f32(t.a) / 255.0);
}

// ---- lit faces ----------------------------------------------------------------------------
// Light, colour and material for every pixel. mm3d/lights.lua and mm3d/richfill.lua of AsePoly do the same
// sums on the CPU: change both together.

struct Light {
  position: vec3<f32>,
  range: f32,
  direction: vec3<f32>,  // of a sun: towards it; of a spot: the way it shines
  outer: f32,            // cosines of the cone of a spot
  color: vec3<f32>,
  inner: f32,
  kind: u32,             // 0 sun, 1 point, 2 spot
  view: i32,             // its first shadow map, -1 for none
  pad: vec2<u32>,
}

struct View {
  across: vec4<f32>,     // place on the map, 0..1 from its top left corner (times the depth in perspective)
  down: vec4<f32>,
  depth: vec4<f32>,      // world units along the light
  near: f32,
  far: f32,
  texel: f32,            // what a texel of the map covers (at depth 1 in perspective)
  persp: f32,
}

struct Lighting {
  ambient: vec4<f32>,
  info: vec4<u32>,       // lights, side of the maps, soft shadows
  lights: array<Light, 8>,
  views: array<View, 16>,
}

@group(0) @binding(4) var<uniform> lighting: Lighting;
@group(0) @binding(5) var shadow_maps: texture_2d_array<f32>;

const FLAG_AFFINE: u32 = 32u;
const FLAG_DITHER: u32 = 64u;
const FLAG_VERTEX_LIGHT: u32 = 128u;

const MATERIAL_UNLIT: u32 = 8u;
const MATERIAL_BOTH_SIDES: u32 = 16u;

// How much of light l reaches p, 0..1.
fn reach(l: Light, p: vec3<f32>, n: vec3<f32>) -> f32 {
  var index = l.view;
  if (l.kind == 1u) {
    let d = p - l.position;
    let a = abs(d);
    if (a.x >= a.y && a.x >= a.z) { index += select(1, 0, d.x > 0.0); }
    else if (a.y >= a.z) { index += select(3, 2, d.y > 0.0); }
    else { index += select(5, 4, d.z > 0.0); }
  }
  let view = lighting.views[index];
  let soft = lighting.info.z != 0u;
  var texel = view.texel;
  if (view.persp > 0.0) { texel *= max(view.near, dot(view.depth, vec4<f32>(p, 1.0))); }
  let q = vec4<f32>(p + n * texel * select(1.5, 2.5, soft), 1.0);
  var depth = dot(view.depth, q);
  if (view.persp > 0.0 && depth < view.near) { return 1.0; }
  let size = i32(lighting.info.y);
  let k = f32(size) / select(1.0, depth, view.persp > 0.0);
  let at = vec2<i32>(floor(vec2<f32>(dot(view.across, q), dot(view.down, q)) * k));
  depth -= texel * 0.5;
  let spread = select(0, 1, soft);
  var seen = 0.0;
  for (var j = -spread; j <= spread; j++) {
    for (var i = -spread; i <= spread; i++) {
      let t = at + vec2<i32>(i, j);
      let inside = all(t >= vec2<i32>(0)) && all(t < vec2<i32>(size));
      if (!inside || depth <= textureLoad(shadow_maps, clamp(t, vec2<i32>(0), vec2<i32>(size - 1)), index, 0).r) { seen += 1.0; }
    }
  }
  return seen / select(1.0, 9.0, soft);
}

fn light_at(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
  var sum = lighting.ambient.rgb;
  for (var i = 0u; i < lighting.info.x; i++) {
    let l = lighting.lights[i];
    var towards = l.direction;
    var k = 1.0;
    if (l.kind != 0u) {
      let d = l.position - p;
      let far = max(1e-6, length(d));
      towards = d / far;
      let fade = max(0.0, 1.0 - (far / l.range) * (far / l.range));
      k = fade * fade;
      if (l.kind == 2u) {
        let t = clamp((-dot(towards, l.direction) - l.outer) / max(1e-5, l.inner - l.outer), 0.0, 1.0);
        k *= t * t * (3.0 - 2.0 * t);
      }
    }
    k *= dot(n, towards);
    if (k > 0.0) {
      if (l.view >= 0) { k *= reach(l, p, n); }
      sum += l.color * k;
    }
  }
  return sum;
}

struct LitIn {
  @location(0) pos: vec3<f32>,
  @location(1) uv: vec2<f32>,
  @location(2) normal: vec3<f32>,
  @location(3) color: vec4<f32>,
  @location(4) material: u32,  // bits 0-2 blend, 3 unlit, 4 both sides, 8-15 opacity
}

struct LitOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) @interpolate(linear) uv_flat: vec2<f32>,
  @location(2) world: vec3<f32>,
  @location(3) normal: vec3<f32>,
  @location(4) color: vec3<f32>,
  @location(5) @interpolate(linear) color_flat: vec3<f32>,
  @location(6) @interpolate(linear) light: vec3<f32>,
  @location(7) @interpolate(flat) material: u32,
}

@vertex
fn lit_vs(v: LitIn) -> LitOut {
  let c = to_camera(v.pos);
  let dist = frame.right.w;
  var o: LitOut;
  if (has_flag(FLAG_PERSP)) {
    o.pos = vec4<f32>(c.xy * frame.up.w * 2.0 / frame.size, frame.near, dist - c.z);
  } else {
    o.pos = vec4<f32>(c.xy * frame.up.w / dist * 2.0 / frame.size, 0.5 + c.z / frame.range, 1.0);
  }
  let snap = f32((frame.options.z >> 16u) & 255u);
  if (snap > 0.0 && o.pos.w >= frame.near) {
    let at = vec2<f32>(0.5 + 0.5 * o.pos.x / o.pos.w, 0.5 - 0.5 * o.pos.y / o.pos.w) * frame.size;
    let on = floor(at / snap + 0.5) * snap / frame.size;
    o.pos = vec4<f32>((on.x * 2.0 - 1.0) * o.pos.w, (1.0 - on.y * 2.0) * o.pos.w, o.pos.zw);
  }
  o.uv = v.uv;
  o.uv_flat = v.uv;
  o.world = v.pos;
  o.normal = v.normal;
  o.color = v.color.rgb;
  o.color_flat = v.color.rgb;
  o.material = v.material;
  o.light = vec3<f32>(1.0);
  if (has_flag(FLAG_VERTEX_LIGHT) && (v.material & MATERIAL_UNLIT) == 0u) { o.light = light_at(v.pos, v.normal); }
  return o;
}

fn reduced(c: vec3<f32>, bits: u32) -> vec3<f32> {
  let step = exp2(8.0 - f32(bits));
  return floor(floor(clamp(c, vec3<f32>(0.0), vec3<f32>(255.0)) / step) * 255.0 / (exp2(f32(bits)) - 1.0) + 0.5);
}

// The ordered pattern of the PlayStation.
fn dither(at: vec2<f32>, bits: u32) -> f32 {
  var pattern = array<f32, 16>(-4.0, 0.0, -3.0, 1.0, 2.0, -2.0, 3.0, -1.0, -3.0, 1.0, -4.0, 0.0, 3.0, -1.0, 2.0, -2.0);
  let p = vec2<u32>(at) & vec2<u32>(3u);
  return pattern[p.y * 4u + p.x] * exp2(5.0 - f32(bits));
}

struct Shaded {
  color: vec3<f32>,  // 0..255
  alpha: f32,        // of the texel times the opacity
  solid: bool,
  texel: vec2<i32>,
}

// Discards what this side of the face does not show.
fn shaded(v: LitOut, front: bool) -> Shaded {
  if (!front && (v.material & MATERIAL_BOTH_SIDES) == 0u && !has_flag(16u)) { discard; }
  let affine = has_flag(FLAG_AFFINE);
  var o: Shaded;
  o.texel = texel_at(select(v.uv, v.uv_flat, affine));
  let t = textureLoad(tex, o.texel, 0);
  let blend = v.material & 7u;
  let opacity = f32((v.material >> 8u) & 255u) / 255.0;
  let plain = blend == 0u && opacity == 1.0;
  if (t.a == 0u && (!plain || has_flag(FLAG_CUTOUT) || has_flag(FLAG_BLEND))) { discard; }
  o.solid = plain && !has_flag(FLAG_BLEND) || t.a == 255u && opacity == 1.0 && blend <= 1u;
  o.alpha = f32(t.a) / 255.0 * opacity;
  var c = vec3<f32>(t.rgb);
  if (t.a == 0u) { c = unpack_rgb(frame.colors.w); }
  let bits = (frame.options.z >> 12u) & 15u;
  if (bits > 0u) { c = reduced(c, bits); }
  c *= select(v.color, v.color_flat, affine);
  if (has_flag(FLAG_VERTEX_LIGHT)) {
    c *= v.light;
  } else if ((v.material & MATERIAL_UNLIT) == 0u) {
    let len = length(v.normal);
    c *= light_at(v.world, select(v.normal, v.normal / len, len > 1e-9));
  }
  // a hair above, or a product that is exact on the CPU can fall one step short here
  c = min(floor(c + 0.001), vec3<f32>(255.0));
  if (bits > 0u) { c = reduced(floor(c + select(0.0, dither(v.pos.xy, bits), has_flag(FLAG_DITHER))), bits); }
  o.color = c;
  return o;
}

fn marked(c: vec3<f32>, texel: vec2<i32>) -> vec3<f32> {
  if (textureLoad(highlight, texel, 0).r == 0u) { return c; }
  return mix_floor(c, unpack_rgb(frame.options.y), 0.6);
}

@fragment
fn lit_fs(v: LitOut, @builtin(front_facing) front: bool) -> FacePixel {
  let s = shaded(v, front);
  if (!s.solid) { discard; }
  return FacePixel(out_color(marked(s.color, s.texel)), v.pos.z);
}

// What a material adds to the blending of its pipeline.
fn covering(s: Shaded, material: u32) -> vec4<f32> {
  if ((material & 7u) == 3u) { return vec4<f32>(1.0 + (s.color / 255.0 - 1.0) * s.alpha, s.alpha); }
  return vec4<f32>(s.color / 255.0, s.alpha);
}

@fragment
fn lit_glass_fs(v: LitOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
  let s = shaded(v, front);
  if (s.solid) { discard; }
  return covering(s, v.material);
}

// Solid and see-through at once, for triangles drawn from far to near without comparing depths.
@fragment
fn lit_ordered_fs(v: LitOut, @builtin(front_facing) front: bool) -> FacePixel {
  let s = shaded(v, front);
  if (s.solid) { return FacePixel(out_color(marked(s.color, s.texel)), v.pos.z); }
  return FacePixel(covering(s, v.material), v.pos.z);
}

struct CasterOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) depth: f32,
  @location(2) @interpolate(flat) material: u32,
}

@vertex
fn shadow_vs(v: LitIn, @builtin(instance_index) index: u32) -> CasterOut {
  let view = lighting.views[index];
  let p = vec4<f32>(v.pos, 1.0);
  let depth = dot(view.depth, p);
  let w = select(1.0, depth, view.persp > 0.0);
  var z = (depth - view.near) / (view.far - view.near);
  if (view.persp > 0.0) { z = view.far / (view.far - view.near) * (depth - view.near); }
  var o: CasterOut;
  o.pos = vec4<f32>(2.0 * dot(view.across, p) - w, w - 2.0 * dot(view.down, p), z, w);
  o.uv = v.uv;
  o.depth = depth;
  o.material = v.material;
  return o;
}

@fragment
fn shadow_fs(v: CasterOut) -> @location(0) vec4<f32> {
  if ((v.material & 7u) != 0u || ((v.material >> 8u) & 255u) < 255u) { discard; }
  let a = textureLoad(tex, texel_at(v.uv), 0).a;
  if (has_flag(FLAG_CUTOUT) && a == 0u || has_flag(FLAG_BLEND) && a < 128u) { discard; }
  return vec4<f32>(v.depth, 0.0, 0.0, 1.0);
}

// ---- lines and markers -------------------------------------------------------------------

@group(0) @binding(3) var face_depth: texture_2d<f32>;

const LINE_DEPTH_TEST: u32 = 1u;
const LINE_DASHED: u32 = 2u;
const LINE_SILHOUETTE: u32 = 4u;

struct LineIn {
  @location(0) a: vec3<f32>,
  @location(1) b: vec3<f32>,
  @location(2) color: u32,
  @location(3) flags: u32,
  @location(4) normal_a: vec3<f32>,  // of the faces beside a silhouette line
  @location(5) normal_b: vec3<f32>,
}

struct LineOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) @interpolate(linear) depth: f32,
  @location(1) @interpolate(linear) along: f32,  // pixels from the line's start, for dashes
  @location(2) @interpolate(flat) color: u32,
  @location(3) @interpolate(flat) flags: u32,
}

// Pixel position and depth of a point in camera axes, in front of the near plane.
fn to_pixel(c: vec3<f32>) -> vec3<f32> {
  let dist = frame.right.w;
  if (has_flag(FLAG_PERSP)) {
    let inv = 1.0 / (dist - c.z);
    return vec3<f32>(frame.size.x * 0.5 + c.x * frame.up.w * inv, frame.size.y * 0.5 - c.y * frame.up.w * inv, frame.near * inv);
  }
  let scale = frame.up.w / dist;
  return vec3<f32>(frame.size.x * 0.5 + c.x * scale, frame.size.y * 0.5 - c.y * scale, 0.5 + c.z / frame.range);
}

fn pixel_to_clip(p: vec2<f32>) -> vec4<f32> {
  return vec4<f32>(p.x / frame.size.x * 2.0 - 1.0, 1.0 - p.y / frame.size.y * 2.0, 0.5, 1.0);
}

const OFF_SCREEN: vec4<f32> = vec4<f32>(2.0, 2.0, 0.5, 1.0);

fn is_silhouette(l: LineIn) -> bool {
  var view = frame.back.xyz;
  if (has_flag(FLAG_PERSP)) { view = frame.look_at.xyz + view * frame.right.w - l.a; }
  return dot(l.normal_a, view) * dot(l.normal_b, view) < 0.0;
}

// Two vertices per pixel of line width: the line again, moved one pixel to the side.
@vertex
fn line_vs(l: LineIn, @builtin(vertex_index) i: u32) -> LineOut {
  var o: LineOut;
  o.pos = OFF_SCREEN;
  o.color = l.color;
  o.flags = l.flags;
  if ((l.flags & LINE_SILHOUETTE) != 0u && !is_silhouette(l)) { return o; }
  var a = to_camera(l.a);
  var b = to_camera(l.b);
  if (has_flag(FLAG_PERSP)) {
    let limit = frame.right.w - frame.near * 1.001;
    if (a.z > limit && b.z > limit) { return o; }
    if (a.z > limit) { a = mix(a, b, (a.z - limit) / (a.z - b.z)); }
    if (b.z > limit) { b = mix(b, a, (b.z - limit) / (b.z - a.z)); }
  }
  let from_px = to_pixel(a);
  let to_px = to_pixel(b);
  let span = abs(to_px.xy - from_px.xy);
  let side = f32(i / 2u) - floor((f32(frame.options.w) - 1.0) / 2.0);
  let shift = select(vec2<f32>(side, 0.0), vec2<f32>(0.0, side), span.x >= span.y);
  let p = select(from_px, to_px, (i & 1u) == 1u);
  o.pos = pixel_to_clip(p.xy + shift);
  o.depth = p.z;
  o.along = select(0.0, max(1.0, floor(max(span.x, span.y) + 0.5)), (i & 1u) == 1u);
  return o;
}

struct MarkerIn {
  @location(0) pos: vec3<f32>,
  @location(1) color: u32,
  @location(2) flags: u32,
}

// A square of whole pixels, so every GPU covers the same ones.
@vertex
fn marker_vs(m: MarkerIn, @builtin(vertex_index) i: u32) -> LineOut {
  var o: LineOut;
  o.pos = OFF_SCREEN;
  o.color = m.color;
  o.flags = m.flags;
  let c = to_camera(m.pos);
  if (has_flag(FLAG_PERSP) && c.z > frame.right.w - frame.near) { return o; }
  let p = to_pixel(c);
  let size = f32(frame.options.x);
  let corner = vec2<f32>(f32((0x16u >> i) & 1u), f32((0x34u >> i) & 1u));
  o.pos = pixel_to_clip(floor(p.xy) - floor(size / 2.0) + corner * size);
  o.depth = p.z;
  return o;
}

@fragment
fn line_fs(v: LineOut) -> @location(0) vec4<f32> {
  if ((v.flags & LINE_DASHED) != 0u && (u32(floor(v.along + 0.5)) / frame.options.w) % 4u >= 2u) { discard; }
  if ((v.flags & LINE_DEPTH_TEST) != 0u) {
    let z = textureLoad(face_depth, vec2<i32>(floor(v.pos.xy)), 0).r;
    let tolerance = v.depth * frame.back.w + frame.look_at.w / frame.range;
    if (z > 0.0 && v.depth < z - tolerance) { discard; }
  }
  return out_color(unpack_rgb(v.color));
}
