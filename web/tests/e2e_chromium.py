#!/usr/bin/env python3
"""Real Headless Chromium E2E verification for Cuju Web Native DOM apps.

Run via:
    uv run --with playwright python web/tests/e2e_chromium.py [--suite NAME]... [--skip NAME]...

Verifies 4 real apps built end-to-end with `cuju build --target web`:
  a11y     `a11y_app.clvr`: keyboard focus, assistive technology input and the accessibility tree
  gallery  `examples/gallery` (Direct-ABI)
  fluent   `fluent_gallery` of the sibling `cuju-fluent` checkout (Pure-Clever app);
           `CUJU_FLUENT_GALLERY_DIR` selects another directory. `clever wasm-c` alone takes about
           15 CPU minutes on it, so use `--skip fluent` for a quick run.
  new      Fresh `cuju new web_demo` starter app (Pure-Clever app)

Suites left out are reported as SKIPPED and the summary then says PARTIAL instead of PASS.
"""

from __future__ import annotations

import argparse
import os
import pathlib
import re
import shutil
import sys
import tempfile
import time
from typing import Callable

from playwright.sync_api import Browser, Page, sync_playwright

sys.dont_write_bytecode = True  # No __pycache__ next to the sources

from e2e_a11y import run_suite_a11y  # noqa: E402
from e2e_support import (  # noqa: E402
    CUJU_BINARY,
    REPO_ROOT,
    assert_zero_canvas,
    assert_zero_errors,
    attach_error_collectors,
    check_placeholder,
    click_test_id,
    get_visible_text,
    launch_cached_chromium,
    run_command,
    serve_cuju_dev_web,
    serve_directory,
    wait_for_text,
    wait_for_text_gone,
    wait_frames,
)

NATIVE_MANIFEST = REPO_ROOT / "native" / "Cargo.toml"
GALLERY_DIRECTORY = REPO_ROOT / "examples" / "gallery"
FLUENT_GALLERY_DIRECTORY = pathlib.Path(
    os.environ.get("CUJU_FLUENT_GALLERY_DIR")
    or REPO_ROOT.parent / "cuju-fluent" / "examples" / "fluent_gallery"
).resolve()
SCREENSHOT_DIRECTORY = pathlib.Path("/tmp/cuju_p4_web")


def run_suite_gallery(browser: Browser, temporary_root: pathlib.Path) -> None:
    print("[E2E gallery] Building & testing examples/gallery (--target web)...")
    output_directory = temporary_root / "out_gallery"
    run_command(
        [
            str(CUJU_BINARY),
            "build",
            str(GALLERY_DIRECTORY),
            "--target",
            "web",
            "--out-dir",
            str(output_directory),
        ]
    )

    with serve_directory(output_directory) as base_url:
        context = browser.new_context(viewport={"width": 960, "height": 640})
        page = context.new_page()
        page_errors, console_errors = attach_error_collectors(page)
        try:
            page.goto(f"{base_url}/", wait_until="networkidle")
            page.evaluate("() => window.__cujuReady")
            wait_frames(page, 3)

            assert_zero_errors(page_errors, console_errors, "gallery:init")
            assert_zero_canvas(page, "gallery:init")

            # Native DOM structure & legible visible text
            dom_summary = page.evaluate(
                """() => {
                    const nodes = document.querySelectorAll('#cuju-root [data-cuju-node-id]');
                    const spans = Array.from(document.querySelectorAll('#cuju-root span[data-cuju-text="1"]'));
                    const visibleSpans = spans.filter((span) => {
                        const bounds = span.getBoundingClientRect();
                        return bounds.width > 0 && bounds.height > 0 && (span.textContent || '').trim().length > 0;
                    });
                    return {
                        nodeCount: nodes.length,
                        visibleSpanCount: visibleSpans.length,
                        title: document.title,
                    };
                }"""
            )
            assert dom_summary["nodeCount"] > 10, f"Expected >10 retained DOM nodes, got {dom_summary}"
            assert dom_summary["visibleSpanCount"] >= 5, f"Expected visible text spans, got {dom_summary}"
            assert dom_summary["title"] == "Cuju Gallery", f"Unexpected title: {dom_summary['title']!r}"

            text_initial = wait_for_text(page, "Count: 0")
            assert "Cuju Gallery" in text_initial, f"Missing 'Cuju Gallery' in DOM text: {text_initial!r}"

            # Screenshot 1: Gallery Overview
            page.screenshot(path=str(SCREENSHOT_DIRECTORY / "gallery_overview.png"))

            # Idle frame RetainNode preserves exact DOM element identity (===)
            retain_check = page.evaluate(
                """() => {
                    const runtime = window.__cujuRuntime;
                    const before = runtime.paintSink.findNodeByTestId('gallery.memo.info');
                    if (!before) return { ok: false, reason: 'missing gallery.memo.info' };
                    const elementBefore = before.element;
                    const result = runtime.stepOnce([]);
                    const after = runtime.paintSink.findNodeByTestId('gallery.memo.info');
                    return {
                        ok: Boolean(after && after.element === elementBefore && result.paintStats.retainCount > 0),
                        retainCount: result.paintStats.retainCount,
                        sameReference: Boolean(after && after.element === elementBefore),
                    };
                }"""
            )
            assert retain_check["ok"], f"RetainNode identity check failed: {retain_check}"

            # Click '+' button via real mouse click -> Count: 1 & document.title update
            click_test_id(page, "gallery.btn.inc")
            wait_for_text(page, "Count: 1")
            title_after = page.evaluate("() => document.title")
            assert title_after == "Cuju Gallery (clicks=1)", (
                f"Expected updated document.title, got {title_after!r}"
            )

            # Verify ARIA attributes exist on interactive DOM nodes
            aria_check = page.evaluate(
                """() => {
                    const buttons = document.querySelectorAll('#cuju-root [role="button"][aria-label]');
                    return buttons.length;
                }"""
            )
            assert aria_check >= 5, f"Expected >= 5 ARIA button nodes with labels, got {aria_check}"

            # Switch to Controls tab & toggle switch/checkbox
            click_test_id(page, "gallery.nav.controls")
            wait_for_text(page, "Controls Showcase")
            checked_before = page.evaluate(
                """() => document.querySelector('[data-testid="gallery.ctrl.toggle"]')?.getAttribute('aria-checked')"""
            )
            click_test_id(page, "gallery.ctrl.toggle")
            checked_after = page.evaluate(
                """() => document.querySelector('[data-testid="gallery.ctrl.toggle"]')?.getAttribute('aria-checked')"""
            )
            assert checked_before != checked_after, (
                f"Expected toggle aria-checked to flip (before={checked_before!r}, after={checked_after!r})"
            )

            # Switch to Text/IME tab -> real native <input>, type via Playwright keyboard
            click_test_id(page, "gallery.nav.text")
            wait_for_text(page, "Text Editing, IME & Unicode/Bidi")
            input_box = page.evaluate(
                """() => {
                    const inputElement = document.querySelector('#cuju-root input[data-cuju-text-field]');
                    if (!inputElement) return null;
                    const bounds = inputElement.getBoundingClientRect();
                    return {
                        x: bounds.left,
                        y: bounds.top,
                        width: bounds.width,
                        height: bounds.height,
                        value: inputElement.value,
                    };
                }"""
            )
            assert input_box is not None, "Expected real native <input> on Text/IME tab"
            assert input_box["width"] > 50 and input_box["height"] > 10, f"Bad input bounds: {input_box}"

            # Click into the native <input> and type text
            page.locator('#cuju-root input[data-cuju-text-field]').click()
            wait_frames(page, 2)
            page.keyboard.press("End")
            page.keyboard.type(" Web!")
            wait_frames(page, 4)

            typed_state = page.evaluate(
                """() => {
                    const inputElement = document.querySelector('#cuju-root input[data-cuju-text-field]');
                    const runtime = window.__cujuRuntime;
                    // Step an idle frame to prove Clever state & <input>.value remain synchronized
                    runtime.stepOnce([]);
                    return {
                        value: inputElement ? inputElement.value : '',
                        activeTag: document.activeElement?.tagName || '',
                    };
                }"""
            )
            assert " Web!" in typed_state["value"], (
                f"Expected typed text synchronized in <input>.value, got {typed_state}"
            )
            assert typed_state["activeTag"] == "INPUT", (
                f"Expected native INPUT to retain focus across frames, got {typed_state}"
            )

            # Screenshot 2: Gallery Text/IME
            page.screenshot(path=str(SCREENSHOT_DIRECTORY / "gallery_text.png"))

            page.keyboard.press("Control+A")
            page.keyboard.press("Backspace")
            check_placeholder(
                page, "#cuju-root input[data-cuju-text-field]", "Type ASCII / 中文 / Emoji..."
            )

            # Toggle RTL preview & verify WebIntlBridge dir="rtl" synchronization
            click_test_id(page, "gallery.text.rtl")
            wait_for_text(page, "RTL Preview: ON")
            rtl_dom = page.evaluate(
                """() => {
                    const runtime = window.__cujuRuntime;
                    runtime.intl.setDirection('rtl');
                    const rtlHtml = document.documentElement.getAttribute('dir');
                    const rtlRoot = document.getElementById('cuju-root').getAttribute('dir');
                    runtime.intl.setDirection('ltr');
                    const ltrHtml = document.documentElement.getAttribute('dir');
                    return { rtlHtml, rtlRoot, ltrHtml };
                }"""
            )
            assert rtl_dom == {"rtlHtml": "rtl", "rtlRoot": "rtl", "ltrHtml": "ltr"}, (
                f"RTL dir sync mismatch: {rtl_dom}"
            )

            # Switch to Vector/SVG tab -> real <svg><defs><path> + <use> with non-zero bounding boxes
            click_test_id(page, "gallery.nav.vector")
            wait_for_text(page, "Vector Graphics & SVG Paths")
            assert_zero_canvas(page, "gallery:vector")

            svg_summary = page.evaluate(
                """() => {
                    const definedPaths = document.querySelectorAll('#cuju-root svg[data-cuju-svg-defs] defs path');
                    const drawSvgs = Array.from(document.querySelectorAll('#cuju-root svg[data-cuju-path]'));
                    const uses = Array.from(document.querySelectorAll('#cuju-root svg[data-cuju-path] use'));
                    const nonZeroSvgs = drawSvgs.filter((element) => {
                        const bounds = element.getBoundingClientRect();
                        return bounds.width > 0 && bounds.height > 0;
                    });
                    return {
                        definedPathCount: definedPaths.length,
                        drawSvgCount: drawSvgs.length,
                        nonZeroSvgCount: nonZeroSvgs.length,
                        useCount: uses.length,
                    };
                }"""
            )
            assert svg_summary["definedPathCount"] >= 3, f"Expected >= 3 SVG <defs><path>, got {svg_summary}"
            assert svg_summary["nonZeroSvgCount"] >= 3, f"Expected >= 3 visible <svg>, got {svg_summary}"
            assert svg_summary["useCount"] >= 3, f"Expected >= 3 SVG <use> refs, got {svg_summary}"

            # Screenshot 3: Gallery Vector/SVG
            page.screenshot(path=str(SCREENSHOT_DIRECTORY / "gallery_vector.png"))

            # Switch to Virtual List tab -> dispatch real positive-down mouse wheel -> scrolls downward
            click_test_id(page, "gallery.nav.list")
            text_list_before = wait_for_text(page, "Visible window: 0..")
            match_before = re.search(r"Visible window:\s*(\d+)\.\.(\d+)\s*/\s*1000", text_list_before)
            assert match_before is not None, f"Missing visible window range: {text_list_before!r}"
            start_before = int(match_before.group(1))

            virtual_list_box = page.evaluate(
                """() => {
                    const element = document.querySelector('[data-testid="gallery.vlist"]');
                    if (!element) return null;
                    const bounds = element.getBoundingClientRect();
                    return { x: bounds.left, y: bounds.top, width: bounds.width, height: bounds.height };
                }"""
            )
            assert (
                virtual_list_box is not None
                and virtual_list_box["width"] > 0
                and virtual_list_box["height"] > 0
            )
            page.mouse.move(
                virtual_list_box["x"] + virtual_list_box["width"] * 0.5,
                virtual_list_box["y"] + virtual_list_box["height"] * 0.5,
            )
            page.mouse.wheel(0, 240)
            wait_frames(page, 4)

            text_list_after = get_visible_text(page)
            match_after = re.search(r"Visible window:\s*(\d+)\.\.(\d+)\s*/\s*1000", text_list_after)
            assert match_after is not None, f"Missing visible window range after scroll: {text_list_after!r}"
            start_after = int(match_after.group(1))
            assert start_after > start_before, (
                f"Expected positive-down wheel(0, 240) to scroll list downward "
                f"(before={start_before}, after={start_after}, text={text_list_after!r})"
            )

            # Verify localStorage & History pushState / popstate integration
            effects_result = page.evaluate(
                """async () => {
                    const runtime = window.__cujuRuntime;
                    const effectExecutor = runtime.effects;
                    const encodedValue = new TextEncoder().encode('cuju-persisted');
                    effectExecutor.submit({ type: 'StorageSet', taskId: 1n, key: 'e2e.key', value: encodedValue });
                    effectExecutor.submit({ type: 'StorageGet', taskId: 2n, key: 'e2e.key' });
                    const rawLocalStorage = window.localStorage.getItem('cuju:kv:e2e.key');

                    effectExecutor.submit({ type: 'OpenUrl', taskId: 3n, url: '/gallery/e2e?tab=list' });
                    const pushedPath = window.location.pathname + window.location.search;
                    const firstEvents = effectExecutor.pollEvents();
                    const storageEvent = firstEvents.find((event) => event.type === 'StorageValue');

                    const popDone = new Promise((resolve) => {
                        window.addEventListener('popstate', () => setTimeout(resolve, 20), { once: true });
                    });
                    window.history.back();
                    await popDone;
                    const secondEvents = effectExecutor.pollEvents();
                    const popNavigation = secondEvents.find((event) => event.type === 'UrlNavigated');

                    effectExecutor.submit({ type: 'StorageRemove', taskId: 4n, key: 'e2e.key' });
                    effectExecutor.pollEvents();

                    return {
                        rawLocalStorageNonEmpty: Boolean(rawLocalStorage && rawLocalStorage.length > 0),
                        decodedStorage: storageEvent && storageEvent.found ? new TextDecoder().decode(storageEvent.value) : null,
                        pushedPath,
                        popPath: popNavigation ? popNavigation.urlPath : null,
                    };
                }"""
            )
            assert effects_result["rawLocalStorageNonEmpty"], (
                f"Expected localStorage entry: {effects_result}"
            )
            assert effects_result["decodedStorage"] == "cuju-persisted", (
                f"Storage round-trip failed: {effects_result}"
            )
            assert effects_result["pushedPath"] == "/gallery/e2e?tab=list", (
                f"pushState failed: {effects_result}"
            )
            assert effects_result["popPath"] == "/", (
                f"popstate UrlNavigated failed: {effects_result}"
            )

            # Deterministic Wasm trap recovery (renderMode = 99) -> Dev Error Overlay -> Dismiss -> state intact
            trap_result = page.evaluate(
                """() => {
                    const runtime = window.__cujuRuntime;
                    const result = runtime.triggerTrapTest();
                    const overlay = document.querySelector('[data-cuju-error-overlay="1"][role="alert"]');
                    return {
                        recovered: result.recovered,
                        trapStatus: result.trapInfo?.trapStatus ?? 0,
                        restoredFromSnapshot: Boolean(result.trapInfo?.restoredFromSnapshot),
                        overlayVisible: Boolean(overlay),
                        overlayText: overlay ? overlay.textContent : '',
                    };
                }"""
            )
            assert trap_result["recovered"] is True, f"Trap recovery failed: {trap_result}"
            assert trap_result["trapStatus"] != 0, f"Expected nonzero trap status: {trap_result}"
            assert trap_result["restoredFromSnapshot"] is True, f"Expected snapshot restore: {trap_result}"
            assert trap_result["overlayVisible"] is True, f"Expected Dev Error Overlay: {trap_result}"
            assert "Trap Recovered" in trap_result["overlayText"], f"Unexpected overlay text: {trap_result}"

            # Dismiss overlay via real click on Dismiss button
            page.locator('[data-cuju-error-dismiss="1"]').click()
            wait_frames(page, 2)
            overlay_after = page.evaluate(
                "() => document.querySelector('[data-cuju-error-overlay=\"1\"]') !== null"
            )
            assert overlay_after is False, "Dev Error Overlay must be removed after Dismiss click"

            # App remains interactive & state (Count: 1) survived trap recovery!
            click_test_id(page, "gallery.nav.overview")
            wait_for_text(page, "Count: 1")
            click_test_id(page, "gallery.btn.inc")
            wait_for_text(page, "Count: 2")

            assert_zero_errors(page_errors, console_errors, "gallery:end")
            assert_zero_canvas(page, "gallery:end")
            print("  -> [OK] examples/gallery E2E passed!")
        finally:
            context.close()


def painted_background(page: Page, test_id: str) -> tuple[int, int, int, float]:
    """The background (r, g, b, alpha) of the first quad painted inside `test_id`."""
    css = page.evaluate(
        """(targetTestId) => {
            const quad = document.querySelector(`[data-testid="${targetTestId}"] [data-cuju-quad]`);
            return quad ? getComputedStyle(quad).backgroundColor : null;
        }""",
        test_id,
    )
    assert css is not None, f"No painted quad inside data-testid={test_id!r}"
    parts = [float(component) for component in re.findall(r"[\d.]+", css)]
    assert len(parts) in (3, 4), f"Unexpected background of {test_id!r}: {css!r}"
    r, g, b = (int(component) for component in parts[:3])
    return r, g, b, parts[3] if len(parts) == 4 else 1.0


def is_accent_fill(color: tuple[int, int, int, float]) -> bool:
    """Fluent accent blue (alpha 0.9 hovered, 0.8 pressed), not a neutral or disabled fill."""
    r, _, b, alpha = color
    return alpha >= 0.8 and b - r > 100


def aria(page: Page, test_id: str, name: str) -> str | None:
    return page.locator(f'[data-testid="{test_id}"]').first.get_attribute(f"aria-{name}")


def wait_for_fill(page: Page, test_id: str, accent: bool, timeout_seconds: float = 5.0) -> None:
    """Waits for the animated fill of `test_id` to settle on (or leave) the accent colour."""
    deadline = time.monotonic() + timeout_seconds
    while is_accent_fill(painted_background(page, test_id)) != accent:
        assert time.monotonic() < deadline, (
            f"{test_id!r}: expected accent={accent}, got {painted_background(page, test_id)}"
        )
        wait_frames(page, 2)


def click_role(page: Page, role: str, name: str) -> None:
    """Clicks the one element with this ARIA role and name, where the control is painted.

    A control painted inside its container is exposed by a transparent element that lets pointer
    input through, so Playwright's hit test (which expects the element itself) is skipped.
    """
    page.locator("#cuju-root").get_by_role(role, name=name, exact=True).click(force=True, delay=50)


def check_fluent_title_bar(page: Page) -> None:
    """Buttons the title bar paints itself have a role, a name, a state and their painted place."""
    title_bar = page.locator('#cuju-root [data-testid="title-bar"]')
    bar = title_bar.bounding_box()
    assert bar is not None, "Missing title bar"
    left = bar["x"]
    for name in ("Back", "Toggle Navigation", "Minimize", "Maximize", "Close"):
        box = title_bar.get_by_role("button", name=name, exact=True).bounding_box()
        assert box and box["width"] >= 32 and box["height"] >= 24, f"{name!r}: bad box {box}"
        assert box["x"] >= left - 1, f"{name!r} is out of order: {box}"
        assert bar["y"] - 1 <= box["y"] <= bar["y"] + bar["height"], f"{name!r} not in the bar: {box}"
        left = box["x"] + box["width"]
    back = title_bar.get_by_role("button", name="Back", exact=True)
    assert back.get_attribute("aria-disabled") == "true", "Back must start disabled"
    pages = page.locator("#cuju-root").get_by_role("tablist", name="gallery.nav", exact=True).get_by_role("tab")
    assert pages.count() > 50, f"Navigation items missing from the tab list: {pages.count()}"


def check_fluent_home(page: Page) -> None:
    """Home page: painted Fluent buttons, the counter they share, and a toggle button."""
    assert page.title() == "Cuju Gallery", f"Unexpected title: {page.title()!r}"
    text = wait_for_text(page, "Count: 0")
    for expected in ("Basic input", "Choices", "Slider and progress", "Settings"):
        assert expected in text, f"Missing {expected!r} on the home page: {text!r}"

    boxes = [
        page.locator(f'[data-testid="{test_id}"]').bounding_box()
        for test_id in ("hm.btn.std", "hm.btn.acc", "hm.btn.sub")
    ]
    for left, right in zip(boxes, boxes[1:]):
        assert left and right and left["width"] > 40 and left["height"] > 20, f"Bad layout: {boxes}"
        assert left["x"] + left["width"] < right["x"], f"Buttons overlap: {boxes}"
        assert abs(left["y"] - right["y"]) < 2, f"Buttons are not on one row: {boxes}"
    wait_for_fill(page, "hm.btn.acc", accent=True)
    wait_for_fill(page, "hm.btn.std", accent=False)

    click_test_id(page, "hm.btn.acc")
    wait_for_text(page, "Count: 1")
    assert aria(page, "hm.btn.byten", "checked") != "true", "Toggle must start unchecked"
    click_test_id(page, "hm.btn.byten")
    assert aria(page, "hm.btn.byten", "checked") == "true", "Toggle click must set aria-checked"
    wait_for_fill(page, "hm.btn.byten", accent=True)
    click_test_id(page, "hm.btn.std")
    wait_for_text(page, "Count: 11")


def check_fluent_buttons_page(page: Page) -> None:
    """Page navigation, enabled / disabled / toggle buttons, and Back keeping the home state."""
    click_test_id(page, "open:buttons")
    text = wait_for_text(page, "Clicked 0 times")
    assert "The three Fluent buttons" in text, f"Missing Buttons page card: {text!r}"
    assert "Count: 11" not in text, "The home page must be gone after navigating"

    click_test_id(page, "buttons-accent")
    wait_for_text(page, "Clicked 1 times")
    click_test_id(page, "buttons-subtle")
    wait_for_text(page, "Clicked 2 times")
    page.screenshot(path=str(SCREENSHOT_DIRECTORY / "fluent_gallery_buttons.png"))

    assert aria(page, "btn.dis.acc", "disabled") == "true", "Expected aria-disabled button"
    assert not is_accent_fill(painted_background(page, "btn.dis.acc")), "Disabled must look disabled"

    click_role(page, "button", "Back")
    wait_for_text(page, "Count: 11")


def check_fluent_search(page: Page) -> None:
    """Typing in the native search <input> filters the pane; Enter opens the match."""
    selector = '#cuju-root [data-testid="search"] input[data-cuju-text-field]'
    placeholder = "Search controls and features"
    wait_for_text(page, placeholder)
    search = page.locator(selector)
    search.click()
    check_placeholder(page, selector, placeholder)
    page.keyboard.type("slider")
    wait_for_text(page, "Results")
    wait_for_text_gone(page, "Radio buttons")  # the first letter alone still matches that page
    text = wait_for_text(page, "Results")
    assert placeholder not in text, "The placeholder must give way to the typed text"
    assert search.input_value() == "slider", f"Unexpected input value: {search.input_value()!r}"
    page.keyboard.press("Enter")

    # The Slider page opens (its header and its real Volume slider), and the pane lists every page
    # again with Slider selected: not the few "Results" rows of the search.
    root = page.locator("#cuju-root")
    title = root.locator('[data-testid="page-title"]')
    navigation = root.get_by_role("tablist", name="gallery.nav", exact=True)
    tabs = navigation.get_by_role("tab")
    deadline = time.monotonic() + 5.0
    while title.count() != 1 or (title.text_content() or "").strip() != "Slider" or tabs.count() <= 50:
        assert time.monotonic() < deadline, (
            f"Enter must open Slider and restore the pane: {title.count()} page titles, "
            f"{tabs.count()} navigation tabs, DOM text: {get_visible_text(page)!r}"
        )
        wait_frames(page, 2)
    volume = root.get_by_role("slider", name="Volume", exact=True)
    box = volume.bounding_box()
    assert box and box["width"] >= 100 and box["height"] > 0, f"Volume slider: bad box {box}"
    assert volume.get_attribute("aria-valuenow") is not None, "Volume slider has no value"
    selected = navigation.get_by_role("tab", name="Slider", exact=True).get_attribute("aria-selected")
    assert selected == "true", f"The Slider tab must be selected, got aria-selected={selected!r}"
    text = get_visible_text(page)
    assert "Radio buttons" in text, "Opening a result must restore the whole pane"


def run_suite_fluent_gallery(browser: Browser, temporary_root: pathlib.Path) -> None:
    print(f"[E2E fluent] Building & testing {FLUENT_GALLERY_DIRECTORY} (--target web)...", flush=True)
    assert FLUENT_GALLERY_DIRECTORY.is_dir(), (
        f"Missing {FLUENT_GALLERY_DIRECTORY}: check out cuju-fluent next to cuju, set "
        "CUJU_FLUENT_GALLERY_DIR, or pass --skip fluent"
    )
    output_directory = temporary_root / "out_fluent_gallery"
    run_command(
        [
            str(CUJU_BINARY),
            "build",
            str(FLUENT_GALLERY_DIRECTORY),
            "--target",
            "web",
            "--out-dir",
            str(output_directory),
        ]
    )

    with serve_directory(output_directory) as base_url:
        context = browser.new_context(viewport={"width": 1280, "height": 840})
        page = context.new_page()
        page_errors, console_errors = attach_error_collectors(page)
        try:
            page.goto(f"{base_url}/", wait_until="networkidle")
            page.evaluate("() => window.__cujuReady")
            wait_frames(page, 4)
            assert_zero_errors(page_errors, console_errors, "fluent:init")
            assert_zero_canvas(page, "fluent:init")

            check_fluent_title_bar(page)
            check_fluent_home(page)
            page.screenshot(path=str(SCREENSHOT_DIRECTORY / "fluent_gallery_web.png"))
            check_fluent_buttons_page(page)
            check_fluent_search(page)

            assert_zero_errors(page_errors, console_errors, "fluent:end")
            assert_zero_canvas(page, "fluent:end")
            print("  -> [OK] fluent_gallery E2E passed!")
        finally:
            context.close()


STARTER_BUTTON_IDS = ("app.btn.dec", "app.btn.inc", "app.btn.reset", "app.btn.theme")
STARTER_LABEL_IDS = ("app.title", "app.counter", "app.summary.heading", "app.summary.clicks")
STARTER_TEST_IDS = ("app.root", "app.card", "app.summary.box") + STARTER_LABEL_IDS + STARTER_BUTTON_IDS
# The root and the card each pad 16 px per side, the summary box 10 px.
STARTER_ROOT_PAD = 16.0
STARTER_CARD_PAD = 16.0
STARTER_SUMMARY_PAD = 10.0
# Sub-pixel layout and text metrics may round either way.
LAYOUT_SLACK = 1.0


def measure_starter(page: Page) -> dict[str, dict | None]:
    """Each starter node by test ID: its bounds, the part of it the window shows (inside every
    clipping ancestor), and its own text spans with the same two rectangles and their font size."""
    return page.evaluate(
        """(testIds) => {
            const rectangle = (bounds) => ({
                left: bounds.left, top: bounds.top, right: bounds.right, bottom: bounds.bottom,
            });
            const intersect = (first, second) => ({
                left: Math.max(first.left, second.left), top: Math.max(first.top, second.top),
                right: Math.min(first.right, second.right), bottom: Math.min(first.bottom, second.bottom),
            });
            const shown = (element) => {
                let visible = intersect(rectangle(element.getBoundingClientRect()),
                    { left: 0, top: 0, right: window.innerWidth, bottom: window.innerHeight });
                for (let ancestor = element.parentElement; ancestor; ancestor = ancestor.parentElement) {
                    if (ancestor.dataset.cujuClip !== '1') continue;
                    visible = intersect(visible, rectangle(ancestor.getBoundingClientRect()));
                }
                return visible;
            };
            const measured = {};
            for (const testId of testIds) {
                const element = document.querySelector(`[data-testid="${testId}"]`);
                if (!element) { measured[testId] = null; continue; }
                const texts = Array.from(element.querySelectorAll('span[data-cuju-text="1"]'))
                    .filter((span) => span.closest('[data-testid]') === element)
                    .map((span) => ({
                        text: span.textContent || '',
                        bounds: rectangle(span.getBoundingClientRect()),
                        visible: shown(span),
                        fontSize: parseFloat(getComputedStyle(span).fontSize),
                    }));
                const bounds = rectangle(element.getBoundingClientRect());
                measured[testId] = { bounds, visible: shown(element), texts };
            }
            return measured;
        }""",
        list(STARTER_TEST_IDS),
    )


def fully_shown(item: dict) -> bool:
    """Whether no part of the measured node or span is clipped or outside the window."""
    bounds, visible = item["bounds"], item["visible"]
    return (
        bounds["right"] > bounds["left"] and bounds["bottom"] > bounds["top"]
        and all(abs(bounds[edge] - visible[edge]) <= 0.5 for edge in ("left", "top", "right", "bottom"))
    )


def inside(inner: dict, outer: dict, inset: float = 0.0) -> bool:
    return (
        inner["left"] >= outer["left"] + inset - LAYOUT_SLACK
        and inner["top"] >= outer["top"] + inset - LAYOUT_SLACK
        and inner["right"] <= outer["right"] - inset + LAYOUT_SLACK
        and inner["bottom"] <= outer["bottom"] - inset + LAYOUT_SLACK
    )


def starter_text(page: Page, test_id: str) -> str:
    item = measure_starter(page)[test_id]
    assert item is not None, f"Missing starter node {test_id!r}"
    return "".join(text["text"] for text in item["texts"])


def wait_for_starter_text(page: Page, test_id: str, expected: str, timeout_seconds: float = 5.0) -> None:
    deadline = time.monotonic() + timeout_seconds
    while (current := starter_text(page, test_id)) != expected:
        assert time.monotonic() < deadline, f"{test_id} shows {current!r}, expected {expected!r}"
        wait_frames(page, 2)


def scroll_starter(page: Page, delta_y: float) -> None:
    """Turns the mouse wheel over the starter's root, which scrolls when the window is too short."""
    viewport = page.viewport_size
    page.mouse.move(viewport["width"] * 0.5, viewport["height"] * 0.5)
    page.mouse.wheel(0, delta_y)
    # Wait until the scroll motion has settled.
    last_top = None
    for _ in range(60):
        wait_frames(page, 3)
        card = measure_starter(page)["app.card"]
        top = card["bounds"]["top"] if card else None
        if top == last_top:
            return
        last_top = top
    raise AssertionError(f"the starter keeps scrolling after a {delta_y} px wheel turn")


def reveal_starter_node(page: Page, test_id: str) -> dict:
    """Scrolls the root in small steps until the node and its text are fully shown; returns them."""
    window_height = page.viewport_size["height"]
    for _ in range(40):
        item = measure_starter(page)[test_id]
        assert item is not None, f"Missing starter node {test_id!r}"
        if fully_shown(item) and all(fully_shown(text) for text in item["texts"]):
            return item
        bounds = item["bounds"]
        scroll_starter(page, 30.0 if bounds["bottom"] > window_height else -30.0)
    raise AssertionError(f"{test_id} cannot be scrolled fully into view: {item}")


def check_starter_layout(page: Page, viewport_width: int, viewport_height: int) -> None:
    """At this window size the card holds every node in reading order, nothing is clipped, and
    whatever the window is too short for can be scrolled fully into view."""
    page.set_viewport_size({"width": viewport_width, "height": viewport_height})
    wait_frames(page, 4)
    scroll_starter(page, -2000.0)
    measured = measure_starter(page)
    context = f"starter@{viewport_width}x{viewport_height}: {measured}"
    for test_id in STARTER_TEST_IDS:
        assert measured[test_id] is not None, context
    bounds = {test_id: measured[test_id]["bounds"] for test_id in STARTER_TEST_IDS}
    window = {"left": 0.0, "top": 0.0, "right": float(viewport_width), "bottom": float(viewport_height)}

    # The root covers the window and the card spans it less the root padding, starting at the top.
    assert inside(window, bounds["app.root"]) and inside(bounds["app.root"], window), context
    card = bounds["app.card"]
    assert abs(card["left"] - STARTER_ROOT_PAD) <= LAYOUT_SLACK, context
    assert abs(card["right"] - (viewport_width - STARTER_ROOT_PAD)) <= LAYOUT_SLACK, context
    assert abs(card["top"] - STARTER_ROOT_PAD) <= LAYOUT_SLACK, context
    assert card["bottom"] >= viewport_height - STARTER_ROOT_PAD - LAYOUT_SLACK, context

    # Every node sits inside the card's padding; the summary text inside the summary box's.
    for test_id in ("app.title", "app.counter", "app.summary.box") + STARTER_BUTTON_IDS:
        assert inside(bounds[test_id], card, STARTER_CARD_PAD), f"{test_id} leaves the card; {context}"
    for test_id in ("app.summary.heading", "app.summary.clicks"):
        assert inside(bounds[test_id], bounds["app.summary.box"], STARTER_SUMMARY_PAD), (
            f"{test_id} leaves the summary box; {context}"
        )

    # Every label shows its whole text in a legible size.
    for test_id in STARTER_LABEL_IDS + STARTER_BUTTON_IDS:
        texts = measured[test_id]["texts"]
        assert len(texts) == 1 and texts[0]["text"].strip(), f"{test_id} text; {context}"
        assert texts[0]["fontSize"] >= 12.0, f"{test_id} text is too small; {context}"
        assert inside(texts[0]["bounds"], bounds[test_id]), f"{test_id} text leaves its node; {context}"

    # Reading order: title, counter, the buttons (-, +, Reset, Theme), heading, clicks.
    buttons = [bounds[test_id] for test_id in STARTER_BUTTON_IDS]
    assert bounds["app.title"]["bottom"] <= bounds["app.counter"]["top"] + LAYOUT_SLACK, context
    assert bounds["app.counter"]["bottom"] <= min(b["top"] for b in buttons) + LAYOUT_SLACK, context
    assert max(b["bottom"] for b in buttons) <= bounds["app.summary.box"]["top"] + LAYOUT_SLACK, context
    assert bounds["app.summary.heading"]["bottom"] <= bounds["app.summary.clicks"]["top"] + LAYOUT_SLACK, context
    for first, second in zip(buttons, buttons[1:]):
        same_line = abs(first["top"] - second["top"]) <= LAYOUT_SLACK
        assert (same_line and first["right"] <= second["left"]) or first["bottom"] <= second["top"], (
            f"buttons out of order or overlapping; {context}"
        )
    for button in buttons:
        assert button["right"] - button["left"] >= 44.0, context
        assert button["bottom"] - button["top"] >= 32.0, context
    line_count = len({round(button["top"]) for button in buttons})
    assert line_count == (1 if viewport_width >= 400 else 2), f"{line_count} button lines; {context}"

    # A window tall enough shows everything without scrolling; a short one scrolls the root and
    # the card grows past the window, but every node and its text can still be shown whole.
    content_bottom = bounds["app.summary.box"]["bottom"] + STARTER_CARD_PAD
    assert card["bottom"] >= content_bottom - LAYOUT_SLACK, f"the card cuts off its content; {context}"
    if content_bottom + STARTER_ROOT_PAD <= viewport_height:
        assert abs(card["bottom"] - (viewport_height - STARTER_ROOT_PAD)) <= LAYOUT_SLACK, context
        for test_id in STARTER_TEST_IDS[1:]:
            item = measured[test_id]
            assert fully_shown(item) and all(fully_shown(text) for text in item["texts"]), (
                f"{test_id} is clipped; {context}"
            )
    else:
        assert card["bottom"] > viewport_height, context
        for test_id in STARTER_LABEL_IDS + STARTER_BUTTON_IDS + ("app.summary.box",):
            reveal_starter_node(page, test_id)
        # Scrolled to the end, the card's bottom edge and the root padding below it are shown.
        scroll_starter(page, 2000.0)
        scrolled = measure_starter(page)["app.card"]["bounds"]
        assert abs(scrolled["bottom"] - (viewport_height - STARTER_ROOT_PAD)) <= LAYOUT_SLACK, (
            f"scrolled card ends at {scrolled}; {context}"
        )
        scroll_starter(page, -2000.0)


def starter_number(page: Page, test_id: str, prefix: str) -> int:
    text = starter_text(page, test_id)
    match = re.fullmatch(re.escape(prefix) + r"(-?\d+)", text)
    assert match, f"{test_id} shows {text!r}, expected {prefix}<number>"
    return int(match.group(1))


def click_starter_button(page: Page, test_id: str) -> None:
    reveal_starter_node(page, test_id)
    click_test_id(page, test_id)


def card_background(page: Page) -> str:
    return page.evaluate(
        """() => {
            const quad = document.querySelector('[data-testid="app.card"] > [data-cuju-quad="1"]');
            return getComputedStyle(quad).backgroundColor;
        }"""
    )


def check_starter_buttons(page: Page) -> None:
    """Each button does its own job: + and - step the counter by one, Reset zeroes it, each of them
    counts a click, and Theme switches the theme and back."""
    counter = starter_number(page, "app.counter", "Counter: ")
    clicks = starter_number(page, "app.summary.clicks", "Total clicks: ")
    steps = (("app.btn.inc", 1), ("app.btn.dec", -1), ("app.btn.inc", 1), ("app.btn.inc", 1))
    for test_id, step in steps:
        click_starter_button(page, test_id)
        counter, clicks = counter + step, clicks + 1
        wait_for_starter_text(page, "app.counter", f"Counter: {counter}")
        wait_for_starter_text(page, "app.summary.clicks", f"Total clicks: {clicks}")
    assert counter != 0, "Reset needs a counter that is not 0"
    click_starter_button(page, "app.btn.reset")
    wait_for_starter_text(page, "app.counter", "Counter: 0")
    wait_for_starter_text(page, "app.summary.clicks", f"Total clicks: {clicks + 1}")

    theme_before = starter_text(page, "app.btn.theme")
    assert theme_before in ("Theme: Light", "Theme: Dark"), theme_before
    theme_after = "Theme: Dark" if theme_before == "Theme: Light" else "Theme: Light"
    background_before = card_background(page)
    click_starter_button(page, "app.btn.theme")
    wait_for_starter_text(page, "app.btn.theme", theme_after)
    assert card_background(page) != background_before, f"the card stays {background_before}"
    click_starter_button(page, "app.btn.theme")
    wait_for_starter_text(page, "app.btn.theme", theme_before)
    assert card_background(page) == background_before
    # Neither theme switch counts as a click.
    wait_for_starter_text(page, "app.summary.clicks", f"Total clicks: {clicks + 1}")


def run_suite_cuju_new(browser: Browser, temporary_root: pathlib.Path) -> None:
    print("[E2E new] Scaffolding fresh `cuju new web_demo` & serving via `cuju dev --target web`...")
    demo_directory = temporary_root / "web_demo"
    run_command([
        str(CUJU_BINARY),
        "new",
        "web_demo",
        "--dir",
        str(demo_directory),
        "--cuju-path",
        str(REPO_ROOT),
    ])

    with serve_cuju_dev_web(demo_directory) as base_url:
        context = browser.new_context(viewport={"width": 960, "height": 640})
        page = context.new_page()
        page_errors, console_errors = attach_error_collectors(page)
        try:
            page.goto(f"{base_url}/", wait_until="networkidle")
            page.evaluate("() => window.__cujuReady")
            wait_frames(page, 3)

            assert_zero_errors(page_errors, console_errors, "new_demo:init")
            assert_zero_canvas(page, "new_demo:init")

            wait_for_text(page, "Counter: 0")
            wait_for_text(page, "Total clicks: 0")

            click_test_id(page, "app.btn.inc")
            text_after = wait_for_text(page, "Counter: 1")
            assert "Total clicks: 1" in text_after, f"Expected Total clicks: 1, got: {text_after!r}"

            # Every node stays whole and in order at the default, phone and minimum (320x240)
            # window sizes; in 240 px high windows the root scrolls to show what does not fit.
            starter_windows = ((960, 640), (360, 640), (320, 640), (360, 240), (320, 240))
            for viewport_width, viewport_height in starter_windows:
                check_starter_layout(page, viewport_width, viewport_height)
            for narrow_width in (360, 320):
                check_starter_layout(page, narrow_width, 240)
                check_starter_buttons(page)
                check_starter_layout(page, narrow_width, 240)
            page.set_viewport_size({"width": 960, "height": 640})
            wait_frames(page, 4)

            # Also verify SPA History fallback on the real Rust `cuju dev --target web` server
            page.goto(f"{base_url}/about", wait_until="networkidle")
            page.evaluate("() => window.__cujuReady")
            wait_frames(page, 3)
            wait_for_text(page, "Counter: 0")

            assert_zero_errors(page_errors, console_errors, "new_demo:end")
            assert_zero_canvas(page, "new_demo:end")
            print("  -> [OK] fresh `cuju new web_demo` via `cuju dev --target web` E2E passed!")
        finally:
            context.close()


SUITES: dict[str, Callable[[Browser, pathlib.Path], None]] = {
    "a11y": run_suite_a11y,
    "gallery": run_suite_gallery,
    "fluent": run_suite_fluent_gallery,
    "new": run_suite_cuju_new,
}


def parse_selected_suites(arguments_list: list[str]) -> list[str]:
    parser = argparse.ArgumentParser(description="Headless Chromium E2E for `cuju build --target web`")
    parser.add_argument(
        "--suite", action="append", choices=SUITES, help="run only this suite (repeatable)"
    )
    parser.add_argument(
        "--skip", action="append", choices=SUITES, default=[], help="skip this suite (repeatable)"
    )
    parsed_arguments = parser.parse_args(arguments_list)
    selected = [
        suite_name
        for suite_name in SUITES
        if suite_name in (parsed_arguments.suite or SUITES)
        and suite_name not in parsed_arguments.skip
    ]
    if not selected:
        parser.error("--suite / --skip leave nothing to run")
    return selected


def main(arguments_list: list[str]) -> int:
    selected = parse_selected_suites(arguments_list)
    SCREENSHOT_DIRECTORY.mkdir(parents=True, exist_ok=True)

    print("[Setup] Building `cuju` CLI binary...", flush=True)
    run_command(["cargo", "build", "--manifest-path", str(NATIVE_MANIFEST), "--bin", "cuju"])
    assert CUJU_BINARY.is_file(), f"Missing built cuju binary at {CUJU_BINARY}"

    temporary_root = pathlib.Path(tempfile.mkdtemp(prefix="cuju_web_e2e_"))
    try:
        with sync_playwright() as playwright:
            browser = launch_cached_chromium(playwright)
            try:
                for name, run_suite in SUITES.items():
                    if name in selected:
                        run_suite(browser, temporary_root)
                    else:
                        print(f"[E2E {name}] SKIPPED (not selected on the command line)")
            finally:
                browser.close()
    finally:
        shutil.rmtree(temporary_root, ignore_errors=True)

    skipped = [suite_name for suite_name in SUITES if suite_name not in selected]
    if skipped:
        print(f"[PARTIAL] Passed: {', '.join(selected)}; SKIPPED: {', '.join(skipped)}.", end=" ")
    else:
        print(f"[PASS] All {len(SUITES)} Headless Chromium E2E suites passed!", end=" ")
    print(f"Screenshots in {SCREENSHOT_DIRECTORY}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
