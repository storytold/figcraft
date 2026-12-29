"""Prepare Trunk's staged site for static hosts with a per-file upload limit."""

import base64
import gzip
import hashlib
from pathlib import Path
import re
import sys


def package_site(site: Path, limit: int) -> None:
    modules = list(site.glob("figcraft-web-*_bg.wasm"))
    if len(modules) != 1:
        raise ValueError(f"expected one FigCraft wasm module in {site}, found {len(modules)}")
    wasm = modules[0]
    index = site / "index.html"
    html = index.read_text(encoding="utf-8")
    url = f"./{wasm.name}"
    argument = f"module_or_path: '{url}'"
    preload = re.compile(r'<link\b[^>]*href="' + re.escape(url) + r'"[^>]*>')
    if html.count(argument) != 1 or len(preload.findall(html)) != 1:
        raise ValueError("unexpected Trunk preload or wasm initialization in index.html")

    # A neutral suffix keeps static hosts from applying Content-Encoding automatically.
    # Hash the delivered bytes, including when wasm-opt runs after Trunk.
    payload = gzip.compress(wasm.read_bytes(), compresslevel=9, mtime=0)
    digest = hashlib.sha384(payload)
    integrity = "sha384-" + base64.b64encode(digest.digest()).decode("ascii")
    packed = site / f"figcraft-web-{digest.hexdigest()[:16]}_bg.wasm.bin"
    href = f"./{packed.name}"
    link = f'<link rel="preload" href="{href}" crossorigin="anonymous" integrity="{integrity}" as="fetch">'
    # Keep Trunk's bindings and startup event. Give wasm-bindgen a streaming Response
    # with the wasm MIME type even on a plain file server.
    response = (
        f"new Response((await fetch('{href}', {{integrity: '{integrity}'}})).body"
        ".pipeThrough(new DecompressionStream('gzip')), {headers: {'Content-Type': 'application/wasm'}})"
    )
    html = preload.sub(link, html).replace(argument, f"module_or_path: {response}")
    if url in html:
        raise ValueError(f"unhandled reference to {url} in index.html")
    print(f"{wasm.name}: {wasm.stat().st_size} bytes, {len(payload)} bytes packaged")
    packed.write_bytes(payload)
    index.write_text(html, encoding="utf-8")
    wasm.unlink()

    for file in site.rglob("*"):
        if file.is_file() and file.stat().st_size > limit:
            raise ValueError(f"{file.relative_to(site)} is over the {limit}-byte limit")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: run package_site.py MAX_BYTES from the staged site")
    try:
        package_site(Path.cwd(), int(sys.argv[1]))
    except (ValueError, OSError) as error:
        sys.exit(f"error: {error}")
