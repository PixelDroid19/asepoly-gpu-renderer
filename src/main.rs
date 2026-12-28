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
use std::time::{Duration, Instant};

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

    // Only the accept loop decides when to exit. A pending handshake keeps the listener alive.
    let pending = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let served = Arc::new(AtomicBool::new(false));
    if listener.set_nonblocking(true).is_err() {
        return;
    }
    let started = Instant::now();
    let mut idle = started;
    loop {
        if !served.load(Ordering::SeqCst) && started.elapsed() >= START_TIMEOUT {
            return;
        }
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if pending.load(Ordering::SeqCst) + active.load(Ordering::SeqCst) > 0 {
                    idle = Instant::now();
                } else if served.load(Ordering::SeqCst)
                    && idle.elapsed() >= Duration::from_millis(500)
                {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        idle = Instant::now();
        if pending.load(Ordering::SeqCst) >= 16 || stream.set_nonblocking(false).is_err() {
            continue;
        }
        let (pending, active, served) = (pending.clone(), active.clone(), served.clone());
        let (gpu, session) = (gpu.clone(), session.clone());
        pending.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            struct Slot(Arc<AtomicUsize>);
            impl Drop for Slot {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::SeqCst);
                }
            }
            let connecting = Slot(pending);
            if let Ok(socket) = session.connect(stream, &gpu.adapter_name) {
                let count = active.fetch_add(1, Ordering::SeqCst);
                let _connected = Slot(active);
                drop(connecting);
                if count >= MAX_CONNECTIONS {
                    return;
                }
                served.store(true, Ordering::SeqCst);
                if let Err(e) = serve(&gpu, socket) {
                    eprintln!("model3d-gpu: client: {e}");
                }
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
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                return Ok(())
            }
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
                let fits = targets
                    .insert(fits.unwrap_or_else(|| Targets::new(&gpu.device, frame.w, frame.h)));
                Packet::binary(gpu.render(&frame, &mut scene, fits)?)
            }
            Err(e) => Packet::text(format!("error {e}")),
        };
        ws.send(reply).map_err(|e| e.to_string())?;
    }
}
