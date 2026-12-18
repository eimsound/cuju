import { after, before, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fileSystem from 'node:fs';
import operatingSystem from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  CUJU_PROTOCOL_VERSION,
  NATIVE_TEXT_EVENT_REPLACE,
  POINTER_BTN_PRIMARY,
  RENDER_MODE_PAINT_SINK,
  decodePaintOps,
} from '../src/protocol.js';
import { CujuWasmHost } from '../src/wasm_host.js';
import { mountCujuApp } from '../src/web_platform.js';
import { MockDocument, collectAllText, queryAllByTag } from './mock_dom.mjs';

const CURRENT_DIRECTORY = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(CURRENT_DIRECTORY, '..', '..');
const GALLERY_ENTRY = path.join(REPO_ROOT, 'examples', 'gallery', 'src', 'main.clvr');

function compileGalleryToWasm(temporaryDirectory) {
  const cSourcePath = path.join(temporaryDirectory, 'gallery.c');
  const objectPath = path.join(temporaryDirectory, 'gallery.o');
  const wasmPath = path.join(temporaryDirectory, 'gallery.wasm');

  execFileSync('clever', ['wasm-c', GALLERY_ENTRY, '--caps=host', '--trap=return', '-o', cSourcePath], {
    cwd: REPO_ROOT,
    stdio: 'pipe',
  });

  const cSource = fileSystem.readFileSync(cSourcePath, 'utf8');
  const clangArguments = [
    '--target=wasm32',
    '-mcpu=mvp',
    '-mmultivalue',
    '-Xclang',
    '-target-abi',
    '-Xclang',
    'experimental-mv',
    '-std=c11',
    '-ffreestanding',
    '-nostdlib',
    '-O2',
  ];
  if (cSource.includes('compile with -msimd128')) {
    clangArguments.push('-msimd128');
  }
  clangArguments.push('-c', '-x', 'c', cSourcePath, '-o', objectPath);

  execFileSync('clang', clangArguments, { cwd: REPO_ROOT, stdio: 'pipe' });
  execFileSync(
    'wasm-ld',
    [
      '--no-entry',
      '--stack-first',
      '-z',
      'stack-size=262144',
      '--initial-heap=65536',
      '--export=__heap_base',
      '--export=__data_end',
      objectPath,
      '-o',
      wasmPath,
    ],
    { cwd: REPO_ROOT, stdio: 'pipe' }
  );

  return fileSystem.readFileSync(wasmPath);
}

function clickNodeCenter(runtime, testId) {
  const node = runtime.paintSink.findNodeByTestId(testId);
  assert.ok(node, `Expected retained node with data-testid="${testId}"`);
  const centerX = node.x + node.width * 0.5;
  const centerY = node.y + node.height * 0.5;
  runtime.stepOnce([{ type: 'PointerMove', x: centerX, y: centerY, mods: 0 }]);
  runtime.stepOnce([
    { type: 'PointerDown', x: centerX, y: centerY, button: POINTER_BTN_PRIMARY, clickCount: 1, mods: 0 },
  ]);
  return runtime.stepOnce([
    { type: 'PointerUp', x: centerX, y: centerY, button: POINTER_BTN_PRIMARY, mods: 0 },
  ]);
}

function assertOverviewRetentionAndClick(runtime, document, container) {
  // 1. Initial Overview frame & ABI verification
  assert.equal(runtime.wasmHost.abiVersion(), CUJU_PROTOCOL_VERSION);
  assert.equal(runtime.title, 'Cuju Gallery');
  assert.equal(document.title, 'Cuju Gallery');
  assert.equal(queryAllByTag(container, 'canvas').length, 0, 'ZERO full-screen <canvas> allowed');

  const initialText = collectAllText(container).join(' ');
  assert.ok(initialText.includes('Count: 0'), `Expected Count: 0 in DOM, got: ${initialText}`);

  // Verify live A11yDiffOp stream applied ARIA roles/labels onto retained DOM nodes
  const incrementButton = runtime.paintSink.findNodeByTestId('gallery.btn.inc');
  assert.ok(incrementButton, 'Expected retained + button node');
  assert.equal(incrementButton.element.getAttribute('role'), 'button');
  assert.equal(incrementButton.element.getAttribute('aria-label'), '+');

  const memoNodeBefore = runtime.paintSink.findNodeByTestId('gallery.memo.info');
  assert.ok(memoNodeBefore, 'Expected retained memo panel node gallery.memo.info');
  const memoElementBefore = memoNodeBefore.element;

  // 2. Idle step must emit RetainNode and preserve exact DOM element identity (===)
  const idleResult = runtime.stepOnce([]);
  assert.ok(
    idleResult.paintStats.retainCount > 0,
    `Expected idle frame RetainNode hits > 0, got ${idleResult.paintStats.retainCount}`
  );
  const memoNodeAfter = runtime.paintSink.findNodeByTestId('gallery.memo.info');
  assert.strictEqual(memoNodeAfter.element, memoElementBefore, 'RetainNode must keep DOM element identical');

  // 3. Click '+' button -> counter increments and SetTitle updates document.title
  clickNodeCenter(runtime, 'gallery.btn.inc');
  // Step one more frame to ensure rendered text reflects updated model
  runtime.stepOnce([]);
  const textAfterClick = collectAllText(container).join(' ');
  assert.ok(textAfterClick.includes('Count: 1'), `Expected Count: 1 after click, got: ${textAfterClick}`);
  assert.equal(runtime.title, 'Cuju Gallery (clicks=1)');
  assert.equal(document.title, 'Cuju Gallery (clicks=1)');
}

function assertTextVectorAndPopupPages(runtime, container) {
  // 4. Switch to Text / IME page -> PlaceTextField mounts real retained <input>
  clickNodeCenter(runtime, 'gallery.nav.text');
  runtime.stepOnce([]);

  const inputs = queryAllByTag(container, 'input');
  assert.ok(inputs.length >= 1, 'Expected PlaceTextField to mount a real native <input>');
  assert.ok(runtime.textFieldHost.size >= 1, 'Expected NativeTextFieldHost to track active field');

  // Emit a NativeTextFieldEvent edit back into Clever and confirm it round-trips
  const fieldId = BigInt(inputs[0].getAttribute('data-cuju-text-field'));
  runtime.stepOnce([
    {
      type: 'NativeTextFieldEvent',
      fieldId,
      kind: NATIVE_TEXT_EVENT_REPLACE,
      selStart: 0,
      selEnd: 9,
      text: 'Cuju Web!',
    },
  ]);
  runtime.stepOnce([]);
  assert.equal(inputs[0].value, 'Cuju Web!');

  // 5. Switch to Vector page -> DefinePath + DrawPath -> <svg><defs><path> + <use>
  clickNodeCenter(runtime, 'gallery.nav.vector');
  runtime.stepOnce([]);

  assert.ok(
    runtime.paintSink.defsElement.childNodes.length >= 1,
    'Expected DefinePath to register SVG <path> in shared <defs>'
  );
  const useElements = queryAllByTag(container, 'use');
  assert.ok(useElements.length >= 1, 'Expected DrawPath to render inline <svg><use>');
  assert.equal(queryAllByTag(container, 'canvas').length, 0, 'Vector page must use SVG, not <canvas>');

  // Switch back to Overview to verify counter still intact & exercise OpenPopup/ClosePopup
  clickNodeCenter(runtime, 'gallery.nav.overview');
  runtime.stepOnce([]);
  assert.ok(collectAllText(container).join(' ').includes('Count: 1'));

  // Open Menu popup via PlatformCmd.OpenPopup -> dedicated popup overlay root
  clickNodeCenter(runtime, 'gallery.btn.menu');
  runtime.stepOnce([]);
  assert.ok(
    runtime.getStats().activePopups >= 1,
    'Clicking Menu button should open a popup in popupOverlayRoot'
  );
  // Close popup by clicking Menu button again
  clickNodeCenter(runtime, 'gallery.btn.menu');
  runtime.stepOnce([]);
  assert.equal(runtime.getStats().activePopups, 0);
}

function assertNoLeakOverHundredFrames(runtime) {
  // 6. Multi-frame leak check (100 consecutive frames)
  const memoryBefore = runtime.wasmHost.getMemoryStats();
  for (let i = 0; i < 100; i++) {
    runtime.stepOnce([{ type: 'Tick', timestampMs: BigInt(1000 + i * 16) }]);
  }
  const memoryAfter = runtime.wasmHost.getMemoryStats();
  assert.equal(memoryAfter.liveHandles, 0, `Expected 0 leaked handles, got ${memoryAfter.liveHandles}`);
  assert.equal(
    memoryAfter.allocatedHandles,
    memoryAfter.droppedHandles,
    'Every allocated Wasm ClvBlock handle must be dropped'
  );
  assert.ok(
    memoryAfter.memoryByteLength <= memoryBefore.memoryByteLength + 65536 * 2,
    `Linear memory should remain bounded across 100 idle frames (before=${memoryBefore.memoryByteLength}, after=${memoryAfter.memoryByteLength})`
  );
}

function assertTrapRecoveryKeepsState(runtime, container, trapsSeen) {
  // 7. Deterministic trap recovery (renderMode = 99 triggers trap in gallery cuju_step)
  const trapResult = runtime.triggerTrapTest();
  assert.equal(trapResult.recovered, true, 'Trap must trigger automatic recovery');
  assert.ok(trapResult.trapInfo !== null);
  assert.notEqual(trapResult.trapInfo.trapStatus, 0);
  assert.equal(trapResult.trapInfo.restoredFromSnapshot, true);
  assert.equal(trapsSeen.length, 1);

  // Dev Error Overlay is displayed & accessible, then dismissible
  assert.ok(runtime.errorOverlayElement !== null, 'Dev Error Overlay must be rendered on trap');
  assert.equal(runtime.errorOverlayElement.getAttribute('role'), 'alert');
  runtime.dismissErrorOverlay();
  assert.equal(runtime.errorOverlayElement, null);

  // Application state (Count: 1) survived trap recovery + full rebuild!
  const textAfterTrap = collectAllText(container).join(' ');
  assert.ok(
    textAfterTrap.includes('Count: 1'),
    `Expected restored snapshot to preserve Count: 1 after trap, got: ${textAfterTrap}`
  );

  // Subsequent normal interaction after recovery works seamlessly
  clickNodeCenter(runtime, 'gallery.btn.inc');
  runtime.stepOnce([]);
  assert.ok(collectAllText(container).join(' ').includes('Count: 2'));
  assert.equal(runtime.wasmHost.getMemoryStats().liveHandles, 0);
}

describe('Live Clever Gallery Wasm32 -> Web Native DOM integration', () => {
  let temporaryDirectory;
  let wasmBytes;

  before(() => {
    temporaryDirectory = fileSystem.mkdtempSync(path.join(operatingSystem.tmpdir(), 'cuju-web-wasm-'));
    wasmBytes = compileGalleryToWasm(temporaryDirectory);
    assert.ok(wasmBytes.byteLength > 1024, 'Compiled gallery.wasm must be non-empty');
  });

  after(() => {
    if (temporaryDirectory) {
      fileSystem.rmSync(temporaryDirectory, { recursive: true, force: true });
    }
  });

  it('mounts Overview, retains DOM nodes across idle frames, handles click, Text/IME PlaceTextField, Vector SVG paths, 100-frame leak check, and deterministic trap recovery', async () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const trapsSeen = [];
    const runtime = await mountCujuApp(container, {
      wasm: wasmBytes,
      document,
      window: document.defaultView,
      width: 900,
      height: 640,
      scale: 1.0,
      darkMode: false,
      autoSchedule: false,
      devMode: true,
      onTrap: (trapInformation) => trapsSeen.push(trapInformation),
    });

    try {
      assertOverviewRetentionAndClick(runtime, document, container);
      assertTextVectorAndPopupPages(runtime, container);
      assertNoLeakOverHundredFrames(runtime);
      assertTrapRecoveryKeepsState(runtime, container, trapsSeen);
    } finally {
      runtime.dispose();
    }
  });

  it('CujuWasmHost directly decodes valid PaintOp stream and handles trap without autoRecover', async () => {
    const host = await CujuWasmHost.load(wasmBytes, { autoRecover: false });
    try {
      host.init(800, 600, 1.0, true);
      const frame = host.step(new Uint8Array(0), RENDER_MODE_PAINT_SINK);
      const operations = decodePaintOps(frame.paintSinkBytes);
      assert.ok(operations.length > 0);
      assert.equal(operations[0].type, 'Reset');
      assert.ok(operations.some((operation) => operation.type === 'FrameClear'));
      assert.equal(host.getMemoryStats().liveHandles, 0);

      // With autoRecover: false, trap throws CujuTrapError and still resets Wasm cleanly
      assert.throws(() => host.step(new Uint8Array(0), 99), /Wasm trap during cuju_step/);
      assert.equal(host.getMemoryStats().resetCount, 1);
    } finally {
      host.dispose();
    }
  });
});
