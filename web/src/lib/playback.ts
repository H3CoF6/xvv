/**
 * PCM playback for the camera microphone.
 *
 * The backend sends 16-bit little-endian mono PCM (already decoded from the
 * camera's ADPCM blocks), so Web Audio only has to wrap each chunk in an
 * `AudioBuffer`. Buffers carry their own sample rate (8 kHz on this camera),
 * and the context resamples them on playback, so no JS resampler is needed.
 *
 * Chunks are scheduled back to back against `AudioContext.currentTime`, which
 * keeps the audio smooth while tolerating network jitter. If the queue falls
 * too far behind it is reset instead of playing stale audio.
 */

/** Seconds of head start before the first chunk, to absorb jitter. */
const START_LEAD = 0.08;
/** If we are this far behind, drop the queue and resync. */
const MAX_LAG = 0.6;

export type PcmPlayerOptions = {
  /** Linear gain applied to the camera audio. */
  volume?: number;
};

export class PcmPlayer {
  private ctx: AudioContext | null = null;
  private gain: GainNode | null = null;
  private nextTime = 0;
  private readonly volume: number;
  private active = false;

  constructor({ volume = 1 }: PcmPlayerOptions = {}) {
    this.volume = volume;
  }

  /** Start or stop playback. Call from a user gesture the first time. */
  async setActive(on: boolean) {
    this.active = on;
    if (!on) {
      this.close();
      return;
    }
    const ctx = this.ensureContext();
    if (ctx.state !== "running") await ctx.resume();
  }

  /** Queue one chunk of PCM (payload: 16-bit LE samples). */
  push(bytes: Uint8Array, sampleRate: number) {
    if (!this.active || bytes.byteLength < 2) return;
    const ctx = this.ensureContext();
    if (ctx.state !== "running") return;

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

    const now = ctx.currentTime;
    if (this.nextTime < now || this.nextTime - now > MAX_LAG) {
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
      this.gain.gain.value = this.volume;
      this.gain.connect(this.ctx.destination);
    }
    return this.ctx;
  }
}
