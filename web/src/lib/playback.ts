/**
 * PCM playback for the camera microphone.
 *
 * The backend sends 16-bit little-endian mono PCM (already decoded from the
 * camera's ADPCM blocks), so Web Audio only has to wrap each chunk in an
 * `AudioBuffer`. Buffers carry their own sample rate (8 kHz on this camera),
 * and the context resamples them on playback, so no JS resampler is needed.
 *
 * Chunks are scheduled back to back against `AudioContext.currentTime`, which
 * keeps the audio smooth while tolerating network jitter. Stop queuing while
 * the output clock is stuck so buffered sounds never pile up on recovery.
 */

/** Seconds of head start before the first chunk, to absorb jitter. */
const START_LEAD = 0.08;
/** Maximum seconds of audio queued ahead of the output clock. */
const MAX_LAG = 0.6;

export type PcmPlayerOptions = {
  /** Linear gain applied to the camera audio. */
  volume?: number;
  onStall?: () => void;
  onBlocked?: () => void;
};

export class PcmPlayer {
  private ctx: AudioContext | null = null;
  private gain: GainNode | null = null;
  private nextTime = 0;
  private monitor?: number;
  private active = false;

  constructor(private readonly options: PcmPlayerOptions = {}) {}

  /** Start or stop playback. Call from a user gesture the first time. */
  async setActive(on: boolean) {
    this.active = on;
    if (!on) {
      this.close();
      return;
    }
    const ctx = this.ensureContext();
    this.watchOutput(ctx);
    if (ctx.state !== "running") await ctx.resume();
  }

  // A suspended Linux sink can freeze currentTime even in the running state.
  // Start before resume() resolves, since it may itself be waiting for output.
  private watchOutput(ctx: AudioContext) {
    window.clearInterval(this.monitor);
    let last = ctx.currentTime;
    let stalled = 0;
    this.monitor = window.setInterval(() => {
      if (this.ctx !== ctx) return;
      const now = ctx.currentTime;
      if (now !== last) {
        stalled = 0;
        last = now;
        return;
      }
      stalled++;
      if (stalled === 1) this.options.onStall?.();
      if (stalled === 4) this.options.onBlocked?.();
    }, 800);
  }

  /** Queue one chunk of PCM (payload: 16-bit LE samples). */
  push(bytes: Uint8Array, sampleRate: number) {
    if (!this.active || bytes.byteLength < 2) return;
    const ctx = this.ensureContext();
    if (ctx.state !== "running") return;
    const now = ctx.currentTime;
    if (this.nextTime - now > MAX_LAG) return;

    const count = Math.floor(bytes.byteLength / 2);
    // Copy instead of viewing: base64 output is not guaranteed to be aligned.
    const view = new DataView(bytes.buffer, bytes.byteOffset, count * 2);
    const buffer = ctx.createBuffer(1, count, sampleRate);
    const channel = buffer.getChannelData(0);
    for (let i = 0; i < count; i++) {
      // Boost quiet camera speech while keeping loud peaks within full scale.
      const sample = view.getInt16(i * 2, true) / 32768;
      channel[i] = (8 * sample) / (1 + 7 * Math.abs(sample));
    }

    if (this.nextTime <= now) {
      this.nextTime = now + START_LEAD;
    }
    const source = ctx.createBufferSource();
    source.buffer = buffer;
    source.connect(this.gain!);
    source.start(this.nextTime);
    this.nextTime += buffer.duration;
  }

  /** Stop playback and release the audio device. */
  close() {
    window.clearInterval(this.monitor);
    this.monitor = undefined;
    this.active = false;
    this.nextTime = 0;
    const ctx = this.ctx;
    this.ctx = null;
    this.gain = null;
    if (ctx) void ctx.close().catch(() => {});
  }

  private ensureContext(): AudioContext {
    if (!this.ctx) {
      this.ctx = new AudioContext();
      this.gain = this.ctx.createGain();
      this.gain.gain.value = this.options.volume ?? 1;
      this.gain.connect(this.ctx.destination);
    }
    return this.ctx;
  }
}
