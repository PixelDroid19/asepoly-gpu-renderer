# AsePoly GPU Renderer

Render textured, low-poly scenes to RGBA pixels from a local application.
The renderer keeps geometry and textures on the GPU between frames. Send a
camera update to orbit a scene or upload just the rectangle you painted.

The executable works with any client that speaks the [WebSocket protocol](docs/protocol.md).
AsePoly is one such client. You can build and use the renderer independently,
without installing a host editor.

## Try it

Download a [release](https://github.com/PixelDroid19/asepoly-gpu-renderer/releases)
for Windows x64, Linux x64 (glibc 2.31 or later) or macOS (Intel and Apple silicon).
Check the file against the release's SHA256SUMS. On Unix, mark the binary executable
with `chmod +x`. Run it, then connect to `ws://127.0.0.1:47865` within 20 seconds.
There is no window. Your client receives the rendered image over the connection.

For a complete example, install stable Rust, a native linker and a graphics
driver, clone this repository, and run the following from its root. On Windows
use the MSVC toolchain with the Windows SDK. Close any other renderer first.

```sh
cargo test --locked --release --test smoke -- --nocapture
```

The [example client](tests/smoke.rs) starts the executable, sends one red
triangle and checks the centre and background pixels of a 64 × 64 image.
Use `cargo build --locked --release` to build the standalone binary in
`target/release`. Run `cargo test --locked --release` for the full suite.

## Operation and privacy

The renderer listens on IPv4 loopback only. Each client has its own scene.
There is no authentication. Use it on a trusted machine and keep the port
local. The renderer sends the graphics adapter name and pixels to local
clients. It makes no external connections and has no telemetry or updater.
Closing the last client stops the process. To uninstall, stop it and remove
the executable. No service or persistent configuration is installed.

## Code signing policy

See the [code signing policy](docs/signing.md) for the current status, review
process and verification steps. The first Windows release is unsigned.

## License

The renderer is available under the [MIT license](LICENSE).
Keep this license and the [third-party notices](THIRD_PARTY_NOTICES.md)
with redistributed binaries. The license covers the files in this repository.
