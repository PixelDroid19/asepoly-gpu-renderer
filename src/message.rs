//! Request layout: little-endian 32-bit words, the first one says which message it is.
//!
//! World: triangle count, 3 vertices each (x, y, z, u, v, light); line count, how many of them come
//! before the markers, 14 words each (two points, colour, flags, two normals); marker count, 5 words
//! each (point, colour, flags).
//! Lit world: the same with light and material for every pixel. Light count, shadow map count, their
//! side in texels, flags (1: soft shadows), ambient light (r, g, b), 0; the lights and the maps, 16 words
//! each (see `Light` and `View` in shader.wgsl); triangle count, 3 vertices each (x, y, z, u, v, normal,
//! colour, material); then lines and markers as above.
//! Patch: what the last world has now in other places, see `Patch`. Flags (1: the triangles are the ones of a
//! lit world, 2: its lights follow), the lights as above; then the changes of the triangles, of the lines that stay
//! and of the markers, see `Changes`. The lines after the ones that stay go before the markers: count, how many of
//! them are drawn before the markers, records.
//! Texture: its width and height, then x, y, w, h of the part that follows as RGBA texels.
//! Frame: width, height, the uniforms (see `Frame` in shader.wgsl), count and indices of the texels
//! to highlight. It is the only message with an answer: the RGBA pixels.

const WORLD: u32 = 0x5733_444D; // "MD3W"
const LIT_WORLD: u32 = 0x5333_444D; // "MD3S"
const PATCH: u32 = 0x5033_444D; // "MD3P"
const TEXTURE: u32 = 0x5433_444D; // "MD3T"
const FRAME: u32 = 0x4633_444D; // "MD3F"

const PATCH_LIT: u32 = 1;
const PATCH_LIGHTS: u32 = 2;
const POINT: u32 = 1; // the kind of light that looks six ways

pub const MAX_SIZE: u32 = 8192;
// Preserve wide viewports and 4K output while bounding all per-pixel buffers.
pub const MAX_PIXELS: u32 = 4096 * 4096;
pub const UNIFORM_BYTES: usize = 112;
pub const TRIANGLE_BYTES: usize = 72;
pub const LIT_TRIANGLE_BYTES: usize = 120;
pub const MAX_LIGHTS: usize = 8;
pub const MAX_VIEWS: usize = 16;
const MAX_MAP: u32 = 4096;
const RECORD: usize = 64; // of a light or a view
/// Ambient light, counts, lights and views, as the shader reads them.
pub const LIGHTING_BYTES: usize = 32 + RECORD * (MAX_LIGHTS + MAX_VIEWS);
pub const LINE_BYTES: usize = 56;
pub const MARKER_BYTES: usize = 20;

pub enum Message<'a> {
    World(World<'a>),
    Patch(Patch<'a>),
    Texture(TexturePart<'a>),
    Frame(Frame<'a>),
}

/// The lights of a world and the shadow maps they need.
pub struct Lighting {
    pub uniforms: Vec<u8>,
    pub views: u32,
    pub map_size: u32,
}

pub struct World<'a> {
    pub triangles: &'a [u8],
    /// None: each triangle vertex carries its light and nothing else.
    pub lighting: Option<Lighting>,
    pub lines: &'a [u8],
    pub lines_before_markers: u32,
    pub markers: &'a [u8],
}

/// Consecutive records that take the place of `removed` ones, from `first` on in the list as it was.
pub struct Run<'a> {
    pub first: usize,
    pub removed: usize,
    pub records: &'a [u8],
}

/// How a list of records becomes another one. In the message: its new length, run count, first record, removed
/// records and new records of each run, then the new records of all of them.
pub struct Changes<'a> {
    pub total: u32,
    pub runs: Vec<Run<'a>>,
    /// Bytes of a record.
    pub stride: usize,
}

/// What changes in a world that is already here. The lines after the ones of `lines` are all replaced by `tail`.
pub struct Patch<'a> {
    pub lit: bool,
    /// None: the lights are the ones of before.
    pub lighting: Option<Lighting>,
    pub triangles: Changes<'a>,
    pub lines: Changes<'a>,
    pub tail: &'a [u8],
    pub tail_before_markers: u32,
    pub markers: Changes<'a>,
}

impl Run<'_> {
    /// How many records it puts.
    pub fn added(&self, stride: usize) -> usize {
        self.records.len() / stride
    }
}

impl Changes<'_> {
    /// Whether the runs take a list with `len` records to the length that they say. cut: it can also be less,
    /// and what is left out comes after the last run.
    pub fn fit(&self, len: usize, cut: bool) -> bool {
        let (mut removed, mut added) = (0, 0);
        for run in &self.runs {
            removed += run.removed;
            added += run.added(self.stride);
        }
        let end = self.runs.last().map_or(0, |run| run.first + run.removed);
        if end > len {
            return false;
        }
        let (least, total) = (end - removed + added, self.total as usize);
        let most = least + len - end;
        total == most || cut && (least..most).contains(&total)
    }

    /// Whether every record stays where it was.
    pub fn in_place(&self) -> bool {
        self.runs
            .iter()
            .all(|run| run.removed == run.added(self.stride))
    }
}

pub struct TexturePart<'a> {
    pub size: (u32, u32),
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub texels: &'a [u8],
}

pub struct Frame<'a> {
    pub w: u32,
    pub h: u32,
    pub uniforms: &'a [u8],
    pub highlight: Vec<u32>,
}

impl World<'_> {
    /// Bytes of one triangle.
    pub fn stride(&self) -> usize {
        if self.lighting.is_some() {
            LIT_TRIANGLE_BYTES
        } else {
            TRIANGLE_BYTES
        }
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len() / self.stride()
    }
}

impl Frame<'_> {
    pub fn uniform(&self, word: usize) -> u32 {
        word_at(self.uniforms, word)
    }
}

pub fn word_at(data: &[u8], word: usize) -> u32 {
    let at = word * 4;
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

pub fn float_at(data: &[u8], word: usize) -> f32 {
    f32::from_bits(word_at(data, word))
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or("message too short")?;
        let s = &self.data[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(word_at(self.bytes(4)?, 0))
    }

    fn records(&mut self, count: u32, size: usize) -> Result<&'a [u8], String> {
        self.bytes(
            (count as usize)
                .checked_mul(size)
                .ok_or("count too large")?,
        )
    }

    fn size(&mut self, what: &str) -> Result<(u32, u32), String> {
        let (w, h) = (self.u32()?, self.u32()?);
        if w == 0 || h == 0 || w > MAX_SIZE || h > MAX_SIZE || w * h > MAX_PIXELS {
            return Err(format!("bad {what} size {w}x{h}"));
        }
        Ok((w, h))
    }
}

pub fn parse(data: &[u8]) -> Result<Message<'_>, String> {
    let mut r = Reader { data, at: 0 };
    let message = match r.u32()? {
        WORLD => Message::World(parse_world(&mut r, None)?),
        LIT_WORLD => {
            let lighting = parse_lighting(&mut r)?;
            Message::World(parse_world(&mut r, Some(lighting))?)
        }
        PATCH => Message::Patch(parse_patch(&mut r)?),
        TEXTURE => Message::Texture(parse_texture(&mut r)?),
        FRAME => Message::Frame(parse_frame(&mut r)?),
        other => return Err(format!("unknown message {other:#x}")),
    };
    if r.at != data.len() {
        return Err("trailing bytes".into());
    }
    Ok(message)
}

fn parse_lighting(r: &mut Reader) -> Result<Lighting, String> {
    let (lights, views, map_size, flags) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
    if lights as usize > MAX_LIGHTS || views as usize > MAX_VIEWS {
        return Err("too many lights".into());
    }
    if map_size == 0 || map_size > MAX_MAP {
        return Err("bad shadow map size".into());
    }
    let ambient = r.bytes(16)?;
    let light_bytes = r.records(lights, RECORD)?;
    let view_bytes = r.records(views, RECORD)?;
    let maps_exist = |light: &[u8]| {
        let (kind, first) = (word_at(light, 12), word_at(light, 13) as i32);
        let needed = if kind == POINT { 6 } else { 1 };
        kind <= 2 && (first < 0 || first as u32 + needed <= views)
    };
    if !finite(ambient, 4)
        || light_bytes
            .as_chunks::<RECORD>()
            .0
            .iter()
            .any(|l| !finite(l, 12) || !maps_exist(l))
        || view_bytes
            .as_chunks::<RECORD>()
            .0
            .iter()
            .any(|v| !finite(v, 16))
    {
        return Err("invalid lights".into());
    }
    let mut uniforms = Vec::with_capacity(LIGHTING_BYTES);
    uniforms.extend_from_slice(ambient);
    for word in [lights, map_size, flags & 1, 0] {
        uniforms.extend_from_slice(&word.to_le_bytes());
    }
    uniforms.extend_from_slice(light_bytes);
    uniforms.resize(32 + RECORD * MAX_LIGHTS, 0);
    uniforms.extend_from_slice(view_bytes);
    uniforms.resize(LIGHTING_BYTES, 0);
    Ok(Lighting {
        uniforms,
        views,
        map_size,
    })
}

fn finite(bytes: &[u8], words: usize) -> bool {
    (0..words).all(|i| float_at(bytes, i).is_finite())
}

/// Bytes of a triangle and floats at the start of each of its vertices.
fn triangle_layout(lit: bool) -> (usize, usize) {
    if lit {
        (LIT_TRIANGLE_BYTES, 8) // colour and material are not floats
    } else {
        (TRIANGLE_BYTES, 6)
    }
}

/// stride: bytes of a triangle; words: floats at the start of each of its vertices.
fn valid_triangles(data: &[u8], stride: usize, words: usize) -> bool {
    data.chunks_exact(stride / 3).all(|v| finite(v, words))
}

fn valid_lines(data: &[u8]) -> bool {
    let lines = data.as_chunks::<LINE_BYTES>().0;
    lines.iter().all(|l| finite(l, 6) && finite(&l[32..], 6))
}

fn valid_markers(data: &[u8]) -> bool {
    let markers = data.as_chunks::<MARKER_BYTES>().0;
    markers.iter().all(|m| finite(m, 3))
}

fn parse_world<'a>(r: &mut Reader<'a>, lighting: Option<Lighting>) -> Result<World<'a>, String> {
    let n = r.u32()?;
    let (stride, words) = triangle_layout(lighting.is_some());
    let triangles = r.records(n, stride)?;
    let (n, lines_before_markers) = (r.u32()?, r.u32()?);
    if lines_before_markers > n {
        return Err("marker position past the lines".into());
    }
    let lines = r.records(n, LINE_BYTES)?;
    let n = r.u32()?;
    let markers = r.records(n, MARKER_BYTES)?;
    if !valid_triangles(triangles, stride, words) || !valid_lines(lines) || !valid_markers(markers)
    {
        return Err("invalid world coordinates".into());
    }
    Ok(World {
        triangles,
        lighting,
        lines,
        lines_before_markers,
        markers,
    })
}

fn parse_changes<'a>(r: &mut Reader<'a>, stride: usize) -> Result<Changes<'a>, String> {
    let (total, n) = (r.u32()?, r.u32()?);
    let table = r.records(n, 12)?;
    let mut runs = Vec::with_capacity(n as usize);
    let mut free = 0;
    for i in 0..n as usize {
        let [first, removed, added] = [0, 1, 2].map(|word| word_at(table, 3 * i + word));
        if removed == 0 && added == 0 || first < free {
            return Err("empty or repeated run".into());
        }
        free = first.checked_add(removed).ok_or("run too long")?;
        runs.push(Run {
            first: first as usize,
            removed: removed as usize,
            records: r.records(added, stride)?,
        });
    }
    Ok(Changes {
        total,
        runs,
        stride,
    })
}

fn parse_patch<'a>(r: &mut Reader<'a>) -> Result<Patch<'a>, String> {
    let flags = r.u32()?;
    if flags > 3 || flags == PATCH_LIGHTS {
        return Err("unknown patch".into());
    }
    let lit = flags & PATCH_LIT != 0;
    let lighting = (flags & PATCH_LIGHTS != 0)
        .then(|| parse_lighting(r))
        .transpose()?;
    let (stride, words) = triangle_layout(lit);
    let triangles = parse_changes(r, stride)?;
    let lines = parse_changes(r, LINE_BYTES)?;
    let (n, tail_before_markers) = (r.u32()?, r.u32()?);
    if tail_before_markers > n {
        return Err("marker position past the lines".into());
    }
    let tail = r.records(n, LINE_BYTES)?;
    let markers = parse_changes(r, MARKER_BYTES)?;
    let all = |changes: &Changes, valid: &dyn Fn(&[u8]) -> bool| {
        changes.runs.iter().all(|run| valid(run.records))
    };
    if !all(&triangles, &|t| valid_triangles(t, stride, words))
        || !all(&lines, &valid_lines)
        || !valid_lines(tail)
        || !all(&markers, &valid_markers)
    {
        return Err("invalid world coordinates".into());
    }
    Ok(Patch {
        lit,
        lighting,
        triangles,
        lines,
        tail,
        tail_before_markers,
        markers,
    })
}

fn parse_texture<'a>(r: &mut Reader<'a>) -> Result<TexturePart<'a>, String> {
    let size = r.size("texture")?;
    let (x, y) = (r.u32()?, r.u32()?);
    let (w, h) = r.size("texture part")?;
    if x.saturating_add(w) > size.0 || y.saturating_add(h) > size.1 {
        return Err("texture part outside the texture".into());
    }
    let texels = r.records(w * h, 4)?;
    Ok(TexturePart {
        size,
        x,
        y,
        w,
        h,
        texels,
    })
}

fn parse_frame<'a>(r: &mut Reader<'a>) -> Result<Frame<'a>, String> {
    let (w, h) = r.size("frame")?;
    let uniforms = r.bytes(UNIFORM_BYTES)?;
    let n = r.u32()?;
    if n > MAX_PIXELS {
        return Err("too many highlighted texels".into());
    }
    let indices = r.records(n, 4)?;
    if (0..20).any(|i| !float_at(uniforms, i).is_finite())
        || [2, 7, 11].iter().any(|&i| float_at(uniforms, i) <= 0.0)
        || float_at(uniforms, 0) != w as f32
        || float_at(uniforms, 1) != h as f32
        || word_at(uniforms, 24) > 64
        || !(1..=16).contains(&word_at(uniforms, 27))
    {
        return Err("invalid frame parameters".into());
    }
    let highlight = (0..n as usize).map(|i| word_at(indices, i)).collect();
    Ok(Frame {
        w,
        h,
        uniforms,
        highlight,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_what_does_not_add_up() {
        let words = |list: &[u32]| {
            list.iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<u8>>()
        };
        assert!(parse(&[]).is_err());
        assert!(parse(&words(&[TEXTURE, 8192, 8192, 0, 0, 1, 1, 7])).is_err());
        let mut frame = vec![FRAME, 64, 64];
        frame.extend([0; 28]);
        frame[3] = 64f32.to_bits();
        frame[4] = 64f32.to_bits();
        for i in [5, 10, 14] {
            frame[i] = 1f32.to_bits();
        }
        frame[30] = 1;
        frame.push(u32::MAX);
        assert!(parse(&words(&frame)).is_err());
        frame[31] = 0;
        assert!(parse(&words(&frame)).is_ok());
        frame[27] = 65;
        assert!(parse(&words(&frame)).is_err());
        frame[27] = 64;
        assert!(parse(&words(&frame)).is_ok());
        frame[10] = f32::NAN.to_bits();
        assert!(parse(&words(&frame)).is_err());
        assert!(parse(&words(&[1, 2, 3])).is_err());
        assert!(parse(&words(&[WORLD, 1, 0, 0, 0])).is_err());
        assert!(parse(&words(&[WORLD, 0, 0, 1, 0])).is_err());
        let mut lit = vec![LIT_WORLD, 1, 1, 64, 0, 0, 0, 0, 0];
        lit.extend([0; 32]);
        lit.extend([0, 0, 0, 0]);
        assert!(parse(&words(&lit)).is_ok());
        lit[9 + 12] = POINT; // needs six maps and has one
        assert!(parse(&words(&lit)).is_err());
        lit[9 + 13] = u32::MAX; // none
        assert!(parse(&words(&lit)).is_ok());
        lit[1] = 9;
        assert!(parse(&words(&lit)).is_err());
        assert!(parse(&words(&[LIT_WORLD, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])).is_err());
        assert!(parse(&words(&[TEXTURE, 2, 2, 1, 1, 2, 2])).is_err());
        assert!(parse(&words(&[FRAME, 0, 5])).is_err());
        assert!(parse(&words(&[WORLD, 0, 0, 0, 0, 9])).is_err());
        assert!(matches!(
            parse(&words(&[WORLD, 0, 0, 0, 0])),
            Ok(Message::World(_))
        ));
        assert!(matches!(
            parse(&words(&[TEXTURE, 2, 2, 1, 1, 1, 1, 7])),
            Ok(Message::Texture(_))
        ));
    }

    #[test]
    fn refuses_patches_that_do_not_add_up() {
        let words = |list: &[u32]| {
            list.iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<u8>>()
        };
        // two triangles in the place of some, one line after none, two markers in two runs
        let patch = |flags: u32, run: [u32; 3], first: [u32; 3], second: [u32; 3], before: u32| {
            let mut list = vec![PATCH, flags, 4, 1, run[0], run[1], run[2]];
            list.extend([0; 2 * 18]);
            list.extend([0, 0, 1, before]);
            list.extend([0; 14]);
            list.extend([5, 2]);
            list.extend(first.iter().chain(&second));
            list.extend([0; 2 * 5]);
            list
        };
        let good = patch(0, [2, 1, 2], [0, 1, 1], [4, 0, 1], 1);
        let bytes = words(&good);
        let Ok(Message::Patch(parsed)) = parse(&bytes) else {
            panic!("a good patch is refused");
        };
        let triangles = &parsed.triangles;
        assert_eq!((triangles.runs[0].first, triangles.runs[0].removed), (2, 1));
        assert_eq!(triangles.runs[0].added(TRIANGLE_BYTES), 2);
        assert!(!triangles.in_place());
        // three and one more are four; two are too few for the run
        assert_eq!(
            [2, 3, 4, 5].map(|len| triangles.fit(len, false)),
            [false, true, false, false]
        );
        assert_eq!(
            [2, 3, 4, 5].map(|len| triangles.fit(len, true)),
            [false, true, true, true]
        );
        assert_eq!(parsed.markers.runs[1].first, 4);
        for bad in [
            patch(0, [2, 1, 3], [0, 1, 1], [4, 1, 1], 1),
            patch(0, [2, u32::MAX, 2], [0, 1, 1], [4, 1, 1], 1),
            patch(0, [2, 2, 2], [0, 1, 1], [0, 1, 1], 1),
            patch(0, [2, 2, 2], [4, 1, 1], [0, 1, 1], 1),
            patch(0, [2, 2, 2], [0, 0, 0], [3, 2, 2], 1),
            patch(0, [2, 2, 2], [0, 1, 1], [4, 1, 1], 2),
            patch(1, [2, 2, 2], [0, 1, 1], [4, 1, 1], 1), // triangles without normals
            patch(2, [2, 2, 2], [0, 1, 1], [4, 1, 1], 1), // lights for triangles that have none
            patch(4, [2, 2, 2], [0, 1, 1], [4, 1, 1], 1),
        ] {
            assert!(parse(&words(&bad)).is_err());
        }
        for (at, _) in good.iter().enumerate() {
            assert!(parse(&words(&good[..at])).is_err());
        }
        for at in [7, 7 + 36 + 4, good.len() - 5] {
            let mut bad = good.clone();
            bad[at] = f32::NAN.to_bits();
            assert!(parse(&words(&bad)).is_err());
        }
        assert!(parse(&words(&[PATCH, 0, 1, u32::MAX])).is_err());
    }
}
