"""Render a two-colour triangle without a host editor. See README for setup."""
import os
from pathlib import Path
import secrets
import socket
import struct
import subprocess
import sys
import time
import zlib

from websockets.sync.client import connect


def words(*values):
    return struct.pack(f"<{len(values)}I", *values)


def floats(*values):
    return struct.pack(f"<{len(values)}f", *values)


def png_chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))


def save_png(path, pixels, side):
    stride = side * 4
    if not isinstance(pixels, bytes) or len(pixels) != stride * side:
        raise ValueError("Unexpected RGBA frame")
    rows = b"".join(b"\0" + pixels[i:i + stride] for i in range(0, len(pixels), stride))
    header = struct.pack(">IIBBBBB", side, side, 8, 6, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + png_chunk(b"IHDR", header)
                     + png_chunk(b"IDAT", zlib.compress(rows)) + png_chunk(b"IEND", b""))


def render(ws):
    side = 256
    red, green = 0xff0000ff, 0xff00ff00
    ws.send(b"MD3T" + words(2, 1, 0, 0, 2, 1, red, green))
    frame = (b"MD3F" + words(side, side) +
             floats(side, side, .05, 0, 1, 0, 0, 5, 0, 1, 0, side * 2,
                    0, 0, 1, 0, 0, 0, 0, 0) + words(0xff322821, 0, 0, 0, 1, 0, 18, 1, 0))
    # Sample both sides of the texel boundary before drawing the whole triangle.
    for u, expected in ((.25, red), (.75, red), (1.5, green), (None, None)):
        verts = [(-1, -1, 0), (1, -1, 2), (0, 1, 1)]
        triangle = b"".join(floats(x, y, 0, tx if u is None else u, .5, 1) for x, y, tx in verts)
        ws.send(b"MD3W" + words(1) + triangle + words(0, 0, 0))
        ws.send(frame)
        pixels = ws.recv(timeout=12)
        if expected is not None:
            center = struct.unpack_from("<I", pixels, (side * side // 2 + side // 2) * 4)[0]
            if center != expected:
                raise ValueError(f"Unexpected colour for u={u}")
        else:
            save_png(Path("triangle.png"), pixels, side)


def main(binary):
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    client, server = secrets.token_hex(16), secrets.token_hex(16)
    env = dict(os.environ, ASEPOLY_SESSION=f"{port}:{client}:{server}")
    process = subprocess.Popen([str(Path(binary).resolve(strict=True))], env=env)
    try:
        deadline = time.monotonic() + 18
        while True:
            try:
                sock = connect(f"ws://127.0.0.1:{port}/", proxy=None, compression=None, open_timeout=10)
                break
            except ConnectionRefusedError:
                if process.poll() is not None or time.monotonic() > deadline:
                    raise
                time.sleep(.1)
        with sock as ws:
            if ws.recv(timeout=3) != "hello " + server:
                raise ValueError("Unexpected renderer")
            ws.send("session " + client)
            reply = ws.recv(timeout=3)
            if not isinstance(reply, str) or not reply.startswith("ready " + server + " "):
                raise ValueError("Session rejected")
            render(ws)
        print("Verified UV coordinates. Saved triangle.png")
    finally:
        try:
            process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            process.terminate()
            process.wait(timeout=5)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Usage: python triangle.py PATH_TO_RENDERER")
    main(sys.argv[1])
