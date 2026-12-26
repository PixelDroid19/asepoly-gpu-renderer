//! Render low-poly scenes for local WebSocket clients. Each connection has its own
//! scene and texture. The process exits after the last client disconnects or
//! after 20 seconds without a first connection.

// Run without a console window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod gpu;
mod message;
mod scene;
mod session;

use session::{Session, MAX_CONNECTIONS};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tungstenite::Message as Packet;

use gpu::{Gpu, Targets};
use message::Message;
use scene::Scene;

const START_TIMEOUT: Duration = Duration::from_secs(20);

fn main() {
    let session = std::env::var("ASEPOLY_SESSION")
        .ok()
        .and_then(|value| Session::parse(&value));
    let Some(session) = session else {
        eprintln!("model3d-gpu: start from a client with ASEPOLY_SESSION configured");
        std::process::exit(1);
    };
    let session = Arc::new(session);
    let listener = TcpListener::bind(("127.0.0.1", session.port)).unwrap_or_else(|e| {
        eprintln!("model3d-gpu: cannot bind loopback socket: {e}");
        std::process::exit(3);
    });
    let gpu = match Gpu::new() {
        Ok(gpu) => Arc::new(gpu),
        Err(e) => {
            eprintln!("model3d-gpu: {e}");
            std::process::exit(2);
        }
    };
    eprintln!("model3d-gpu: {} on port {}", gpu.adapter_name, session.port);

    let connections = Arc::new(AtomicUsize::new(0));
    let served = Arc::new(AtomicBool::new(false)); // whether some client has proved who it is
    {
        let (connections, served) = (connections.clone(), served.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(START_TIMEOUT);
            if served.load(Ordering::SeqCst) {
                return;
            }
            if connections.load(Ordering::SeqCst) == 0 {
                std::process::exit(0);
            }
        });
    }
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if connections.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
            continue;
        }
        connections.fetch_add(1, Ordering::SeqCst);
        let connections = connections.clone();
        let gpu = gpu.clone();
        let served = served.clone();
        let session = session.clone();
        std::thread::spawn(move || {
            if let Ok(socket) = session.connect(stream, &gpu.adapter_name) {
                served.store(true, Ordering::SeqCst);
                if let Err(e) = serve(&gpu, socket) {
                    eprintln!("model3d-gpu: client: {e}");
                }
            }
            // a client that is still connecting counts too: it has been told that this program is there
            if connections.fetch_sub(1, Ordering::SeqCst) == 1 && served.load(Ordering::SeqCst) {
                std::process::exit(0);
            }
        });
    }
}

fn serve(gpu: &Gpu, mut ws: tungstenite::WebSocket<TcpStream>) -> Result<(), String> {
    let mut scene = Scene::new(&gpu.device);
    let mut targets: Option<Targets> = None;
    loop {
        let data = match ws.read() {
            Ok(Packet::Binary(data)) => data,
            Ok(Packet::Close(_)) => return Ok(()),
            Ok(_) => continue,
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        let reply = match message::parse(&data) {
            Ok(Message::World(world)) => {
                scene.set_world(&gpu.device, &world);
                continue;
            }
            Ok(Message::Texture(part)) => {
                scene.set_texture(&gpu.device, &gpu.queue, &part);
                continue;
            }
            Ok(Message::Frame(frame)) => {
                let fits = targets.take().filter(|t| t.w == frame.w && t.h == frame.h);
                let fits = targets.insert(fits.unwrap_or_else(|| Targets::new(&gpu.device, frame.w, frame.h)));
                Packet::binary(gpu.render(&frame, &mut scene, fits))
            }
            Err(e) => Packet::text(format!("error {e}")),
        };
        ws.send(reply).map_err(|e| e.to_string())?;
    }
}
