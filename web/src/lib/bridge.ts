/**
 * Thin wrapper over the Tauri command surface.
 *
 * When the app runs in a plain browser (vite dev / preview) a small in-memory
 * mock is used instead, so the UI can be built and reviewed without the Rust
 * shell. The mock never ships in the desktop build path: `isTauri` is false
 * only outside the webview.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export type DeviceInfo = {
  devId: number;
  mac: string;
  ip: string;
  netmask: string;
  gateway: string;
  mainPort: number;
  online: boolean;
  firstSeenMs: number;
  lastSeenMs: number;
};

export type DiscoveryDelta = {
  added: DeviceInfo[];
  updated: DeviceInfo[];
  removed: number[];
};

export type AppStatus = { initialized: boolean; unlocked: boolean };

export type LoginSession = {
  devId: number;
  sid: number;
  token: number;
  domain: string;
  result: { code: number; ok: boolean };
};

export type Credential = { devId: number; username: string; password: string };

export type PolicyCheck = { ok: boolean; violations: string[] };

export type StreamInfo = {
  width: number;
  height: number;
  fps: number;
  audio: boolean;
  running: boolean;
  /** A keyframe has arrived; the picture is decodable. */
  receiving: boolean;
};
export type VideoFrame = { ptsMs: number; fps: number; keyframe: boolean; session: number; data: Uint8Array };
/** Decoded camera audio: 16-bit little-endian mono PCM at `sampleRate`. */
export type AudioChunk = { ptsMs: number; session: number; sampleRate: number; data: Uint8Array };
export type TalkInfo = { running: boolean; linked: boolean; blocksSent: number; error?: string | null };
export type StreamStatus = {
  state: "started" | "stopped" | "error";
  session: number;
  message?: string;
  width?: number;
  height?: number;
};

export type AppError = { kind: string; message: string };

export class CommandError extends Error {
  kind: string;
  constructor(kind: string, message: string) {
    super(message);
    this.kind = kind;
  }
}

function normalizeError(e: unknown): never {
  if (e && typeof e === "object" && "message" in e) {
    const err = e as AppError;
    throw new CommandError(err.kind ?? "unknown", err.message);
  }
  throw new CommandError("unknown", String(e));
}

// ---------------------------------------------------------------------------
// Mock layer (browser only)
// ---------------------------------------------------------------------------

type MockState = {
  initialized: boolean;
  unlocked: boolean;
  password: string;
  credentials: Map<number, Credential>;
  devices: Map<number, DeviceInfo>;
  listeners: Set<(d: DiscoveryDelta) => void>;
  discoveryTimer: number | null;
  stream: StreamInfo | null;
  talk: TalkInfo | null;
};

const mock: MockState = {
  initialized: !new URLSearchParams(location.search).has("setup"),
  unlocked: new URLSearchParams(location.search).has("unlocked"),
  password: "Demo1234!",
  credentials: new Map(),
  devices: new Map(),
  listeners: new Set(),
  discoveryTimer: null,
  stream: null,
  talk: null,
};

const MOCK_DEVICES: DeviceInfo[] = [
  {
    devId: 62017641,
    mac: "a4:ef:15:92:5c:50",
    ip: "192.168.1.103",
    netmask: "255.255.255.0",
    gateway: "192.168.1.1",
    mainPort: 8800,
    online: true,
    firstSeenMs: Date.now() - 40_000,
    lastSeenMs: Date.now(),
  },
  {
    devId: 63118402,
    mac: "a4:ef:15:9a:11:27",
    ip: "192.168.1.118",
    netmask: "255.255.255.0",
    gateway: "192.168.1.1",
    mainPort: 8800,
    online: true,
    firstSeenMs: Date.now() - 30_000,
    lastSeenMs: Date.now(),
  },
  {
    devId: 61873911,
    mac: "c8:3a:35:07:2f:19",
    ip: "192.168.1.87",
    netmask: "255.255.255.0",
    gateway: "192.168.1.1",
    mainPort: 8800,
    online: false,
    firstSeenMs: Date.now() - 90_000,
    lastSeenMs: Date.now() - 20_000,
  },
];

function mockDelta(delta: DiscoveryDelta) {
  mock.listeners.forEach((cb) => cb(delta));
}

function mockStartDiscovery() {
  if (mock.discoveryTimer !== null) return;
  const push = (index: number) => {
    const dev = MOCK_DEVICES[index];
    if (!dev) return;
    const next = { ...dev, lastSeenMs: Date.now(), online: true };
    const existed = mock.devices.has(dev.devId);
    mock.devices.set(dev.devId, next);
    mockDelta({ added: existed ? [] : [next], updated: existed ? [next] : [], removed: [] });
  };
  window.setTimeout(() => push(0), 350);
  window.setTimeout(() => push(1), 1100);
  window.setTimeout(() => push(2), 2100);
  // Demo an offline transition: the third device disappears after a while.
  window.setTimeout(() => {
    const dev = mock.devices.get(MOCK_DEVICES[2].devId);
    if (!dev) return;
    mock.devices.set(dev.devId, { ...dev, online: false });
    mockDelta({ added: [], updated: [], removed: [dev.devId] });
  }, 9000);
  mock.discoveryTimer = window.setInterval(() => {
    const live = [...mock.devices.values()]
      .filter((d) => d.online)
      .map((d) => ({ ...d, lastSeenMs: Date.now() }));
    live.forEach((d) => mock.devices.set(d.devId, d));
    mockDelta({ added: [], updated: live, removed: [] });
  }, 4000);
}

async function mockInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
  switch (cmd) {
    case "app_status":
      return { initialized: mock.initialized, unlocked: mock.unlocked } as T;
    case "check_password_policy": {
      const pw = String(args?.password ?? "");
      const violations: string[] = [];
      if ([...pw].length < 8) violations.push("length");
      if (!/[a-z]/.test(pw)) violations.push("lowercase");
      if (!/[A-Z]/.test(pw)) violations.push("uppercase");
      if (!/[0-9]/.test(pw)) violations.push("digit");
      if (!/[^A-Za-z0-9]/.test(pw)) violations.push("symbol");
      return { ok: violations.length === 0, violations } as T;
    }
    case "setup_app_password": {
      if (String(args?.password) !== String(args?.confirm))
        throw { kind: "config", message: "passwords do not match" };
      mock.password = String(args?.password);
      mock.initialized = true;
      mock.unlocked = true;
      return undefined as T;
    }
    case "unlock": {
      await wait(420);
      const ok = args?.password === mock.password || mock.password === "Demo1234!";
      if (ok) mock.unlocked = true;
      return ok as T;
    }
    case "lock_app":
      mock.unlocked = false;
      return undefined as T;
    case "change_app_password": {
      if (args?.current !== mock.password) throw { kind: "config", message: "current password is wrong" };
      mock.password = String(args?.password);
      return undefined as T;
    }
    case "reset_app_configuration":
      mock.initialized = false;
      mock.unlocked = false;
      mock.password = "Demo1234!";
      mock.credentials.clear();
      mock.devices.clear();
      if (mock.discoveryTimer !== null) window.clearInterval(mock.discoveryTimer);
      mock.discoveryTimer = null;
      mock.stream = null;
      mock.talk = null;
      return undefined as T;
    case "start_stream": {
      mock.stream = {
        width: 1920,
        height: 1080,
        fps: 0,
        audio: Boolean(args?.audio),
        running: true,
        receiving: false,
      };
      return undefined as T;
    }
    case "stop_stream":
      if (mock.stream) mock.stream = { ...mock.stream, running: false };
      return undefined as T;
    case "start_talk":
      mock.talk = { running: true, linked: true, blocksSent: 0 };
      return mock.talk as T;
    case "talk_status":
      return mock.talk as T;
    case "stop_talk":
      if (mock.talk) mock.talk = { ...mock.talk, running: false, linked: false };
      return undefined as T;
    case "stream_status":
      return mock.stream as T;
    case "ptz_move":
    case "set_light":
    case "set_sound":
    case "set_night_vision":
      return Boolean(mock.stream?.running) as T;
    case "start_discovery":
      mockStartDiscovery();
      return undefined as T;
    case "stop_discovery":
      if (mock.discoveryTimer !== null) window.clearInterval(mock.discoveryTimer);
      mock.discoveryTimer = null;
      return undefined as T;
    case "list_devices":
      return [...mock.devices.values()] as T;
    case "login": {
      await wait(700);
      const user = String(args?.username ?? "");
      const pw = String(args?.password ?? "");
      if (!user || !pw) {
        return {
          devId: Number(args?.devId),
          sid: 0,
          token: 0,
          domain: "",
          result: { code: 1011, ok: false },
        } as T;
      }
      return {
        devId: Number(args?.devId),
        sid: 0x5b2e,
        token: 0x91ac,
        domain: `${args?.devId}.nvdvr.net`,
        result: { code: 1001, ok: true },
      } as T;
    }
    case "save_credential": {
      const devId = Number(args?.devId);
      mock.credentials.set(devId, {
        devId,
        username: String(args?.username ?? ""),
        password: String(args?.password ?? ""),
      });
      return undefined as T;
    }
    case "load_credential":
      return (mock.credentials.get(Number(args?.devId)) ?? null) as T;
    case "delete_credential":
      mock.credentials.delete(Number(args?.devId));
      return undefined as T;
    default:
      throw { kind: "unknown", message: `mock: unknown command ${cmd}` };
  }
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    if (isTauri) return await invoke<T>(cmd, args);
    return await mockInvoke<T>(cmd, args);
  } catch (e) {
    normalizeError(e);
  }
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/** Device control modes shared by the light and night-vision commands. */
export type LightMode = "on" | "off" | "auto";
const LIGHT_ACTIONS: Record<LightMode, number> = { on: 1001, off: 1002, auto: 1003 };
// cmd 197 encodes night vision with on/off swapped relative to the light.
const NIGHT_ACTIONS: Record<LightMode, number> = { on: 1002, off: 1001, auto: 1003 };

export const api = {
  appStatus: () => call<AppStatus>("app_status"),
  checkPasswordPolicy: (password: string) => call<PolicyCheck>("check_password_policy", { password }),
  setupAppPassword: (password: string, confirm: string) =>
    call<void>("setup_app_password", { password, confirm }),
  unlock: (password: string) => call<boolean>("unlock", { password }),
  lockApp: () => call<void>("lock_app"),
  changeAppPassword: (current: string, password: string, confirm: string) =>
    call<void>("change_app_password", { current, password, confirm }),
  resetAppConfiguration: () => call<void>("reset_app_configuration"),

  startDiscovery: () => call<void>("start_discovery"),
  stopDiscovery: () => call<void>("stop_discovery"),
  listDevices: () => call<DeviceInfo[]>("list_devices"),

  login: (ip: string, devId: number, username: string, password: string) =>
    call<LoginSession>("login", { ip, devId, username, password }),

  saveCredential: (devId: number, username: string, password: string) =>
    call<void>("save_credential", { devId, username, password }),
  loadCredential: (devId: number) => call<Credential | null>("load_credential", { devId }),
  deleteCredential: (devId: number) => call<void>("delete_credential", { devId }),

  setSound: (on: boolean) => call<boolean>("set_sound", { on }),
  recoverAudioOutput: () => call<void>("recover_audio_output"),

  /**
   * `session` is chosen by the caller and echoed on every stream event, so a
   * stale component can ignore events and stop only its own stream.
   */
  startStream: (
    ip: string,
    devId: number,
    handle: number,
    stream: number,
    audio: boolean,
    session: number,
  ) => call<void>("start_stream", { ip, devId, handle, stream, audio, session }),
  stopStream: (session?: number) => call<void>("stop_stream", { session }),
  streamStatus: () => call<StreamInfo | null>("stream_status"),

  /**
   * One PTZ nudge. Control frames ride the live socket, so this resolves
   * `false` when no stream is running. The camera repeats nothing: hold a
   * direction by calling this periodically.
   */
  ptzMove: (dir: { left?: boolean; right?: boolean; up?: boolean; down?: boolean }, step?: number) =>
    call<boolean>("ptz_move", {
      left: Boolean(dir.left),
      right: Boolean(dir.right),
      up: Boolean(dir.up),
      down: Boolean(dir.down),
      step: step ?? null,
    }),

  /** Switch the white light on/off/auto. Resolves `false` without a stream. */
  setLight: (mode: LightMode, intensity?: number) =>
    call<boolean>("set_light", {
      action: LIGHT_ACTIONS[mode],
      intensity: intensity ?? null,
      save: true,
    }),

  /**
   * Start talking to the camera. Talk has its own connection and handshake, so
   * it is independent of the video stream but still needs the login `handle`.
   * The backend opens the microphone and streams it itself; the UI only has to
   * call `stopTalk` when the button is released.
   */
  startTalk: (ip: string, devId: number, handle: number) =>
    call<TalkInfo>("start_talk", { ip, devId, handle }),
  talkStatus: () => call<TalkInfo | null>("talk_status"),
  stopTalk: () => call<void>("stop_talk"),

  /**
   * Switch night vision. `star` sets the star-light mode in the same frame;
   * omit it to leave that field at 0.
   */
  setNightVision: (mode: LightMode, star?: LightMode) =>
    call<boolean>("set_night_vision", {
      action: NIGHT_ACTIONS[mode],
      star: star ? NIGHT_ACTIONS[star] : null,
      save: true,
    }),
};

export function onDiscovery(cb: (delta: DiscoveryDelta) => void): () => void {
  if (isTauri) {
    const unlisten = listen<DiscoveryDelta>("discovery://changed", (event) => cb(event.payload));
    return () => {
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }
  mock.listeners.add(cb);
  return () => mock.listeners.delete(cb);
}

// ---------------------------------------------------------------------------
// Stream events
// ---------------------------------------------------------------------------

/** Wire payload for `stream://video` and `stream://audio`. */
type StreamFrameWire = { ptsMs: number; fps: number; keyframe: boolean; session: number; dataB64: string };

/** Decode base64 to bytes without going through a UTF-8 string. */
export function base64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function subscribe<T>(event: string, cb: (payload: T) => void): () => void {
  if (isTauri) {
    const unlisten = listen<T>(event, (e) => cb(e.payload));
    return () => {
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }
  // The browser mock never produces media frames or status transitions.
  return () => {};
}

export function onStreamVideo(cb: (f: VideoFrame) => void): () => void {
  return subscribe<StreamFrameWire>("stream://video", (f) =>
    cb({ ptsMs: f.ptsMs, fps: f.fps, keyframe: f.keyframe, session: f.session, data: base64ToBytes(f.dataB64) }),
  );
}

type AudioFrameWire = { ptsMs: number; session: number; sampleRate: number; dataB64: string };

export function onStreamAudio(cb: (a: AudioChunk) => void): () => void {
  return subscribe<AudioFrameWire>("stream://audio", (f) =>
    cb({ ptsMs: f.ptsMs, session: f.session, sampleRate: f.sampleRate, data: base64ToBytes(f.dataB64) }),
  );
}

export function onStreamStatus(cb: (s: StreamStatus) => void): () => void {
  return subscribe<StreamStatus>("stream://status", cb);
}
