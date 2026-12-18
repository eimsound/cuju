"""Helpers shared by the headless Chromium E2E suites (`e2e_chromium.py`)."""

from __future__ import annotations

import contextlib
import functools
import glob
import http.server
import os
import pathlib
import queue
import re
import socket
import socketserver
import subprocess
import threading
import time
from typing import Iterator

from playwright.sync_api import Browser, Page, Playwright

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
CUJU_BINARY = REPO_ROOT / "native" / "target" / "debug" / "cuju"


class StaticSpaHandler(http.server.SimpleHTTPRequestHandler):
    """Static HTTP handler with exact Web/Wasm MIME types and SPA fallback."""

    extensions_map = {
        **http.server.SimpleHTTPRequestHandler.extensions_map,
        ".wasm": "application/wasm",
        ".js": "text/javascript; charset=utf-8",
        ".mjs": "text/javascript; charset=utf-8",
        ".html": "text/html; charset=utf-8",
        ".css": "text/css; charset=utf-8",
        ".json": "application/json; charset=utf-8",
        ".svg": "image/svg+xml",
        ".png": "image/png",
        ".woff2": "font/woff2",
        ".woff": "font/woff",
        ".ttf": "font/ttf",
    }

    def log_message(self, format: str, *arguments: object) -> None:
        # Silence noisy per-request HTTP logs during tests
        return

    def do_GET(self) -> None:
        path_only = self.path.split("?", 1)[0].split("#", 1)[0]
        local = pathlib.Path(self.translate_path(path_only))
        if not local.exists() and path_only == "/favicon.ico":
            self.send_response(204)
            self.end_headers()
            return
        if not local.exists() and not pathlib.Path(path_only).suffix:
            self.path = "/index.html"
        super().do_GET()


class ReusableThreadingHTTPServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True


@contextlib.contextmanager
def serve_directory(root: pathlib.Path) -> Iterator[str]:
    handler = functools.partial(StaticSpaHandler, directory=str(root))
    server = ReusableThreadingHTTPServer(("127.0.0.1", 0), handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield f"http://127.0.0.1:{port}"
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=3)


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as socket_handle:
        socket_handle.bind(("127.0.0.1", 0))
        return int(socket_handle.getsockname()[1])


@contextlib.contextmanager
def serve_cuju_dev_web(
    project_directory: pathlib.Path, timeout_seconds: float = 60.0
) -> Iterator[str]:
    """Starts the real Rust `cuju dev --target web` HTTP/1.1 server and yields its base URL."""
    port = pick_free_port()
    process = subprocess.Popen(
        [str(CUJU_BINARY), "dev", str(project_directory), "--target", "web", "--port", str(port)],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        bufsize=1,
    )
    lines_queue: queue.Queue[str | None] = queue.Queue()
    captured: list[str] = []

    def _reader() -> None:
        assert process.stdout is not None
        for line in process.stdout:
            lines_queue.put(line)
        lines_queue.put(None)

    reader_thread = threading.Thread(target=_reader, daemon=True)
    reader_thread.start()

    try:
        deadline = time.monotonic() + timeout_seconds
        ready_url: str | None = None
        while time.monotonic() < deadline:
            remaining = max(0.05, deadline - time.monotonic())
            try:
                item = lines_queue.get(timeout=min(0.25, remaining))
            except queue.Empty:
                if process.poll() is not None:
                    break
                continue
            if item is None:
                break
            captured.append(item.rstrip())
            match = re.search(r"cuju dev \(web\): serving (http://127\.0\.0\.1:\d+)/?", item)
            if match:
                ready_url = match.group(1)
                break

        if not ready_url:
            raise RuntimeError(
                f"`cuju dev --target web` did not become ready (rc={process.poll()}).\n"
                + "\n".join(captured)
            )
        yield ready_url
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=3)
        if process.stdout is not None:
            process.stdout.close()
        reader_thread.join(timeout=2)


def run_command(arguments: list[str]) -> str:
    result = subprocess.run(arguments, capture_output=True, text=True)
    if result.returncode != 0:
        raise RuntimeError(
            f"Command failed (exit {result.returncode}): {' '.join(arguments)}\n"
            f"STDOUT:\n{result.stdout}\nSTDERR:\n{result.stderr}"
        )
    return result.stdout


def launch_cached_chromium(playwright: Playwright) -> Browser:
    """Launches headless Chromium preferring locally cached ms-playwright binaries."""
    try:
        return playwright.chromium.launch(headless=True)
    except Exception:
        candidates = sorted(
            glob.glob(
                os.path.expanduser("~/.cache/ms-playwright/chromium-*/chrome-linux*/chrome")
            ),
            reverse=True,
        )
        for candidate in candidates:
            if os.path.isfile(candidate) and os.access(candidate, os.X_OK):
                return playwright.chromium.launch(headless=True, executable_path=candidate)
        raise


def wait_frames(page: Page, count: int = 3) -> None:
    page.evaluate(
        """(frameCount) => new Promise((resolve) => {
            let left = frameCount;
            const tick = () => {
                if (--left <= 0) resolve();
                else requestAnimationFrame(tick);
            };
            requestAnimationFrame(tick);
        })""",
        count,
    )


def get_visible_text(page: Page) -> str:
    return page.evaluate(
        """() => Array.from(document.querySelectorAll('#cuju-root span[data-cuju-text="1"]'))
            .map((element) => element.textContent || '')
            .join(' ')"""
    )


def wait_for_text(page: Page, expected: str, timeout_seconds: float = 5.0) -> str:
    deadline = time.monotonic() + timeout_seconds
    last = ""
    while time.monotonic() < deadline:
        last = get_visible_text(page)
        if expected in last:
            return last
        wait_frames(page, 2)
    raise AssertionError(f"Timed out waiting for text {expected!r}; last DOM text: {last!r}")


def click_test_id(page: Page, test_id: str) -> None:
    box = page.evaluate(
        """(targetTestId) => {
            const element = document.querySelector(`[data-testid="${targetTestId}"]`);
            if (!element) return null;
            const bounds = element.getBoundingClientRect();
            return { x: bounds.left, y: bounds.top, width: bounds.width, height: bounds.height };
        }""",
        test_id,
    )
    assert box is not None, f"Missing element with data-testid={test_id!r}"
    assert box["width"] > 0 and box["height"] > 0, (
        f"Element data-testid={test_id!r} has zero bounding box: {box}"
    )
    center_x = box["x"] + box["width"] * 0.5
    center_y = box["y"] + box["height"] * 0.5
    page.mouse.move(center_x, center_y)
    wait_frames(page, 1)
    page.mouse.down()
    wait_frames(page, 1)
    page.mouse.up()
    wait_frames(page, 3)


def wait_for_text_gone(page: Page, gone: str, timeout_seconds: float = 5.0) -> None:
    deadline = time.monotonic() + timeout_seconds
    while gone in get_visible_text(page):
        assert time.monotonic() < deadline, f"Text {gone!r} is still shown"
        wait_frames(page, 2)


def check_placeholder(page: Page, selector: str, placeholder: str) -> None:
    """The empty, focused native <input> shows `placeholder` until an IME starts composing."""
    wait_for_text(page, placeholder)
    offset = page.evaluate(
        """([selectorString, text]) => {
            const input = document.querySelector(selectorString);
            const spans = Array.from(document.querySelectorAll('#cuju-root [data-cuju-text]'));
            const placeholderBounds = spans.find((element) => element.textContent === text).getBoundingClientRect();
            const inputBounds = input.getBoundingClientRect();
            const paddingLeft = parseFloat(getComputedStyle(input).paddingLeft);
            return {
                x: placeholderBounds.left - inputBounds.left - paddingLeft,
                y: (placeholderBounds.top + placeholderBounds.bottom - inputBounds.top - inputBounds.bottom) / 2,
            };
        }""",
        [selector, placeholder],
    )
    assert abs(offset["x"]) < 1.5 and abs(offset["y"]) < 2.5, f"Placeholder is off by {offset}"

    devtools_session = page.context.new_cdp_session(page)
    devtools_session.send("Input.imeSetComposition", {"text": "ni", "selectionStart": 2, "selectionEnd": 2})
    wait_for_text_gone(page, placeholder)
    wait_frames(page, 6)
    assert placeholder not in get_visible_text(page), "Placeholder is drawn under composed text"
    devtools_session.send("Input.imeSetComposition", {"text": "", "selectionStart": 0, "selectionEnd": 0})
    wait_for_text(page, placeholder)
    devtools_session.detach()


def assert_zero_errors(page_errors: list[str], console_errors: list[str], label: str) -> None:
    assert not page_errors, f"[{label}] Unexpected pageerror(s): {page_errors}"
    assert not console_errors, f"[{label}] Unexpected console.error(s): {console_errors}"


def assert_zero_canvas(page: Page, label: str) -> None:
    count = page.evaluate("() => document.querySelectorAll('canvas').length")
    assert count == 0, f"[{label}] Expected ZERO <canvas> elements, found {count}"


def attach_error_collectors(page: Page) -> tuple[list[str], list[str]]:
    page_errors: list[str] = []
    console_errors: list[str] = []
    page.on("pageerror", lambda error: page_errors.append(str(error)))

    def on_console(message: object) -> None:
        if getattr(message, "type", None) != "error":
            return
        location = getattr(message, "location", None) or {}
        url = location.get("url", "") if isinstance(location, dict) else ""
        if url.endswith("/favicon.ico"):
            return
        console_errors.append(message.text)

    page.on("console", on_console)
    return page_errors, console_errors
