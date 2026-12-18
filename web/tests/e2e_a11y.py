"""`a11y` suite of `e2e_chromium.py`: `a11y_app.clvr` as keyboard and screen reader users get it."""

from __future__ import annotations

import pathlib
import shutil
import sys
from typing import NamedTuple

sys.dont_write_bytecode = True  # No __pycache__ next to the sources

from playwright.sync_api import Browser, CDPSession, Locator, Page

from e2e_support import (
    CUJU_BINARY,
    REPO_ROOT,
    assert_zero_errors,
    attach_error_collectors,
    run_command,
    serve_directory,
    wait_for_text,
    wait_frames,
)

APP_SOURCE = REPO_ROOT / "web" / "tests" / "a11y_app.clvr"


def by_role(page: Page, role: str, name: str) -> Locator:
    return page.locator("#cuju-root").get_by_role(role, name=name, exact=True)


def focused(page: Page) -> str:
    """The accessible name of the focused control, or the tag / id of anything else."""
    return page.evaluate(
        """() => {
            const element = document.activeElement;
            return element.getAttribute('aria-label') || element.id || element.tagName;
        }"""
    )


class AccessibilityNode(NamedTuple):
    role: str
    name: str
    value: str
    description: str
    states: frozenset[str]


def accessibility_nodes(page: Page) -> list[AccessibilityNode]:
    """Chromium's accessibility tree in reading order, without the nodes it ignores."""
    devtools_session = page.context.new_cdp_session(page)
    devtools_session.send("Accessibility.enable")
    raw = {
        node["nodeId"]: node
        for node in devtools_session.send("Accessibility.getFullAXTree")["nodes"]
    }
    devtools_session.detach()
    nodes: list[AccessibilityNode] = []

    def visit(node: dict) -> None:
        if not node["ignored"]:
            nodes.append(
                AccessibilityNode(
                    node["role"]["value"],
                    str(node.get("name", {}).get("value", "")),
                    str(node.get("value", {}).get("value", "")),
                    str(node.get("description", {}).get("value", "")),
                    frozenset(
                        property_item["name"]
                        for property_item in node.get("properties", [])
                        if property_item["value"].get("value") in (True, "true")
                    ),
                )
            )
        for child in node.get("childIds", []):
            if child in raw:
                visit(raw[child])

    visit(next(node for node in raw.values() if "parentId" not in node))
    return nodes


def press(page: Page, key: str) -> None:
    page.keyboard.press(key)
    wait_frames(page, 5)


def tab_to(page: Page, name: str) -> None:
    for _ in range(20):
        if focused(page) == name:
            return
        press(page, "Tab")
    raise AssertionError(f"Tab never reaches {name!r}; focus is on {focused(page)!r}")


def check_focus_survives_disabling(page: Page) -> None:
    """Back disables itself while focused; the keyboard must keep working."""
    tab_to(page, "Back")
    press(page, "Enter")
    wait_for_text(page, "depth 1")
    press(page, "Enter")
    wait_for_text(page, "depth 0")
    assert by_role(page, "button", "Back").get_attribute("aria-disabled") == "true"
    assert focused(page) == "cuju-root", f"Focus left the app: {focused(page)!r}"
    tab_to(page, "Forward")
    press(page, "Enter")
    wait_for_text(page, "clicks 1")


def check_focus_survives_reordering(page: Page) -> None:
    """Each press moves one of the two siblings in the DOM, at some point the focused one."""
    tab_to(page, "Swap A")
    for _ in range(4):
        before = by_role(page, "button", "Swap A").bounding_box()
        press(page, "Enter")
        assert by_role(page, "button", "Swap A").bounding_box() != before, "Nothing moved"
        assert focused(page) == "Swap A", f"Reordering moved focus to {focused(page)!r}"


def check_stand_in_position(page: Page) -> None:
    """The bar is as wide as its content, not as the space it was offered."""
    for name in ("Back", "Forward"):
        got = by_role(page, "button", name).bounding_box()
        text = page.get_by_text(name, exact=True).bounding_box()
        assert got is not None and text is not None
        want = {"x": text["x"] - 10, "y": text["y"] - 9, "width": 90, "height": 32}
        assert all(abs(got[key] - want[key]) < 1 for key in want), (
            f"{name} is at {got}, drawn at {want}"
        )


def check_text_fields(page: Page) -> None:
    """One text box per field: the editable element, with the name and the states."""
    by_role(page, "textbox", "Password").click()
    page.keyboard.type("hunter2")
    wait_frames(page, 5)
    nodes = accessibility_nodes(page)
    boxes = {node.name: node for node in nodes if node.role == "textbox"}
    names = [node.name for node in nodes if node.role == "textbox"]
    assert names == ["Search", "Your name", "Password", "fixed", "closed"], f"Text boxes: {names}"
    assert "readonly" in boxes["fixed"].states and boxes["fixed"].value == "Fixed", boxes["fixed"]
    assert "disabled" in boxes["closed"].states, boxes["closed"]
    editable = boxes["Your name"]
    assert not editable.states & {"readonly", "disabled"}, editable
    assert "focused" in boxes["Password"].states, boxes["Password"]
    leaks = [node for node in nodes if "hunter2" in node.name + node.value]
    assert not leaks, f"The password is readable: {leaks}"


def check_button_value(page: Page) -> None:
    """ARIA buttons have no value: the chosen item is the description."""
    found = [node for node in accessibility_nodes(page) if node.name == "Fruit"]
    assert [(node.role, node.description) for node in found] == [("button", "Apple")], found


def check_placeholder_is_not_read(page: Page) -> None:
    wait_for_text(page, "Your name")
    nodes = accessibility_nodes(page)
    for hint in ("Your name", "Password", "Search"):
        read = [node.role for node in nodes if node.name == hint]
        assert read == ["textbox"], f"{hint!r} names the field and is not read again: {read}"


def check_rtl_text_side(page: Page) -> None:
    """Placeholder, typed text and caret start on the left, as they do on GPU hosts."""
    by_role(page, "button", "Flip").click()
    wait_frames(page, 5)
    field = by_role(page, "textbox", "Your name")
    box = field.bounding_box()
    hint = page.get_by_text("Your name", exact=True).bounding_box()
    assert box is not None and hint is not None
    assert abs(hint["x"] - box["x"] - 8) < 1, f"Placeholder at {hint}, field at {box}"
    field.click()
    page.keyboard.type("WWWW")
    wait_frames(page, 5)
    width = field.evaluate(
        """element => {
            const context = document.createElement('canvas').getContext('2d');
            context.font = getComputedStyle(element).font;
            return context.measureText(element.value).width;
        }"""
    )
    for app_direction in ("ltr", "rtl"):  # an RTL locale sets the latter
        page.locator("#cuju-root").evaluate(
            "(element, direction) => { element.dir = direction; }", app_direction
        )
        page.mouse.click(box["x"] + 8 + width / 2, box["y"] + box["height"] / 2)
        selection_index = field.evaluate("element => element.selectionStart")
        assert selection_index == 2, (
            f"{app_direction}: the middle of text on the left is character 2, not {selection_index}"
        )


def check_text_is_read_once(page: Page) -> None:
    nodes = [node for node in accessibility_nodes(page) if node.role != "InlineTextBox"]
    for text in ("Bar title", "Back", "Forward"):
        found = [node.role for node in nodes if node.name == text]
        want = ["StaticText"] if text == "Bar title" else ["button"]
        assert found == want, f"{text!r} is read as {found}"
    assert not [node for node in nodes if node.role in ("image", "img", "Canvas")], "Unnamed images"
    # A control that is painted keeps its text inside, like a native button.
    assert [node.role for node in nodes if node.name == "Add"] == ["button", "StaticText"]


def check_reading_order(page: Page) -> None:
    """`Back` and `Forward` have no paint node, the title and the search box between them do."""
    names = [node.name for node in accessibility_nodes(page) if node.role in ("button", "textbox", "StaticText")]
    bar = names[names.index("Bar title") : names.index("Add")]
    assert bar == ["Bar title", "Back", "Search", "Forward"], f"The bar is read as {bar}"


# What Chromium dispatches when a screen reader activates an element (recorded over AT-SPI): the
# press is aimed at the element itself, also where the mouse would hit something else.
IMITATED_PRESS = """element => {
  const eventOptions = { bubbles: true, cancelable: true, composed: true };
  const box = element.getBoundingClientRect();
  eventOptions.clientX = box.x + box.width / 2;
  eventOptions.clientY = box.y + box.height / 2;
  element.focus();
  const pointer = { ...eventOptions, pointerId: 1, pointerType: 'mouse', width: 1, height: 1, pressure: 0 };
  element.dispatchEvent(new PointerEvent('pointerdown', { ...pointer, buttons: 1 }));
  element.dispatchEvent(new MouseEvent('mousedown', { ...eventOptions, detail: 1, buttons: 1 }));
  element.dispatchEvent(new PointerEvent('pointerup', pointer));
  element.dispatchEvent(new MouseEvent('mouseup', { ...eventOptions, detail: 1 }));
  element.dispatchEvent(new PointerEvent('click', { ...pointer, detail: 1 }));
}"""


def counters(page: Page) -> dict[str, int]:
    words = page.get_by_text("clicks ").first.inner_text().split()
    return {key: int(value) for key, value in zip(words[::2], words[1::2], strict=True)}


def expect_clicks(page: Page, expected: int, what: str) -> None:
    wait_frames(page, 5)
    got = counters(page)["clicks"]
    assert got == expected, f"{what}: {got} clicks, expected {expected}"


def click_listeners(page: Page, expression: str) -> set[str]:
    devtools_session = page.context.new_cdp_session(page)
    found = devtools_session.send("Runtime.evaluate", {"expression": expression})["result"]
    entries = devtools_session.send("DOMDebugger.getEventListeners", {"objectId": found["objectId"]})
    devtools_session.detach()
    types = {entry["type"] for entry in entries["listeners"]}
    return types & {"click", "mousedown", "mouseup", "dblclick"}


def offers_action(page: Page, role: str, name: str) -> bool:
    """Chromium lets assistive technology activate an element only if it listens for clicks."""
    button = f"document.querySelector('[role={role}][aria-label=\"{name}\"]')"
    return "click" in click_listeners(page, button)


def check_activation_without_pointer(page: Page) -> None:
    """`Add` is painted, `Forward` is drawn by its container, the others handle clicks themselves."""
    clicks = 0
    controls = ("Add", "button"), ("Forward", "button"), ("Repeat", "button")
    for name, role in (*controls, ("Item", "menuitem"), ("the docs", "link")):
        button = by_role(page, role, name)
        clicks += 1
        button.evaluate("element => element.click()")
        expect_clicks(page, clicks, f"{name}: click()")
        clicks += 1
        button.evaluate(IMITATED_PRESS)
        expect_clicks(page, clicks, f"{name}: activated by a screen reader")
        assert offers_action(page, role, name), f"{name} offers no action"
    disabled_button = by_role(page, "button", "Off")
    disabled_button.evaluate("element => element.click()")
    disabled_button.evaluate(IMITATED_PRESS)
    expect_clicks(page, clicks, "Off is disabled")
    assert not offers_action(page, "button", "Off"), "Off is disabled but offers an action"
    for expression in ("document", "document.getElementById('cuju-root')"):
        # Chromium would announce everything inside as clickable, plain text included. (The same
        # goes for `window`, but Playwright itself listens there.)
        found = click_listeners(page, expression)
        assert not found, f"{expression} listens for {found}"


def check_real_input_activates_once(page: Page) -> None:
    devtools_session = page.context.new_cdp_session(page)
    clicks = 0
    for name in ("Add", "Forward"):
        x, y = center(page, name)
        page.mouse.click(x, y)
        clicks += 1
        expect_clicks(page, clicks, f"{name}: mouse")
        finger = [{"x": x, "y": y}]
        devtools_session.send("Input.dispatchTouchEvent", {"type": "touchStart", "touchPoints": finger})
        wait_frames(page, 3)
        devtools_session.send("Input.dispatchTouchEvent", {"type": "touchEnd", "touchPoints": []})
        clicks += 1
        expect_clicks(page, clicks, f"{name}: touch")
        tab_to(page, name)
        for key in ("Enter", "Space"):
            press(page, key)
            clicks += 1
            expect_clicks(page, clicks, f"{name}: {key}")


def tap(devtools_session: CDPSession, x: float, y: float) -> None:
    devtools_session.send(
        "Input.dispatchTouchEvent", {"type": "touchStart", "touchPoints": [{"x": x, "y": y}]}
    )
    devtools_session.send("Input.dispatchTouchEvent", {"type": "touchEnd", "touchPoints": []})


def center(page: Page, name: str) -> tuple[float, float]:
    box = by_role(page, "button", name).bounding_box()
    assert box is not None
    return box["x"] + box["width"] / 2, box["y"] + box["height"] / 2


def check_taps_during_a_slow_frame(page: Page) -> None:
    """Frames wait until all touches have arrived; each tap still counts."""
    devtools_session = page.context.new_cdp_session(page)
    page.evaluate(
        """() => {
            const originalRequestAnimationFrame = window.requestAnimationFrame;
            const held = [];
            window.requestAnimationFrame = (frame) => held.push(frame);
            window.releaseFrames = () => {
                window.requestAnimationFrame = originalRequestAnimationFrame;
                held.forEach((frame) => originalRequestAnimationFrame.call(window, frame));
            };
        }"""
    )
    for name in ("Add", "Forward"):
        tap(devtools_session, *center(page, name))
    page.evaluate("() => window.releaseFrames()")
    wait_frames(page, 10)
    expect_clicks(page, 2, "Two taps in one slow frame")


def check_press_keeps_focus(page: Page) -> None:
    """The browser focuses the container when a control it does not see is pressed."""
    devtools_session = page.context.new_cdp_session(page)
    clicks = 0
    tab_to(page, "Forward")
    x, y = center(page, "Forward")
    for how, press_it in (
        ("mouse", page.mouse.click),
        ("touch", lambda x, y: tap(devtools_session, x, y)),
    ):
        press_it(x, y)
        page.wait_for_timeout(500)
        clicks += 1
        expect_clicks(page, clicks, how)
        assert focused(page) == "Forward", f"{how}: focus moved to {focused(page)!r}"
        press(page, "Enter")
        clicks += 1
        expect_clicks(page, clicks, f"Enter after {how}")
    page.locator("#cuju-root").focus()
    page.wait_for_timeout(200)
    assert focused(page) == "Forward", f"No frame was due: focus stays on {focused(page)!r}"
    # Focus that really moves is left where it goes.
    by_role(page, "textbox", "Your name").click()
    page.keyboard.type("ab")
    wait_frames(page, 5)
    assert focused(page) == "Your name", f"The text field lost focus to {focused(page)!r}"
    assert by_role(page, "textbox", "Your name").input_value() == "ab"
    page.evaluate(
        """() => {
            const outside = document.createElement('input');
            outside.id = 'outside';
            document.body.append(outside);
            outside.focus();
        }"""
    )
    page.mouse.move(x, y)
    wait_frames(page, 5)
    assert focused(page) == "outside", f"The app took focus from the page: {focused(page)!r}"


def check_control_stops_painting_itself(page: Page) -> None:
    """Whether `Morph` has a paint node makes no difference to its role, name, focus or action."""
    morph = by_role(page, "button", "Morph")
    flat = center(page, "Flat")
    for clicks, painted in enumerate((True, False, True), start=1):
        stand_ins = morph.evaluate_all(
            "elements => elements.map(element => element.hasAttribute('data-cuju-a11y-stand-in'))"
        )
        assert stand_ins == [not painted], f"painted {painted}: stand-ins {stand_ins}"
        nodes = [node for node in accessibility_nodes(page) if (node.role, node.name) == ("button", "Morph")]
        assert len(nodes) == 1, f"painted {painted}: {nodes}"
        tab_to(page, "Morph")
        press(page, "Enter")
        expect_clicks(page, clicks, f"painted {painted}: Enter")
        page.mouse.click(*flat)
        wait_frames(page, 5)


def check_focus_set_from_outside(page: Page) -> None:
    """Focus moved by assistive technology is the focus the app's keyboard handling uses."""
    for clicks, name in enumerate(("Forward", "Add"), start=1):
        by_role(page, "button", name).evaluate("element => element.focus()")
        wait_frames(page, 5)
        assert focused(page) == name, f"Focus is on {focused(page)!r}"
        press(page, "Enter")
        expect_clicks(page, clicks, f"{name}: Enter")


def check_slider_steps(page: Page) -> None:
    """Chromium turns "increase" into an arrow key on the slider, without focusing it."""
    slider = page.get_by_role("slider")
    start = counters(page)["level"]
    for key, sign in (("ArrowRight", 1), ("ArrowLeft", 0)):
        slider.evaluate(
            "(element, key) => ['keydown', 'keyup'].forEach("
            "eventType => element.dispatchEvent(new KeyboardEvent(eventType, { key, bubbles: true })))",
            key,
        )
        wait_frames(page, 5)
        level = counters(page)["level"]
        assert (level > start) == bool(sign), f"{key}: level {level}, started at {start}"
    assert level == start, f"level {level}, started at {start}"


CHECKS = (
    check_focus_survives_disabling,
    check_focus_survives_reordering,
    check_stand_in_position,
    check_text_fields,
    check_button_value,
    check_placeholder_is_not_read,
    check_rtl_text_side,
    check_text_is_read_once,
    check_reading_order,
    check_activation_without_pointer,
    check_real_input_activates_once,
    check_taps_during_a_slow_frame,
    check_press_keeps_focus,
    check_control_stops_painting_itself,
    check_focus_set_from_outside,
    check_slider_steps,
)


def run_suite_a11y(browser: Browser, temporary_root: pathlib.Path) -> None:
    print("[E2E a11y] Building & testing web/tests/a11y_app.clvr (--target web)...", flush=True)
    app_directory = temporary_root / "a11y_app"
    output_directory = temporary_root / "out_a11y_app"
    run_command(
        [
            str(CUJU_BINARY),
            "new",
            "a11y_app",
            "--dir",
            str(app_directory),
            "--cuju-path",
            str(REPO_ROOT),
        ]
    )
    shutil.copyfile(APP_SOURCE, app_directory / "src" / "main.clvr")
    run_command(
        [
            str(CUJU_BINARY),
            "build",
            str(app_directory),
            "--target",
            "web",
            "--out-dir",
            str(output_directory),
        ]
    )

    failures: list[str] = []
    with serve_directory(output_directory) as base_url:
        for check in CHECKS:
            context = browser.new_context(viewport={"width": 960, "height": 640})
            page = context.new_page()
            page_errors, console_errors = attach_error_collectors(page)
            try:
                page.goto(f"{base_url}/", wait_until="networkidle")
                page.evaluate("() => window.__cujuReady")
                wait_frames(page, 3)
                page.locator("#cuju-root").focus()
                check(page)
                assert_zero_errors(page_errors, console_errors, check.__name__)
            except AssertionError as error:
                failures.append(f"{check.__name__}: {error}")
            finally:
                context.close()
    assert not failures, "\n".join(["[a11y]", *failures])
    print(f"  -> [OK] {len(CHECKS)} accessibility checks passed!")


if __name__ == "__main__":
    from e2e_chromium import main as chromium_main

    sys.exit(chromium_main(["--suite", "a11y"]))
