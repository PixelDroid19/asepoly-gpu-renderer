//! Start the renderer, send a triangle and check the returned pixels.

use std::net::TcpStream;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

const ADDRESS: &str = "127.0.0.1:47865";
const START_TIMEOUT: Duration = Duration::from_secs(60);

const SIZE: u32 = 64;
const PERSPECTIVE_AND_BOTH_SIDES: u32 = 2 | 16;
const BACKGROUND: u32 = 0xFF33_2211;
const RED: u32 = 0xFF00_00FF;

struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn connect(program: &mut Program) -> WebSocket<MaybeTlsStream<TcpStream>> {
    let start = Instant::now();
    loop {
        if let Some(status) = program.0.try_wait().unwrap() {
            panic!("the program ended with {status}");
        }
        match tungstenite::connect(format!("ws://{ADDRESS}")) {
            Ok((socket, _)) => return socket,
            Err(e) => assert!(start.elapsed() < START_TIMEOUT, "cannot connect: {e}"),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn message(words: &[u32]) -> Message {
    Message::binary(words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>())
}

fn floats<const N: usize>(values: [f32; N]) -> [u32; N] {
    values.map(f32::to_bits)
}

/// One triangle around the origin, facing the camera, in full light.
fn world() -> Message {
    let mut words = vec![0x5733_444D, 1];
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (0.0, 1.0)] {
        words.extend(floats([x, y, 0.0, 0.5, 0.5, 1.0]));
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
    assert!(TcpStream::connect(ADDRESS).is_err(), "another program is using {ADDRESS}: close the 3D view first");
    let mut program = Program(Command::new(env!("CARGO_BIN_EXE_model3d-gpu")).spawn().unwrap());
    let mut socket = connect(&mut program);
    let greeting = socket.read().unwrap().into_text().unwrap();
    assert!(greeting.starts_with("ready "), "{greeting}");
    println!("{greeting}");

    for part in [world(), red_texture(), frame()] {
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
}
