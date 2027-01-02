//! Start the renderer, send a triangle and check the returned pixels.

use rand::random;
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

const START_TIMEOUT: Duration = Duration::from_secs(60);

const SIZE: u32 = 64;
const PERSPECTIVE_AND_BOTH_SIDES: u32 = 2 | 16;
const BACKGROUND: u32 = 0xFF33_2211;
const RED: u32 = 0xFF00_00FF;

/// Held by the tests that open a device in this process. The program opens one, and the software adapter of
/// Windows (d3d10warp.dll 10.0.26100) can crash when several of a process draw lit worlds at the same time.
static DEVICE: Mutex<()> = Mutex::new(());

fn only_device() -> MutexGuard<'static, ()> {
    DEVICE
        .lock()
        .unwrap_or_else(|failed_test| failed_test.into_inner())
}

struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn connect(program: &mut Program, url: &str) -> WebSocket<MaybeTlsStream<TcpStream>> {
    let start = Instant::now();
    loop {
        if let Some(status) = program.0.try_wait().unwrap() {
            panic!("the program ended with {status}");
        }
        match tungstenite::connect(url) {
            Ok((socket, _)) => return socket,
            Err(e) => assert!(start.elapsed() < START_TIMEOUT, "cannot connect: {e}"),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn message(words: &[u32]) -> Message {
    Message::binary(
        words
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect::<Vec<u8>>(),
    )
}

fn floats<const N: usize>(values: [f32; N]) -> [u32; N] {
    values.map(f32::to_bits)
}

/// One triangle around the origin, facing the camera, in full light.
fn world(u: f32) -> Message {
    let mut words = vec![0x5733_444D, 1];
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (0.0, 1.0)] {
        words.extend(floats([x, y, 0.0, u, 0.5, 1.0]));
    }
    words.extend([0, 0, 0]); // no lines, no markers
    message(&words)
}

fn red_texture() -> Message {
    message(&[0x5433_444D, 1, 1, 0, 0, 1, 1, RED])
}

/// The view from z = 5 towards the origin.
fn frame() -> Message {
    let mut words = vec![0x4633_444D, SIZE, SIZE];
    words.extend(floats([SIZE as f32, SIZE as f32, 0.05, 0.0]));
    words.extend(floats([1.0, 0.0, 0.0, 5.0]));
    words.extend(floats([0.0, 1.0, 0.0, 2.0 * SIZE as f32]));
    words.extend(floats([0.0, 0.0, 1.0, 0.0]));
    words.extend(floats([0.0, 0.0, 0.0, 0.0]));
    words.extend([BACKGROUND; 4]);
    words.extend([1, 0, PERSPECTIVE_AND_BOTH_SIDES, 1]);
    words.push(0); // no texels to highlight
    message(&words)
}

#[test]
fn draws_a_textured_triangle() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let url = format!("ws://{address}/");
    let client = format!("{:032x}", random::<u128>());
    let server = format!("{:032x}", random::<u128>());
    drop(listener);
    let mut program = Program(
        Command::new(env!("CARGO_BIN_EXE_model3d-gpu"))
            .env(
                "ASEPOLY_SESSION",
                format!("{}:{client}:{server}", address.port()),
            )
            .spawn()
            .unwrap(),
    );

    // Rejected clients must never receive an adapter name or stop the renderer.
    let mut rejected = connect(&mut program, &url);
    assert_eq!(
        rejected.read().unwrap().into_text().unwrap(),
        format!("hello {server}")
    );
    rejected.send(Message::text("session invalid")).unwrap();
    assert!(rejected.read().is_err());

    let mut socket = connect(&mut program, &url);
    assert_eq!(
        socket.read().unwrap().into_text().unwrap(),
        format!("hello {server}")
    );
    socket
        .send(Message::text(format!("session {client}")))
        .unwrap();
    let greeting = socket.read().unwrap().into_text().unwrap();
    let adapter = greeting
        .strip_prefix(&format!("ready {server} "))
        .expect("unexpected renderer");
    println!("ready {adapter}");
    socket.send(Message::text("capabilities")).unwrap();
    let caps = socket.read().unwrap().into_text().unwrap();
    assert_eq!(caps.as_str(), model3d_gpu::capabilities());
    assert!(caps.starts_with("protocol=1 "));
    let mut other = connect(&mut program, &url);
    assert_eq!(
        other.read().unwrap().into_text().unwrap(),
        format!("hello {server}")
    );
    other.send(Message::binary(vec![0; 4])).unwrap();
    assert!(other.read().is_err());

    for part in [world(0.5), red_texture(), frame()] {
        socket.send(part).unwrap();
    }
    let reply = socket.read().unwrap();
    assert!(reply.is_binary(), "{reply}");
    let pixels = reply.into_data();
    assert_eq!(pixels.len() as u32, SIZE * SIZE * 4);
    let pixel = |x: u32, y: u32| {
        let at = ((y * SIZE + x) * 4) as usize;
        u32::from_le_bytes(pixels[at..at + 4].try_into().unwrap())
    };
    assert_eq!(pixel(SIZE / 2, SIZE / 2), RED);
    assert_eq!(pixel(1, 1), BACKGROUND);

    // The program waits for a client that is still connecting when the last one leaves.
    let mut next = connect(&mut program, &url);
    assert_eq!(
        next.read().unwrap().into_text().unwrap(),
        format!("hello {server}")
    );
    socket.close(None).unwrap();
    while socket.read().is_ok() {}
    std::thread::sleep(Duration::from_millis(300));
    next.send(Message::text(format!("session {client}")))
        .unwrap();
    assert!(next
        .read()
        .unwrap()
        .into_text()
        .unwrap()
        .starts_with("ready "));

    next.close(None).unwrap();
    let left = Instant::now();
    while program.0.try_wait().unwrap().is_none() {
        assert!(
            left.elapsed() < Duration::from_secs(5),
            "it goes on without clients"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn embedded_clients_reuse_geometry_and_apply_texture_patches_independently() {
    let _device = only_device();
    let renderer = model3d_gpu::Renderer::new().unwrap();
    let mut a = renderer.client();
    let mut b = renderer.client();
    let green = 0xff00_ff00;
    let patch = message(&[0x5433_444D, 2, 1, 1, 0, 1, 1, RED]);
    let both = message(&[0x5433_444D, 2, 1, 0, 0, 2, 1, RED, green]);
    let center = |client: &mut model3d_gpu::Client<'_>| {
        let pixels = client.submit(&frame().into_data()).unwrap().unwrap();
        let at = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
        u32::from_le_bytes(pixels[at..at + 4].try_into().unwrap())
    };
    for c in [&mut a, &mut b] {
        for msg in [world(0.75), both.clone()] {
            assert!(c.submit(&msg.into_data()).unwrap().is_none());
        }
        assert_eq!(center(c), RED);
        c.submit(&world(1.5).into_data()).unwrap();
        assert_eq!(center(c), green);
    }
    a.submit(&patch.into_data()).unwrap();
    assert_eq!(center(&mut a), RED);
    assert_eq!(center(&mut b), green);
}

#[test]
fn translucent_frames_survive_repeated_draws_and_world_changes() {
    let _device = only_device();
    let renderer = model3d_gpu::Renderer::new().unwrap();
    let mut client = renderer.client();
    let texture = message(&[0x5433_444D, 1, 1, 0, 0, 1, 1, 0x8000_00FF]);
    client.submit(&texture.into_data()).unwrap();
    let mut view = frame().into_data().to_vec();
    view[(3 + 26) * 4] |= 8;
    let triangle = world(0.5).into_data();
    for count in [1u32, 2, 1] {
        let mut geometry = triangle[..4].to_vec();
        geometry.extend(count.to_le_bytes());
        for _ in 0..count {
            geometry.extend_from_slice(&triangle[8..80]);
        }
        geometry.extend_from_slice(&triangle[80..]);
        client.submit(&geometry).unwrap();
        let pixels = client.submit(&view).unwrap().unwrap();
        assert_eq!(pixels, client.submit(&view).unwrap().unwrap());
        let red = pixels[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize];
        assert!(red > 17 && red < 255);
    }
}

/// The triangle of `world` with one light; `towards`: the z of the way to the sun.
fn lit_world(towards: f32, kind: u32, view: u32, material: u32) -> Vec<u8> {
    let mut words = vec![0x5333_444D, 1, 0, 64, 0];
    words.extend(floats([0.25, 0.25, 0.25, 0.0]));
    words.extend(floats([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, towards, 0.0]));
    words.extend(floats([0.5, 0.5, 0.5, 0.0]));
    words.extend([kind, view, 0, 0]);
    words.push(1);
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (0.0, 1.0)] {
        words.extend(floats([x, y, 0.0, 0.5, 0.5, 0.0, 0.0, 1.0]));
        words.extend([u32::MAX, material]);
    }
    words.extend([0, 0, 0]); // no lines, no markers
    message(&words).into_data().to_vec()
}

#[test]
fn lit_worlds_shade_every_pixel_and_refuse_bad_lights() {
    const OPAQUE: u32 = 255 << 8;
    const UNLIT: u32 = 8;
    const NO_MAP: u32 = u32::MAX;
    let _device = only_device();
    let renderer = model3d_gpu::Renderer::new().unwrap();
    let mut client = renderer.client();
    let white = message(&[0x5433_444D, 1, 1, 0, 0, 1, 1, u32::MAX]);
    client.submit(&white.into_data()).unwrap();
    let mut red_of = |world: Vec<u8>| {
        client.submit(&world).unwrap();
        let pixels = client.submit(&frame().into_data()).unwrap().unwrap();
        pixels[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize]
    };
    assert!(red_of(lit_world(1.0, 0, NO_MAP, OPAQUE)).abs_diff(191) <= 1);
    assert!(red_of(lit_world(-1.0, 0, NO_MAP, OPAQUE)).abs_diff(64) <= 1);
    assert_eq!(red_of(lit_world(-1.0, 0, NO_MAP, OPAQUE | UNLIT)), 255);
    for bad in [
        lit_world(f32::NAN, 0, NO_MAP, OPAQUE),
        lit_world(1.0, 3, NO_MAP, OPAQUE),
        lit_world(1.0, 0, 0, OPAQUE), // a map that is not there
    ] {
        assert!(client.submit(&bad).is_err());
    }
}

#[test]
fn clients_draw_lit_worlds_at_the_same_time() {
    const OPAQUE: u32 = 255 << 8;
    const NO_MAP: u32 = u32::MAX;
    let _device = only_device();
    let renderer = model3d_gpu::Renderer::new().unwrap();
    std::thread::scope(|threads| {
        for towards in [1.0, -1.0, 1.0, -1.0] {
            let mut client = renderer.client();
            threads.spawn(move || {
                let white = message(&[0x5433_444D, 1, 1, 0, 0, 1, 1, u32::MAX]);
                client.submit(&white.into_data()).unwrap();
                for _ in 0..20 {
                    let world = lit_world(towards, 0, NO_MAP, OPAQUE);
                    client.submit(&world).unwrap();
                    let pixels = client.submit(&frame().into_data()).unwrap().unwrap();
                    let red = pixels[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize];
                    let expected = if towards > 0.0 { 191 } else { 64 };
                    assert!(red.abs_diff(expected) <= 1, "{red} instead of {expected}");
                }
            });
        }
    });
}

/// Words of an unlit world or of its parts, to send it whole or as a patch of another one.
#[derive(Clone, PartialEq)]
struct Parts {
    triangles: Vec<[u32; 18]>,
    lines: Vec<[u32; 14]>,
    guides: Vec<[u32; 14]>, // over the markers
    markers: Vec<[u32; 5]>,
}

impl Parts {
    /// A sheet of `side` x `side` squares with its edges and its corners.
    fn sheet(side: u32) -> Self {
        let place = |i: u32| i as f32 / side as f32 * 2.0 - 1.0;
        let vertex = |x: u32, y: u32| floats([place(x), place(y), 0.0, 0.5, 0.5, 1.0]);
        let mut parts = Parts {
            triangles: vec![],
            lines: vec![],
            guides: vec![],
            markers: vec![],
        };
        for y in 0..side {
            for x in 0..side {
                let [a, b, c, d] =
                    [(0, 0), (1, 0), (1, 1), (0, 1)].map(|o| vertex(x + o.0, y + o.1));
                for corners in [[a, b, c], [a, c, d]] {
                    parts
                        .triangles
                        .push(std::array::from_fn(|i| corners[i / 6][i % 6]));
                }
                parts.lines.push(line(
                    [place(x), place(y), 0.0],
                    [place(x + 1), place(y), 0.0],
                    0xFF00_FF00,
                ));
                parts
                    .markers
                    .push(marker([place(x), place(y), 0.0], 0xFFFF_0000));
            }
        }
        parts
    }

    fn whole(&self) -> Vec<u8> {
        let mut words = vec![0x5733_444D, self.triangles.len() as u32];
        words.extend(self.triangles.iter().flatten());
        let lines = self.lines.len() as u32;
        words.extend([lines + self.guides.len() as u32, lines]);
        words.extend(self.lines.iter().chain(&self.guides).flatten());
        words.push(self.markers.len() as u32);
        words.extend(self.markers.iter().flatten());
        message(&words).into_data().to_vec()
    }

    /// What takes `before` to these parts; the lines after the first `kept` are sent again.
    fn patch(&self, before: &Self, kept: usize) -> Vec<u8> {
        let mut words = vec![0x5033_444D];
        push_runs(&mut words, &before.triangles, &self.triangles);
        push_runs(&mut words, &before.lines[..kept], &self.lines[..kept]);
        let tail = &self.lines[kept..];
        words.extend([(tail.len() + self.guides.len()) as u32, tail.len() as u32]);
        words.extend(tail.iter().chain(&self.guides).flatten());
        push_runs(&mut words, &before.markers, &self.markers);
        message(&words).into_data().to_vec()
    }
}

fn line(p: [f32; 3], q: [f32; 3], color: u32) -> [u32; 14] {
    let mut words = [0; 14];
    words[..3].copy_from_slice(&floats(p));
    words[3..6].copy_from_slice(&floats(q));
    words[6] = color;
    words[7] = 1; // behind what is in front of it
    words
}

fn marker(p: [f32; 3], color: u32) -> [u32; 5] {
    let [x, y, z] = floats(p);
    [x, y, z, color, 1]
}

fn push_runs<const N: usize>(words: &mut Vec<u32>, before: &[[u32; N]], now: &[[u32; N]]) {
    assert_eq!(before.len(), now.len());
    let changed: Vec<usize> = (0..now.len()).filter(|&i| before[i] != now[i]).collect();
    words.extend([now.len() as u32, changed.len() as u32]);
    words.extend(changed.iter().flat_map(|&i| [i as u32, 1]));
    words.extend(changed.iter().flat_map(|&i| now[i]));
}

/// A frame with markers and lines that can be seen; see `frame`.
fn marked_frame(flags: u32) -> Vec<u8> {
    let mut view = frame().into_data().to_vec();
    view[(3 + 24) * 4] = 4;
    view[(3 + 26) * 4] |= flags as u8;
    view
}

#[test]
fn a_patched_world_looks_like_a_whole_one() {
    const BLEND: u32 = 8;
    let _device = only_device();
    let renderer = model3d_gpu::Renderer::new().unwrap();
    let (mut patched, mut whole) = (renderer.client(), renderer.client());
    let texture = message(&[0x5433_444D, 1, 1, 0, 0, 1, 1, 0x8000_00FF]).into_data();
    let first = Parts::sheet(6);
    for client in [&mut patched, &mut whole] {
        client.submit(&texture).unwrap();
        client.submit(&first.whole()).unwrap();
    }
    let mut steps = vec![];
    let mut now = first.clone();
    // moves a corner far away, so that the depth of the whole scene changes, and back
    for z in [1.5f32, 90.0, 0.25] {
        now.triangles[20][2] = z.to_bits();
        now.triangles[21][2] = (-z).to_bits();
        now.lines[3] = line([-1.0, -1.0, z], [1.0, 1.0, 0.0], RED);
        now.markers[7] = marker([0.2, 0.1, z], RED);
        steps.push((now.clone(), 36));
    }
    now.guides = vec![line([-1.0, 1.0, 1.0], [1.0, -1.0, 1.0], 0xFFFF_FFFF); 3];
    steps.push((now.clone(), 36));
    now.lines.truncate(30);
    now.lines
        .extend([line([-0.5, 0.0, 1.0], [0.5, 0.0, 1.0], RED); 9]);
    steps.push((now.clone(), 30));
    now.guides.clear();
    now.lines.truncate(30);
    steps.push((now.clone(), 30));
    // the lines that were left out come back as they were
    now.lines = first.lines.clone();
    now.lines[3] = steps[0].0.lines[3];
    steps.push((now, 30));
    let mut before = first.clone();
    let mut seen = std::collections::HashSet::new();
    for (i, (step, kept)) in steps.iter().enumerate() {
        patched.submit(&step.patch(&before, *kept)).unwrap();
        whole.submit(&step.whole()).unwrap();
        for flags in [0, BLEND] {
            let view = marked_frame(flags);
            let image = patched.submit(&view).unwrap().unwrap();
            assert!(
                image == whole.submit(&view).unwrap().unwrap(),
                "step {i} differs"
            );
            seen.insert(image);
        }
        before = step.clone();
    }
    assert!(seen.len() > steps.len(), "the steps look alike");

    // A patch that is refused leaves the scene as it was.
    let view = marked_frame(0);
    let image = patched.submit(&view).unwrap().unwrap();
    let mut bad = before.clone();
    bad.triangles.pop();
    let mut shorter = before.clone();
    shorter.triangles.pop();
    assert!(patched.submit(&bad.patch(&shorter, 30)).is_err());
    let mut longer = before.clone();
    longer.lines.extend([line([0.0; 3], [1.0; 3], RED); 9]);
    assert!(patched
        .submit(&longer.patch(&longer, longer.lines.len()))
        .is_err());
    assert!(image == patched.submit(&view).unwrap().unwrap());

    // There is nothing to patch before the first world.
    assert!(renderer
        .client()
        .submit(&before.patch(&before, 30))
        .is_err());

    // A lit world can have other lines, but not other triangles.
    let light = lit_world(1.0, 0, u32::MAX, 255 << 8);
    for client in [&mut patched, &mut whole] {
        client.submit(&light).unwrap();
    }
    let one = Parts {
        triangles: vec![[0; 18]],
        lines: vec![],
        guides: vec![],
        markers: vec![],
    };
    let mut marked = one.clone();
    marked.guides = vec![line([-1.0, 0.0, 1.0], [1.0, 0.0, 1.0], RED)];
    let plain = patched.submit(&view).unwrap().unwrap();
    patched.submit(&marked.patch(&one, 0)).unwrap();
    let mut words = light[..light.len() - 12].to_vec();
    words.extend(message(&[1, 0]).into_data());
    words.extend(message(&marked.guides[0]).into_data());
    words.extend([0; 4]);
    whole.submit(&words).unwrap();
    let image = patched.submit(&view).unwrap().unwrap();
    assert!(image != plain && image == whole.submit(&view).unwrap().unwrap());
    let mut moved = one.clone();
    moved.triangles[0][0] = 1;
    assert!(patched.submit(&moved.patch(&one, 0)).is_err());
}
