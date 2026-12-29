//! Render low-poly scenes for local WebSocket clients. Each connection has its own
//! scene and texture. The process exits after the last client disconnects or
//! after 20 seconds without a first connection.

// Run without a console window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

use model3d_gpu::Renderer;
mod session;

use session::{Session, MAX_CONNECTIONS};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tungstenite::Message as Packet;

const START_TIMEOUT: Duration = Duration::from_secs(20);

fn main() {
    let session = std::env::var("ASEPOLY_SESSION")
        .or_else(|_| std::env::var("MODEL3D_SESSION"))
        .ok()
        .and_then(|value| Session::parse(&value));
    // Clear both aliases before the GPU driver or any worker threads start.
    std::env::remove_var("ASEPOLY_SESSION");
    std::env::remove_var("MODEL3D_SESSION");
    let Some(session) = session else {
        eprintln!("model3d-gpu: start from a client with MODEL3D_SESSION configured");
        std::process::exit(1);
    };
    let session = Arc::new(session);
    let listener = TcpListener::bind(("127.0.0.1", session.port)).unwrap_or_else(|e| {
        eprintln!("model3d-gpu: cannot bind loopback socket: {e}");
        std::process::exit(3);
    });
    let gpu = match Renderer::new() {
        Ok(gpu) => Arc::new(gpu),
        Err(e) => {
            eprintln!("model3d-gpu: {e}");
            std::process::exit(2);
        }
    };
    eprintln!(
        "model3d-gpu: {} on port {}",
        gpu.adapter_name(),
        session.port
    );

    // Only the accept loop decides when to exit. Pending handshakes get a short grace period.
    let pending = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let served = Arc::new(AtomicBool::new(false));
    if listener.set_nonblocking(true).is_err() {
        return;
    }
    let started = Instant::now();
    let mut empty_since = None;
    loop {
        if active.load(Ordering::SeqCst) > 0 {
            empty_since = None;
        } else if served.load(Ordering::SeqCst) {
            let since = empty_since.get_or_insert_with(Instant::now);
            let grace = if pending.load(Ordering::SeqCst) > 0 {
                Duration::from_secs(3)
            } else {
                Duration::from_millis(500)
            };
            if since.elapsed() >= grace && active.load(Ordering::SeqCst) == 0 {
                return;
            }
        } else if started.elapsed() >= START_TIMEOUT {
            return;
        }
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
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
            if let Ok(socket) = session.connect(stream, gpu.adapter_name()) {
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

fn serve(
    gpu: &Renderer,
    mut ws: tungstenite::WebSocket<session::LocalStream>,
) -> Result<(), String> {
    let mut client = gpu.client();
    loop {
        let data = match ws.read() {
            Ok(Packet::Binary(data)) => data,
            Ok(Packet::Text(text)) if text == "capabilities" => {
                ws.send(Packet::text(model3d_gpu::capabilities()))
                    .map_err(|e| e.to_string())?;
                continue;
            }
            Ok(Packet::Close(_)) => return Ok(()),
            Ok(_) => continue,
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                return Ok(())
            }
            Err(e) => return Err(e.to_string()),
        };
        let reply = match client.submit(&data) {
            Ok(None) => continue,
            Ok(Some(pixels)) => Packet::binary(pixels),
            Err(e) => Packet::text(format!("error {e}")),
        };
        ws.send(reply).map_err(|e| e.to_string())?;
    }
}
