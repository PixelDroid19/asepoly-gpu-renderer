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
