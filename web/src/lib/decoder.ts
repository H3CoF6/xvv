/**
 * Annex-B HEVC/H.264 → canvas playback via WebCodecs.
 *
 * The camera hands us complete access units: a keyframe carries VPS/SPS/PPS
 * followed by an IDR slice, a delta frame is one P slice. WebCodecs takes
 * exactly that shape (`EncodedVideoChunk` = one access unit), so the decoder
 * is a thin adapter: strip nothing, tag each chunk key/delta, draw the decoded
 * VideoFrame.
 *
 * Everything degrades gracefully: if `VideoDecoder` is missing (older WebKit,
 * or a browser without the API) `decoderSupported` is false and the caller
 * shows "backend connected, decoder unavailable" instead of a blank canvas.
 */

export type Codec = "hevc" | "h264";

type DecoderHandlers = {
  onError: (message: string) => void;
};

/** Split an Annex-B buffer into NAL units (start code excluded). */
export function splitAnnexB(buf: Uint8Array): Uint8Array[] {
  const starts: number[] = [];
  for (let i = 0; i + 2 < buf.length; i++) {
    if (buf[i] !== 0 || buf[i + 1] !== 0) continue;
    if (buf[i + 2] === 1) {
      starts.push(i + 3);
      i += 2;
    } else if (buf[i + 2] === 0 && i + 3 < buf.length && buf[i + 3] === 1) {
      starts.push(i + 4);
      i += 3;
    }
  }
  const nals: Uint8Array[] = [];
  for (let k = 0; k < starts.length; k++) {
    const start = starts[k];
    const end = k + 1 < starts.length ? starts[k + 1] : buf.length;
    if (end > start) nals.push(buf.subarray(start, end));
  }
  return nals;
}

/**
 * Guess the codec from the NAL unit types present. Each camera frame is one
 * access unit: a keyframe is VPS(32)+SPS(33)+PPS(34)+IDR, a delta frame is a
 * single P slice. HEVC uses a 6-bit type field, H.264 a 5-bit one, so the
 * parameter-set types cannot collide.
 */
export function detectCodec(buf: Uint8Array): Codec | null {
  for (const nal of splitAnnexB(buf)) {
    if (nal.length === 0) continue;
    const hevcType = (nal[0] >> 1) & 0x3f;
    if (hevcType === 32 || hevcType === 33 || hevcType === 34) return "hevc";
    const avcType = nal[0] & 0x1f;
    if (avcType === 7 || avcType === 8) return "h264";
  }
  return null;
}

export function decoderSupported(): boolean {
  return typeof VideoDecoder !== "undefined";
}

/** Codec string for `VideoDecoder.configure`. */
function configFor(codec: Codec, width: number, height: number): VideoDecoderConfig {
  if (codec === "hevc") {
    // hev1 allows parameter sets in-band, which is what the camera sends.
    return {
      codec: "hev1.1.6.L93.B0",
      codedWidth: width,
      codedHeight: height,
      optimizeForLatency: true,
    };
  }
  return {
    codec: "avc1.42E01E",
    codedWidth: width,
    codedHeight: height,
    optimizeForLatency: true,
  };
}

/**
 * A decoder plus the canvas it draws into. Feed it every video frame in
 * arrival order; it waits for a keyframe before starting and reconfigures if
 * the stream switches resolution or the decoder errors out.
 */
export class LiveDecoder {
  private decoder: VideoDecoder | null = null;
  private readonly canvas: HTMLCanvasElement;
  private readonly ctx: CanvasRenderingContext2D | null;
  private readonly handlers: DecoderHandlers;
  private codec: Codec = "hevc";
  private width = 0;
  private height = 0;
  private needKey = true;
  private configured = false;
  private timestamp = 0;
  /** Notified when the decoded frame size changes. */
  onSize: ((w: number, h: number) => void) | null = null;
  /** Frames drawn, for the UI counters. */
  frames = 0;

  constructor(canvas: HTMLCanvasElement, handlers: DecoderHandlers) {
    this.canvas = canvas;
    this.ctx = canvas.getContext("2d");
    this.handlers = handlers;
  }

  /** Resolution from the PLAY response; a hint until the first frame lands. */
  setHintSize(width: number, height: number) {
    if (width <= 0 || height <= 0) return;
    if (this.width === 0 || this.height === 0) {
      this.width = width;
      this.height = height;
      this.canvas.width = width;
      this.canvas.height = height;
    }
  }

  private ensureDecoder() {
    if (this.decoder) return;
    this.decoder = new VideoDecoder({
      output: (frame) => {
        const w = frame.displayWidth || frame.codedWidth;
        const h = frame.displayHeight || frame.codedHeight;
        if (w > 0 && h > 0 && (w !== this.width || h !== this.height)) {
          this.width = w;
          this.height = h;
          this.canvas.width = w;
          this.canvas.height = h;
          this.onSize?.(w, h);
        }
        if (this.ctx) this.ctx.drawImage(frame, 0, 0, this.canvas.width, this.canvas.height);
        this.frames += 1;
        frame.close();
      },
      error: (e) => {
        // A corrupt access unit kills the decoder; rebuild on the next keyframe.
        this.reset();
        this.handlers.onError(e.message);
      },
    });
  }

  private ensureConfigured() {
    if (this.configured || !this.decoder) return;
    this.decoder.configure(configFor(this.codec, this.width, this.height));
    this.configured = true;
  }

  /** Feed one decrypted Annex-B access unit. */
  push(annexB: Uint8Array, keyframe: boolean) {
    if (!decoderSupported() || annexB.length === 0) return;
    if (this.needKey && !keyframe) return;

    if (!this.configured) {
      const detected = detectCodec(annexB);
      if (detected) this.codec = detected;
    }

    this.ensureDecoder();
    this.ensureConfigured();
    if (!this.decoder) return;

    if (keyframe) this.needKey = false;
    // Timestamps only need to be monotonic; the UI paces by arrival.
    this.timestamp += 33_333;
    try {
      this.decoder.decode(
        new EncodedVideoChunk({
          type: keyframe ? "key" : "delta",
          timestamp: this.timestamp,
          data: annexB,
        }),
      );
    } catch (e) {
      this.needKey = true;
      this.handlers.onError(e instanceof Error ? e.message : String(e));
    }
  }

  /** Force a fresh decoder; the next keyframe restarts playback. */
  reset() {
    const d = this.decoder;
    this.decoder = null;
    this.configured = false;
    this.needKey = true;
    if (d) {
      try {
        if (d.state !== "closed") d.close();
      } catch {
        /* already closed */
      }
    }
  }

  close() {
    this.reset();
  }
}
