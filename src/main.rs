//! Render low-poly scenes for local WebSocket clients. Each connection has its own
//! scene and texture. The process exits after the last client disconnects or
//! after 20 seconds without a first connection.

// Run without a console window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod gpu;
mod message;
mod scene;

use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tungstenite::Message as Packet;

use gpu::{Gpu, Targets};
use message::Message;
use scene::Scene;

const PORT: u16 = 47865;
const START_TIMEOUT: Duration = Duration::from_secs(20);

fn main() {
    let gpu = match Gpu::new() {
        Ok(gpu) => Arc::new(gpu),
        Err(e) => {
            eprintln!("model3d-gpu: {e}");
            std::process::exit(2);
        }
    };
    let listener = match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("model3d-gpu: cannot listen on port {PORT}: {e}");
            std::process::exit(3);
        }
    };
    eprintln!("model3d-gpu: {} on port {PORT}", gpu.adapter_name);

    let clients = Arc::new(AtomicUsize::new(0));
    let served = Arc::new(AtomicUsize::new(0));
    {
        let served = served.clone();
        std::thread::spawn(move || {
            std::thread::sleep(START_TIMEOUT);
            if served.load(Ordering::SeqCst) == 0 {
                std::process::exit(0);
            }
        });
    }
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        clients.fetch_add(1, Ordering::SeqCst);
        served.fetch_add(1, Ordering::SeqCst);
        let gpu = gpu.clone();
        let clients = clients.clone();
        std::thread::spawn(move || {
            if let Err(e) = serve(&gpu, stream) {
                eprintln!("model3d-gpu: client: {e}");
            }
            if clients.fetch_sub(1, Ordering::SeqCst) == 1 {
                std::process::exit(0);
            }
        });
    }
}

/// Answers one client's messages until it disconnects.
fn serve(gpu: &Gpu, stream: TcpStream) -> Result<(), String> {
    stream.set_nodelay(true).map_err(|e| e.to_string())?;
    let mut ws = tungstenite::accept(stream).map_err(|e| e.to_string())?;
    ws.send(Packet::text(format!("ready {}", gpu.adapter_name))).map_err(|e| e.to_string())?;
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
