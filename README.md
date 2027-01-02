# model3d-gpu

Render textured, low-poly scenes to RGBA pixels from a local application.
The renderer keeps geometry and textures on the GPU between frames. Send a
camera update to orbit a scene, upload just the rectangle you painted, or send
only the triangles that moved.

The executable works with any client that speaks the [WebSocket protocol](docs/protocol.md).
AsePoly is one such client. You can build and use the renderer independently,
without installing a host editor.

## Try it

Build this checkout with stable Rust, a native linker and a graphics driver.
On Windows use the MSVC toolchain with the Windows SDK.

The v0.1.0 download uses an older protocol and cannot run the example below.
Build from source until a newer release is published.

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

### What you can send

| Message | What it does | Since |
| --- | --- | --- |
| `MD3W` | Replaces the geometry: triangles, lines and markers | 0.2.1 |
| `MD3S` | The same with lights, shadows, materials and colours for every pixel | 0.3.0 |
| `MD3P` | Changes, adds and takes away triangles, lines, markers and lights of the last geometry | 0.5.0 |
| `MD3T` | Replaces the texture or a rectangle of it | 0.2.1 |
| `MD3F` | Renders a frame and returns its pixels | 0.2.1 |

On a mesh of 21,632 triangles, `MD3W` takes 3.7 MB. Moving 16 vertices with `MD3P` takes about 20 KB and gives
the same image. The [protocol](docs/protocol.md) describes every field.

## Embed in Rust

Add this checkout as a path dependency with `cargo add --path /path/to/asepoly-gpu-renderer`.
Create one `model3d_gpu::Renderer::new()?` per device and a `renderer.client()`
per independent scene. Pass the [same binary requests](docs/protocol.md) to
`client.submit(&bytes)?`. Updates return `None`, and a frame returns
`Some(pixels)` in RGBA order. An error leaves the scene as it was. Rendering waits for readback, so call it off
the UI thread. The [two-client test](tests/smoke.rs) draws without a socket.

## Operation and privacy

The renderer listens on IPv4 loopback only. Each client has its own scene.
The client and renderer exchange separate session credentials. Keep the port
local. The renderer sends the graphics adapter name and pixels to local
clients. It makes no external connections and has no telemetry or updater.
Closing the last client stops the process. To uninstall, stop it and remove
the executable. No service or persistent configuration is installed.

## Development

```sh
cargo test --locked --release
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --check
```

The [Renderer workflow](.github/workflows/renderer.yml) builds and tests the Linux, Windows and
macOS programs. The macOS one holds both Apple silicon and Intel. Linux builds on GitHub use Zig to
link against an old glibc.

## Code signing policy

See the [code signing policy](docs/signing.md) for the current status, review
process and verification steps. Windows releases are currently unsigned.

## License

The renderer is available under the [MIT license](LICENSE).
Keep this license and the [third-party notices](THIRD_PARTY_NOTICES.md)
with redistributed binaries. The license covers the files in this repository.
