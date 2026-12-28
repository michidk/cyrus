import assert from 'node:assert/strict';
import * as movie from '../../../crates/cyrus-startup/src/movie_stream.js';

let clock = 0;
Object.defineProperty(globalThis, 'performance', { value: { now: () => clock } });
const audios = [];
globalThis.Audio = class {
    constructor(url) {
        this.url = url;
        this.readyState = 0;
        this.seeking = false;
        this.currentTime = 0;
        this.paused = true;
        this.playCount = 0;
        audios.push(this);
    }
    play() { this.paused = false; this.playCount++; return Promise.resolve(); }
    pause() { this.paused = true; }
    removeAttribute() { this.removed = true; }
    load() { this.loaded = true; }
};
let reads = 0, aborted = 0;
globalThis.fetch = async (_, { signal }) => {
    signal.addEventListener('abort', () => { aborted++; });
    return { ok: true, body: { getReader: () => ({ read: async () => {
        reads++;
        return reads <= 10 ? { value: new Uint8Array(1024 * 1024).fill(reads), done: false } : { done: true };
    } }) } };
};
const settle = () => new Promise(resolve => setImmediate(resolve));
const id = movie.openMovie('/cache/0.smk', false);
await settle();
assert.equal(reads, 2, 'fetch must apply backpressure before the complete movie');
assert.equal(movie.movieChunk(id).length, 256 * 1024);
await settle();
assert.equal(reads, 3, 'consuming a chunk must resume the fetch');
assert.equal(movie.movieReady(id), true);
movie.movieVideoEnd(id, 1);
movie.playMovie(id);
clock = 250;
assert.equal(movie.movieTime(id), 0.25);
clock = 2000;
assert.equal(movie.movieTime(id), 1, 'the clock must freeze on video underrun');
movie.movieVideoEnd(id, 2);
clock = 2250;
assert.equal(movie.movieTime(id), 1.25, 'buffering must resume without jumping over missing frames');
movie.seekMovie(id, 5);
movie.movieVideoEnd(id, 6);
movie.playMovie(id);
clock = 2500;
assert.equal(movie.movieTime(id), 5.25);
movie.closeMovie(id);
await settle();
assert.equal(aborted, 1, 'closing a movie must cancel its download');

reads = 0;
const soundId = movie.openMovie('/cache/1.smk', true, 10, 0.1);
const sound = audios.at(-1);
assert.equal(sound.url, '/cache/1.wav');
assert.equal(movie.movieReady(soundId), false, 'wait for the first audio data');
sound.readyState = 2;
assert.equal(movie.movieReady(soundId), true);
movie.movieVideoEnd(soundId, 1);
movie.playMovie(soundId);
await settle();
assert.equal(sound.paused, false);
sound.currentTime = 1;
assert.equal(movie.movieTime(soundId), 1);
assert.equal(sound.paused, true, 'pause audio when video data ends');
movie.movieVideoEnd(soundId, 2);
await settle();
assert.equal(sound.paused, false);
movie.seekMovie(soundId, 10);
assert.equal(sound.currentTime, 10);
assert.equal(sound.paused, true);
sound.seeking = true;
assert.equal(movie.movieReady(soundId), false);
sound.seeking = false;
assert.equal(movie.movieReady(soundId), true);
sound.duration = 20;
sound.onloadedmetadata();
assert.equal(movie.movieError(soundId), 'audio: cache/header duration mismatch; re-export startup');
sound.error = { message: 'bad WAV' };
sound.onerror();
assert.equal(movie.movieError(soundId), 'audio: bad WAV');
sound.ended = true;
sound.currentTime = 10.9998;
movie.movieVideoEnd(soundId, 11);
const playsAtEnd = sound.playCount;
movie.playMovie(soundId);
await settle();
assert.equal(sound.playCount, playsAtEnd, 'finished audio must not restart while the final video frame arrives');
assert.equal(movie.movieTime(soundId), 11, 'audio sample rounding must not prevent video completion');
movie.closeMovie(soundId);
await settle();
assert.equal(sound.removed, true);
assert.equal(sound.loaded, true);
assert.equal(aborted, 2);
console.log('movie stream: backpressure, underruns, seeking, audio failures and cancellation passed');

const contexts = [];
globalThis.AudioContext = class {
    constructor() { this.currentTime = 0; this.destination = {}; this.buffers = []; this.sources = []; contexts.push(this); }
    createBuffer(channels, samples, rate) {
        const data = Array.from({ length: channels }, () => new Float32Array(samples));
        const buffer = { data, rate, getChannelData: channel => data[channel] };
        this.buffers.push(buffer);
        return buffer;
    }
    createBufferSource() {
        const source = { connect() {}, disconnect() {}, stop() { this.stopped = true; }, start(when, offset, duration) { this.when = when; this.offset = offset; this.duration = duration; } };
        this.sources.push(source);
        return source;
    }
    resume() { return Promise.resolve(); }
    close() { this.closed = true; return Promise.resolve(); }
};
globalThis.cyrusGameAssets = { response: (url, options) => fetch(url, options) };
const packetId = movie.openMovie('/movies/0.smk', true, 2, 0.1);
const context = contexts.at(-1);
assert.equal(movie.movieReady(packetId), false);
movie.movieAudio(packetId, new Uint8Array([0, 255, 128, 128]), 2, 2, 8, 0, false);
assert.deepEqual([...context.buffers[0].data[0]], [-1, 0]);
assert.deepEqual([...context.buffers[0].data[1]], [127 / 128, 0]);
assert.equal(movie.movieReady(packetId), true);
movie.movieVideoEnd(packetId, 2);
movie.playMovie(packetId);
await settle();
context.currentTime = 0.5;
assert.equal(movie.movieTime(packetId), 0.5);
context.currentTime = 5;
assert.equal(movie.movieTime(packetId), 1, 'PCM underrun freezes the sample clock');
movie.movieAudio(packetId, new Uint8Array([0, 128, 255, 127]), 1, 1, 16, 1, false);
assert.deepEqual([...context.buffers[1].data[0]], [-1, 32767 / 32768]);
movie.movieTime(packetId);
await settle();
context.currentTime = 5.25;
assert.equal(movie.movieTime(packetId), 1.25, 'new PCM resumes without skipping buffered samples');
movie.seekMovie(packetId, 10);
assert.equal(movie.movieTime(packetId), 10, 'forward seek retains its target sample time');
movie.movieAudio(packetId, new Uint8Array([128, 128]), 2, 1, 8, 18, false);
assert.equal(movie.movieReady(packetId), false, 'discard PCM before the forward skip target');
movie.closeMovie(packetId);
assert.equal(context.closed, true, 'closing playback releases its audio context');
assert.ok(context.sources.every(source => source.stopped));
console.log('packet PCM: sample conversion, bounded clock, underrun resume, forward skip and cancellation passed');

const continuationId = movie.openMovie('/movies/continuation.smk', true, 2, 0.1);
const continuationContext = contexts.at(-1);
movie.movieAudio(continuationId, new Uint8Array(10).fill(128), 10, 1, 8, 0, false);
movie.movieAudio(continuationId, new Uint8Array(10).fill(128), 10, 1, 8, 10, true);
movie.movieVideoEnd(continuationId, 2);
movie.playMovie(continuationId);
await settle();
continuationContext.currentTime = 1.25;
continuationContext.sources[0].onended();
assert.equal(movie.movieTime(continuationId), 1.25);
assert.equal(movie.movieReady(continuationId), true,
    'retiring the first PCM packet must not block pictures while the next packet is playing');
continuationContext.currentTime = 2;
continuationContext.sources[1].onended();
assert.equal(movie.movieTime(continuationId), 2);
assert.equal(movie.movieReady(continuationId), true,
    'retiring the final PCM packet must still allow the last picture and movie completion');
movie.closeMovie(continuationId);
console.log('packet PCM: picture readiness follows the active packet after earlier audio retires');

const sampleRate = 44100;
const roundingId = movie.openMovie('/movies/0.smk', true, 10, 0.1);
const roundingContext = contexts.at(-1);
movie.movieAudio(roundingId, new Uint8Array(4096), sampleRate, 1, 8, 49152, false);
movie.seekMovie(roundingId, 49152 / sampleRate);
movie.movieVideoEnd(roundingId, 2);
movie.playMovie(roundingId);
await settle();
roundingContext.currentTime = 1;
movie.movieTime(roundingId);
movie.movieAudio(roundingId, new Uint8Array(4096), sampleRate, 1, 8, 53248, false);
assert.equal(movie.movieReady(roundingId), true, 'adjacent sample blocks resume after an underrun despite fractional seconds');
movie.closeMovie(roundingId);
console.log('packet PCM: exact sample boundaries resume across fractional-second underruns');

// AudioContext time can advance between JavaScript reads, including while a
// decoded continuation block is being connected to the graph.
const cadenceId = movie.openMovie('/movies/0.smk', true, 4, 0.1);
const cadenceContext = contexts.at(-1);
movie.movieAudio(cadenceId, new Uint8Array(2).fill(128), 2, 1, 8, 0, false);
movie.movieVideoEnd(cadenceId, 4);
movie.playMovie(cadenceId);
await settle();
let audioNow = 0.25;
Object.defineProperty(cadenceContext, 'currentTime', {
    get() { const sampled = audioNow; audioNow += 0.125; return sampled; },
});
movie.movieAudio(cadenceId, new Uint8Array(2).fill(128), 2, 1, 8, 2, false);
assert.equal(cadenceContext.sources.at(-1).when, 1,
    'continuation PCM must use the playback origin even if the audio clock advances during scheduling');
// A late block must resume at the sample belonging to the same clock instant.
audioNow = 1.75;
movie.movieAudio(cadenceId, new Uint8Array(2).fill(128), 2, 1, 8, 3, false);
const late = cadenceContext.sources.at(-1);
assert.equal(late.when - late.offset, 1.5,
    'late PCM start and offset must share one audio clock sample');
movie.closeMovie(cadenceId);
console.log('packet PCM: continuation and late-block scheduling retain one clock origin');

const lateId = movie.openMovie('/movies/0.smk', true, 3, 0.1);
const lateContext = contexts.at(-1);
movie.movieAudio(lateId, new Uint8Array(2).fill(128), 2, 1, 8, 0, false);
movie.movieVideoEnd(lateId, 3);
movie.playMovie(lateId);
await settle();
// The producer resumes before the next display poll observes the underrun.
lateContext.currentTime = 1.5;
movie.movieAudio(lateId, new Uint8Array(2).fill(128), 2, 1, 8, 2, false);
assert.equal(movie.movieTime(lateId), 1,
    'late PCM arrival must freeze at the exhausted boundary before extending the buffer');
await settle();
assert.equal(lateContext.sources.at(-1).offset, 0,
    'late continuation must retain its first samples instead of skipping stalled wall time');
lateContext.currentTime = 1.75;
assert.equal(movie.movieTime(lateId), 1.25);
const queued = [...lateContext.sources];
movie.seekMovie(lateId, 1.5);
assert(queued.every(source => source.stopped && source.onended === null),
    'seek cancels all queued sources and their obsolete completion callbacks');
movie.movieVideoEnd(lateId, 3);
movie.playMovie(lateId);
await settle();
assert.equal(lateContext.sources.at(-1).offset, 0.5,
    'seek inside queued PCM resumes at the target sample');
movie.closeMovie(lateId);
console.log('packet PCM: unpolled late arrival, queued seek cancellation and sample continuation passed');

// The first Smacker PCM packet can span many video frames. A delayed display
// update must not consume its unpresentable tail or discard it on continuation.
const horizonId = movie.openMovie('/movies/horizon.smk', true, 2, .1);
const horizonContext = contexts.at(-1);
movie.movieAudio(horizonId, new Uint8Array(40).fill(160), 10, 2, 8, 0, false);
movie.movieVideoEnd(horizonId, .2);
movie.playMovie(horizonId);await settle();
const firstHorizonSource = horizonContext.sources.at(-1);
assert.equal(firstHorizonSource.duration, .2, 'a long PCM packet must stop at the decoded video boundary');
firstHorizonSource.onended();
assert.equal(movie.movieReady(horizonId), true, 'a partial source completion must retain its packet tail');
horizonContext.currentTime = .38;
assert.equal(movie.movieTime(horizonId), .2);
movie.movieVideoEnd(horizonId, .4);await settle();
const resumedHorizonSource = horizonContext.sources.at(-1);
assert(Math.abs(resumedHorizonSource.offset - .2) < 1e-12, 'continuation must retain the unused packet tail');
assert(Math.abs(resumedHorizonSource.duration - .2) < 1e-12);
horizonContext.currentTime = .43;
assert(Math.abs(movie.movieTime(horizonId) - .25) < 1e-12);
// Extending an unexhausted horizon appends only its new portion.
movie.movieVideoEnd(horizonId, .6);
const extension = horizonContext.sources.at(-1);
assert.equal(extension.offset, .4);
assert(Math.abs(extension.duration - .2) < 1e-12);
movie.closeMovie(horizonId);
console.log('packet PCM: decoded-video horizon bounds long packets and preserves continuation tails');

// A browser may defer resume while permission/output activation is pending.
const pendingId = movie.openMovie('/movies/pending.smk', true, 2, .1);
const pendingContext = contexts.at(-1);
let releaseResume;
pendingContext.resume = () => new Promise(resolve => { releaseResume = resolve; });
movie.movieAudio(pendingId, new Uint8Array(20).fill(160), 10, 1, 8, 0, false);
movie.movieVideoEnd(pendingId, 1);
movie.playMovie(pendingId);
movie.seekMovie(pendingId, .5);
movie.movieVideoEnd(pendingId, 1.5);
releaseResume();
await settle();
assert.equal(pendingContext.sources.length, 0,
    'seek must invalidate pending activation before it can create any source');
assert.equal(movie.movieTime(pendingId), .5, 'cancelled activation cannot advance the seek origin');
pendingContext.resume = () => Promise.resolve();
movie.playMovie(pendingId);
await settle();
assert.equal(pendingContext.sources.length, 1, 'a new public play can activate the retained target PCM');
assert.equal(pendingContext.sources[0].offset, .5);
movie.closeMovie(pendingId);
console.log('packet PCM: seek invalidates pending context activation before source creation');

// A seek must detach promise ownership, not just stop already-created nodes.
const deferredId = movie.openMovie('/movies/deferred.smk', true, 2, .1);
const deferredContext = contexts.at(-1);
let rejectOld;
deferredContext.resume = () => new Promise((_, reject) => { rejectOld = reject; });
movie.movieAudio(deferredId, new Uint8Array(20).fill(160), 10, 1, 8, 0, false);
movie.movieVideoEnd(deferredId, 1);
movie.playMovie(deferredId);
movie.seekMovie(deferredId, .5);
movie.movieVideoEnd(deferredId, 1.5);
deferredContext.resume = () => Promise.resolve();
movie.playMovie(deferredId);
await settle();
assert.equal(deferredContext.sources.length, 1, 'a new seek generation must not wait for an obsolete play promise');
rejectOld(new Error('obsolete output activation failed'));
await settle();
assert.equal(movie.movieError(deferredId), null, 'obsolete activation rejection cannot fail the new movie generation');
assert.equal(deferredContext.sources[0].stopped, undefined, 'obsolete completion cannot stop the current source');
movie.closeMovie(deferredId);
console.log('packet PCM: seek detaches obsolete play promise and its late failure');

// Rejected terminal PCM cannot extend or complete the admitted sample horizon.
for (const rejectedSamples of [20, 0]) {
    const rejectedTailId = movie.openMovie('/movies/rejected-tail.smk', true, 2, .1);
    const rejectedTailContext = contexts.at(-1);
    movie.movieAudio(rejectedTailId, new Uint8Array(10).fill(160), 10, 1, 8, 0, false);
    movie.movieVideoEnd(rejectedTailId, 2);
    movie.playMovie(rejectedTailId);
    await settle();
    assert.throws(() => movie.movieAudio(rejectedTailId,
        new Uint8Array(rejectedSamples).fill(160), 10, 1, 8, 10, true), /duration mismatch/);
    assert.equal(rejectedTailContext.buffers.length, 1, 'rejected PCM must not allocate an audio buffer');
    rejectedTailContext.currentTime = 1.5;
    assert.equal(movie.movieTime(rejectedTailId), 1,
        'rejected terminal PCM must not extend the admitted clock or mark it complete');
    movie.movieAudio(rejectedTailId, new Uint8Array(10).fill(160), 10, 1, 8, 10, true);
    movie.movieTime(rejectedTailId);
    await settle();
    assert.equal(rejectedTailContext.sources.at(-1).offset, 0,
        'valid continuation after rejection must retain its first sample');
    rejectedTailContext.currentTime = 1.75;
    assert.equal(movie.movieTime(rejectedTailId), 1.25);
    movie.closeMovie(rejectedTailId);
}
console.log('packet PCM: rejected terminal durations preserve the clock and valid continuation');
