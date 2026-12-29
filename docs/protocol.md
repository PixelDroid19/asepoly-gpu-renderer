# Local rendering protocol

For versions 0.2.1 through 0.2.3, select a free local port above 1023 and generate two
independent random 128-bit values encoded as 32 lowercase hex digits each.
Set `MODEL3D_SESSION` in the child environment to `port:client:server` for
0.2.2. Clients that also target 0.2.1 can set `ASEPOLY_SESSION` instead.
The latter takes precedence if both are present.
Keep credentials private and rotate them for each launch. Connect within
20 seconds to `ws://127.0.0.1:port/` with no Origin or the matching ws origin.
Verify the first text message is `hello <server>` before sending anything.
Send text `session <client>` immediately. In 0.2.2 the two-second deadline includes the HTTP handshake. Verify the response
`ready <server> <adapter>` before sending any scene data. Disconnect on
mismatch. The names in angle brackets represent the corresponding values.
Up to eight connections share a process. Each frame or texture is limited
to 16,777,216 pixels and each message to 64 MiB plus 128 header bytes. Local processes able to
inspect the host environment are outside this trust boundary.

With a known 0.2.2 or newer executable, optionally send the text message
`capabilities` after authentication. The response is a space-separated list
of key/value pairs, for example
`protocol=1 version=0.2.2 max_side=8192 max_pixels=16777216 max_message=67108992 patches=1`.
Older versions ignore text after authentication, so skip this query for
legacy clients or when the executable version is unknown.

In 0.2.2 the renderer budgets 1 GiB across clients on one device for estimated
geometry, textures, rendering and readback. Driver and network allocations and
temporary copies are extra. A request over budget returns a text error before
replacing the previous resource. Retry with smaller resources or close an
unused scene. This is an admission check, not a guarantee of available VRAM.

Send one binary WebSocket
message per request. The renderer reports malformed packets as text beginning
with `error `. The [Rust client](../tests/smoke.rs) shows the complete exchange.

Every word is little-endian, either an unsigned 32-bit integer or an IEEE 754
32-bit float. Colours use RGBA byte order, with red in the low byte. Dimensions
are integers in 1–8192 subject to device memory and WebSocket message limits.
The four-byte ASCII labels below are the first four bytes of each request.

## MD3W — replace geometry

Send these fields in order. Each count is one unsigned word. Empty lists
still need a count.

1. Triangle count, then three vertices per triangle. Each vertex has six floats
   `x y z u v light`. UVs are in texels, measured from the top left. The centre of pixel (i, j) is (i + 0.5, j + 0.5). Multiply normalized UVs by the texture dimensions before sending them. Use the same light on each vertex of
   a face for flat shading.
2. Line count and the number of lines drawn before markers, then the lines.
   Each line has two XYZ endpoints (six floats), colour and flags (two words),
   then the adjacent face normals (six floats).
3. Marker count, then markers. Each record has XYZ (three floats), colour and flags.

Line flags are depth test (1), dashed (2) and silhouette (4). Set unused fields
to zero. Success produces no response.

## MD3T — update texture

Send the full texture width and height, then the patch's x, y, width and height
in pixels. Follow with tightly packed RGBA bytes in row order. Start with a
full image and use patches for subsequent updates. Resizing replaces the
texture. Success produces no response.

## MD3F — render a frame

Send width and height, then the following 28 words in order.

| Words | Type | Data |
| --- | --- | --- |
| 0–3 | float | Width, height, near plane, reserved (send 0, the renderer computes the depth range) |
| 4–7 | float | Camera right XYZ, camera distance |
| 8–11 | float | Camera up XYZ, focal length in pixels |
| 12–15 | float | Camera back XYZ, relative depth tolerance |
| 16–19 | float | Look-at position XYZ, absolute depth tolerance |
| 20–23 | unsigned | Background, first floor colour, second floor colour, empty texel colour |
| 24–27 | unsigned | Marker size (0–64 pixels), highlight colour, feature flags, line width |

Combine floor (1), perspective (2), alpha cutout (4), alpha blending (8)
and double-sided faces (16) as needed. Use an integer line width from 1 to 16.
Finish with a count and that many unsigned texel indices to highlight
(`y * texture_width + x`). Send zero to clear the selection.

The binary response contains exactly `width * height * 4` RGBA bytes, with
no header or row padding. Wait for the response before requesting the next
frame. Reuse the connection to keep the current texture and geometry.
