# model3d-gpu

Render textured, low-poly scenes to RGBA pixels from a local application.
The renderer keeps geometry and textures on the GPU between frames. Send a
camera update to orbit a scene or upload just the rectangle you painted.

The executable works with any client that speaks the [WebSocket protocol](docs/protocol.md).
AsePoly is one such client. You can build and use the renderer independently,
without installing a host editor.

## Try it

Build this checkout with stable Rust, a native linker and a graphics driver.
On Windows use the MSVC toolchain with the Windows SDK.

The older v0.1.0 download uses a different protocol. It cannot run the example
below. Use the source build until a matching release is available.

```sh
cargo build --locked --release
cargo test --locked --release
```

### Draw a triangle from Python

This small client starts the renderer, checks the session, uploads two texels
and saves a red and green triangle to `triangle.png` in the current directory.
It works without an editor or a display window. Use a virtual environment
with Python 3.10 or later. Python is only needed for this example.

```sh
python -m pip install "websockets>=15,<18"
python examples/triangle.py target/release/model3d-gpu
```

On Windows append `.exe` to the executable path. The [Python client](examples/triangle.py)
and [Rust test](tests/smoke.rs) show the same protocol. To render a sequence
of thumbnails, keep the connection open and send a new camera for each view.

## Embed in Rust

Add this checkout as a path dependency with `cargo add --path /path/to/asepoly-gpu-renderer`.
Create one `model3d_gpu::Renderer::new()?` per device and a `renderer.client()`
per independent scene. Pass the [same binary requests](docs/protocol.md) to
`client.submit(&bytes)?`. Updates return `None`, and a frame returns
`Some(pixels)` in RGBA order. Rendering waits for readback, so call it off
the UI thread. The [two-client test](tests/smoke.rs) draws without a socket.

## Operation and privacy

The renderer listens on IPv4 loopback only. Each client has its own scene.
The client and renderer exchange separate session credentials. Keep the port
local. The renderer sends the graphics adapter name and pixels to local
clients. It makes no external connections and has no telemetry or updater.
Closing the last client stops the process. To uninstall, stop it and remove
the executable. No service or persistent configuration is installed.

## Code signing policy

See the [code signing policy](docs/signing.md) for the current status, review
process and verification steps. Windows releases are currently unsigned.

## License

The renderer is available under the [MIT license](LICENSE).
Keep this license and the [third-party notices](THIRD_PARTY_NOTICES.md)
with redistributed binaries. The license covers the files in this repository.
