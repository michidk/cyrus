import { test } from 'node:test';
import assert from 'node:assert/strict';
import { checkView, submitCaptureInstall, captureNativeFrame, synchronizeStaticSky } from '../matched-capture.mjs';

test('matching quaternion signs describe the same capture orientation', () => {
  checkView([1, 2, 3, 0, 0, 0, 1], [1, 2, 3, 0, 0, 0, -1]);
});
test('an unrelated world camera cannot produce an accepted triplet', () => {
  assert.throws(() => checkView([1, 2, 3, 0, 0, 0, 1], [4, 2, 3, 0, 0, 0, 1]), /position/);
  assert.throws(() => checkView([1, 2, 3, 0, 0, 0, 1], [1, 2, 3, 0, 1, 0, 0]), /orientation/);
  assert.throws(() => checkView([1, 2, 3, 0, 0, 0, 1], null), /absent/);
});

test('an existing capture label fails before invoking any game', async () => {
  const { mkdtempSync, mkdirSync, writeFileSync, rmSync } = await import('node:fs');
  const { tmpdir } = await import('node:os');
  const { capture } = await import('../matched-capture.mjs');
  const before = process.cwd();
  const previousState = process.env.CYRUS_DEV_DIR;
  const directory = mkdtempSync(`${tmpdir()}/cyrus-capture-test-`);
  try {
    process.chdir(directory);
    writeFileSync('fixture.json', JSON.stringify({version: 1, world: 'TEST', view: [0, 0, 0, 0, 0, 0, 1], viewport: [640, 480], settle_ms: 0}));
    process.env.CYRUS_DEV_DIR = `${directory}/state`;
    mkdirSync('state/captures/existing', {recursive: true});
    await assert.rejects(capture('fixture.json', 'existing'), /capture already exists/);
  } finally {
    process.chdir(before);
    if (previousState === undefined) delete process.env.CYRUS_DEV_DIR;
    else process.env.CYRUS_DEV_DIR = previousState;
    rmSync(directory, {recursive: true, force: true});
  }
});

test('capture submits the explicitly selected server and rejects a different remembered location', () => {
  let submissions = 0;
  const picker = { requestSubmit() { submissions++; } };
  const input = { value: 'https://example.test/original/' };
  globalThis.location = { href: 'https://example.test/?install=https://example.test/original/' };
  globalThis.document = { getElementById(id) { return id === 'install-picker' ? picker : input; } };
  try {
    assert.equal(submitCaptureInstall('https://example.test/original/'), true);
    assert.equal(submissions, 1);
    input.value = 'https://different.test/original/';
    assert.throws(() => submitCaptureInstall('https://example.test/original/'), /explicitly supplied server/);
    assert.equal(submissions, 1);
    document.getElementById = () => null;
    assert.equal(submitCaptureInstall('https://example.test/original/'), false);
  } finally {
    delete globalThis.document;
    delete globalThis.location;
  }
});

test('native image uses its owning render receipt rather than an earlier polled state', async () => {
  const state = {scene: 'ISLAND', scripts: {ordinary_updates: 10}};
  const boundary = {scene: 'ISLAND', ready: true, execution: 'running', generation: 1,
    event: 'render_frame', phase: 'render_extraction', render_frame: 17, update: 13,
    elapsed_scale: 4608, normal_frame_rate: 12, game_seconds: 1.5};
  const response = {captured: true, path: 'frame.png', boundary};
  const send = async request => {
    assert.deepEqual(request, {type: 'capture_gameplay_frame', path: 'frame.png'});
    return response;
  };
  assert.deepEqual(await captureNativeFrame(state, 1, 'frame.png', send), response);
  assert.equal(response.boundary.update, 13);
  for (const bad of [
    {path: 'frame.png'},
    {...response, path: 'other.png'},
    {...response, boundary: {...boundary, scene: 'START'}},
    {...response, boundary: {...boundary, generation: 2}},
    {...response, boundary: {...boundary, phase: 'polled'}},
    {...response, boundary: {...boundary, elapsed_scale: 4609}},
    {...response, boundary: {...boundary, ready: false}},
    {...response, boundary: {...boundary, update: 9}},
    {...response, boundary: {...boundary, render_frame: 0}},
  ]) await assert.rejects(captureNativeFrame(state, 1, 'frame.png', async () => bad));
});

test('matched actor capture rejects a changed presented pose despite matching polled state', async () => {
  const pose = {name: 'CYRUS', frame_reference: 412, position: [100, -200, 300], angles: [0, 512, 0]};
  const player = {name: pose.name, animation: {current_group: 0, frame: pose.frame_reference},
    spatial: {effective: {position: pose.position, angles: pose.angles}}};
  const state = {scene: 'START', scripts: {ordinary_updates: 10}, player};
  const boundary = {scene: 'START', ready: true, execution: 'running', generation: 1,
    event: 'render_frame', phase: 'render_extraction', render_frame: 17, update: 13,
    elapsed_scale: 4608, normal_frame_rate: 12, game_seconds: 1.5, player};
  const response = {captured: true, path: 'actor.png', boundary};
  const take = (actual, expected = pose) => captureNativeFrame(state, 1, 'actor.png',
    async () => ({...response, boundary: {...boundary, player: actual}}), expected);
  assert.deepEqual(await take(player), response);
  for (const actual of [null, {...player, name: 'OTHER'},
    {...player, animation: {current_group: 0, frame: 413}},
    {...player, animation: {current_group: 0}},
    {...player, spatial: {effective: {...player.spatial.effective, position: [101, -200, 300]}}},
    {...player, spatial: {effective: {...player.spatial.effective, angles: [0, 513, 0]}}},
  ]) await assert.rejects(take(actual), /actor pose/);
  for (const expected of [{...pose, frame: 12}, {...pose, frame_reference: null}, {...pose, position: [100, -200]},
    {...pose, angles: [0, NaN, 0]}, {...pose, name: ''},
    {name: pose.name, frame: 12, position: pose.position, angles: pose.angles},
    {name: pose.name, frame: 412, position: pose.position, angles: pose.angles}]) {
    await assert.rejects(take(player, expected), /actor pose/);
  }
});


test('static sky synchronization stops motion before setting the measured offsets', async () => {
  const calls = [];
  const send = async command => {
    calls.push(command);
    return {console: {lines: [{report: true, text: 'fxskyspeed = 0'}]}};
  };
  await synchronizeStaticSky(17, [1.5, -2], send);
  assert.deepEqual(calls, [
    {type: 'console', line: 'fxskyspeed 0'},
    {type: 'console', open: false},
    {type: 'set_sky_scroll', direction: 17, offset: [1.5, -2]},
  ]);
});

test('failed or malformed static sky admission cannot submit offsets', async () => {
  const calls = [];
  const send = async command => {
    calls.push(command);
    return {console: {lines: [
      {report: true, text: 'fxskyspeed = 0'},
      {report: true, text: 'sky is still loading'},
    ]}};
  };
  await assert.rejects(synchronizeStaticSky(0, [0, 0], send), /did not succeed/);
  assert.equal(calls.length, 1);
  for (const [direction, offset] of [[2048, [0, 0]], [0, [NaN, 0]], [0, [257, 0]]]) {
    await assert.rejects(synchronizeStaticSky(direction, offset, send));
  }
  assert.equal(calls.length, 1);
});

test('original adapters may be external or ignored, but tracked sources and their aliases reject', async () => {
  const {mkdtempSync, mkdirSync, writeFileSync, symlinkSync, rmSync, realpathSync} = await import('node:fs');
  const {tmpdir} = await import('node:os');
  const {execFileSync} = await import('node:child_process');
  const path = await import('node:path');
  const {localOriginalAdapter} = await import('../matched-capture.mjs');
  const temporary = mkdtempSync(path.join(tmpdir(), 'cyrus-adapter-'));
  const checkout = path.join(temporary, 'source');
  mkdirSync(checkout);
  try {
    execFileSync('git', ['init', '-q', checkout]);
    const tracked = path.join(checkout, 'tracked.py');
    writeFileSync(tracked, '# fixture\n');
    execFileSync('git', ['-C', checkout, 'add', 'tracked.py']);
    const ignored = path.join(checkout, 'local-tools');
    mkdirSync(ignored);
    writeFileSync(path.join(checkout, '.gitignore'), 'local-tools/\n');
    const adapter = path.join(ignored, 'adapter.py');
    writeFileSync(adapter, '# fixture\n');
    const outside = path.join(temporary, 'outside.py');
    writeFileSync(outside, '# fixture\n');
    assert.equal(localOriginalAdapter(adapter, checkout), realpathSync(adapter));
    assert.equal(localOriginalAdapter(outside, checkout), realpathSync(outside));
    assert.throws(() => localOriginalAdapter(tracked, checkout), /must remain untracked/);
    const untracked = path.join(checkout, 'untracked.py');
    writeFileSync(untracked, '# fixture\n');
    assert.throws(() => localOriginalAdapter(untracked, checkout), /must be ignored/);
    symlinkSync(tracked, path.join(ignored, 'alias.py'));
    assert.throws(() => localOriginalAdapter(path.join(ignored, 'alias.py'), checkout), /must remain untracked/);
  } finally {
    rmSync(temporary, {recursive: true, force: true});
  }
});
