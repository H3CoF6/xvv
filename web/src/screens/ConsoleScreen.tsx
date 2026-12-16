import { motion } from "framer-motion";
import {
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  Camera,
  ChevronLeft,
  Cctv,
  Clock3,
  Crosshair,
  Lightbulb,
  LightbulbOff,
  Maximize2,
  Mic,
  MoonStar,
  MicOff,
  Radio,
  Square,
  Video,
  Volume2,
  VolumeX,
  Wifi,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import {
  api,
  isTauri,
  onStreamAudio,
  onStreamStatus,
  onStreamVideo,
  type DeviceInfo,
  type LightMode,
  type LoginSession,
} from "../lib/bridge";
import { LiveDecoder, decoderSupported } from "../lib/decoder";
import { PcmPlayer } from "../lib/playback";
import { useToast } from "../lib/toast";
import { IconButton } from "../components/ui";

type StreamState = "idle" | "connecting" | "live" | "stopped" | "error" | "no-decoder";

type Direction = "up" | "down" | "left" | "right";

/** Monotonic stream session ids, allocated before the backend call is sent. */
let sessionSeq = 0;
const nextStreamId = () => ++sessionSeq;

/** Repeat interval while a PTZ button is held; the camera does one nudge per frame. */
const PTZ_REPEAT_MS = 200;
const ZOOM_MIN = 1;
const ZOOM_MAX = 4;
const ZOOM_STEP = 1.25;

/** The three states the camera accepts for light and night vision. */
const MODES: { value: LightMode; label: string }[] = [
  { value: "on", label: "开" },
  { value: "off", label: "关" },
  { value: "auto", label: "自动" },
];

/** Segmented on/off/auto switch for a device function. */
function ModeSwitch({
  value,
  onChange,
  disabled,
}: {
  value: LightMode | null;
  onChange: (mode: LightMode) => void;
  disabled?: boolean;
}) {
  return (
    <div className="flex items-center gap-0.5 rounded-lg border border-line bg-bg-soft/60 p-0.5">
      {MODES.map((m) => (
        <button
          key={m.value}
          onClick={() => onChange(m.value)}
          disabled={disabled}
          aria-pressed={value === m.value}
          className={`rounded-md px-2 py-1 text-[10.5px] transition-colors disabled:opacity-40 ${
            value === m.value
              ? "bg-brand/15 text-brand"
              : "text-muted hover:text-fg"
          }`}
        >
          {m.label}
        </button>
      ))}
    </div>
  );
}

function DPad({
  onPress,
  onRelease,
}: {
  onPress: (dir: Direction) => void;
  onRelease: (dir: Direction) => void;
}) {
  const button = (dir: Direction, Icon: typeof ArrowUp, position: string, label: string) => (
    <button
      key={dir}
      aria-label={label}
      title={label}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        onPress(dir);
      }}
      onPointerUp={() => onRelease(dir)}
      onPointerCancel={() => onRelease(dir)}
      onPointerLeave={() => onRelease(dir)}
      onContextMenu={(e) => e.preventDefault()}
      className={`${position} grid size-9 place-items-center rounded-lg border border-line bg-panel/70 text-muted transition-all duration-150 hover:border-brand/50 hover:bg-brand-soft hover:text-brand active:scale-90`}
    >
      <Icon className="size-4" />
    </button>
  );
  return (
    <div className="relative size-[7.25rem]">
      {button("up", ArrowUp, "absolute left-1/2 top-0 -translate-x-1/2", "上移")}
      {button("down", ArrowDown, "absolute bottom-0 left-1/2 -translate-x-1/2", "下移")}
      {button("left", ArrowLeft, "absolute left-0 top-1/2 -translate-y-1/2", "左移")}
      {button("right", ArrowRight, "absolute right-0 top-1/2 -translate-y-1/2", "右移")}
      <div className="absolute left-1/2 top-1/2 grid size-8 -translate-x-1/2 -translate-y-1/2 place-items-center rounded-full border border-line bg-bg-soft text-muted/70">
        <Crosshair className="size-3.5" />
      </div>
    </div>
  );
}

export function ConsoleScreen({
  device,
  name,
  session,
  onBack,
}: {
  device: DeviceInfo;
  name: string;
  session: LoginSession | null;
  onBack: () => void;
}) {
  const stageRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [muted, setMuted] = useState(true);
  const [recording, setRecording] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  const [now, setNow] = useState(() => new Date());
  const [streamState, setStreamState] = useState<StreamState>("idle");
  const [streamSize, setStreamSize] = useState<{ width: number; height: number } | null>(null);
  const [stats, setStats] = useState({ fps: 0, frames: 0, audio: 0 });
  // Local magnification of the canvas. The vendor app zooms the picture on the
  // client rather than driving a motor, so this needs no device support.
  const [zoom, setZoom] = useState(ZOOM_MIN);
  // The camera echoes no status for these, so the last choice is shown as the
  // current one. `null` means the user has not touched it this session.
  const [light, setLight] = useState<LightMode | null>(null);
  const [night, setNight] = useState<LightMode | null>(null);
  // Talk runs on its own connection, independent of the video stream, so its
  // state is tracked separately. `talking` means the button is held and audio
  // is flowing; `talkReady` means the handshake succeeded and the mic opened.
  const [talking, setTalking] = useState(false);
  const [talkReady, setTalkReady] = useState(false);
  const talkingRef = useRef(false);
  const talkAttempt = useRef(0);
  const soundOn = useRef(false);
  // Camera audio arrives as decoded PCM and is played through Web Audio.
  // It starts muted: a camera microphone in a private room should never open
  // on its own.
  const playerRef = useRef<PcmPlayer | null>(null);
  const videoFrames = useRef(0);
  const audioFrames = useRef(0);
  // Set by the subscribe effect so the UI can report what the decoder drew.
  const decodedFrames = useRef(0);
  // Directions currently held down, mirrored into a ref so the repeat timer
  // reads the latest state without being restarted on every press.
  const heldDirs = useRef(new Set<Direction>());
  const toast = useToast();

  useEffect(() => {
    const id = window.setInterval(() => setNow(new Date()), 1000);
    return () => window.clearInterval(id);
  }, []);

  useEffect(() => {
    if (!recording) {
      setElapsed(0);
      return;
    }
    const id = window.setInterval(() => setElapsed((e) => e + 1), 1000);
    return () => window.clearInterval(id);
  }, [recording]);

  // Stream events are only accepted from the session this screen owns, so a
  // superseded task (React StrictMode double-mount, device switch) can never
  // flip the UI to "stopped" after the replacement has already started.
  const activeSession = useRef(0);

  // Subscribe once per mount; frames land in the WebCodecs decoder and a 1 s
  // timer folds counters into display state (no re-render per frame).
  useEffect(() => {
    const canvas = canvasRef.current;
    const decoder = canvas ? new LiveDecoder(canvas, { onError: () => {
      // A corrupt frame resets the decoder; the next keyframe recovers, so the
      // user only sees a short freeze, not an error toast.
    } }) : null;
    if (decoder) {
      decodedFrames.current = 0;
      decoder.onSize = (w, h) => setStreamSize({ width: w, height: h });
    }

    const offVideo = onStreamVideo((f) => {
      if (f.session !== activeSession.current) return;
      videoFrames.current += 1;
      decoder?.push(f.data, f.keyframe);
      // What the decoder actually drew, as opposed to what arrived.
      if (decoder) decodedFrames.current = decoder.frames;
    });
    const offAudio = onStreamAudio((a) => {
      if (a.session !== activeSession.current) return;
      audioFrames.current += 1;
      playerRef.current?.push(a.data, a.sampleRate);
    });
    const offStatus = onStreamStatus((s) => {
      if (s.session !== activeSession.current) return;
      if (s.state === "started") {
        if (s.width && s.height) {
          setStreamSize({ width: s.width, height: s.height });
          decoder?.setHintSize(s.width, s.height);
        }
      } else if (s.state === "stopped") {
        decoder?.reset();
        setStreamState("stopped");
      } else if (s.state === "error") {
        setStreamState("error");
        toast.push("视频流中断", { description: s.message ?? "无法建立视频通道", tone: "error" });
      }
    });
    return () => {
      offVideo();
      offAudio();
      offStatus();
      decoder?.close();
    };
  }, [toast]);

  // One player per screen. It is released on unmount so the audio device is
  // not held open once the user leaves the camera view.
  useEffect(() => {
    const player = new PcmPlayer({
      onStall: () => {
        if (isTauri) void api.recoverAudioOutput().catch(() => {});
      },
      onBlocked: () => {
        toast.push("音频输出未启动", {
          description: "请检查系统播放设备是否被占用，然后重新取消静音。",
          tone: "error",
        });
      },
    });
    playerRef.current = player;
    return () => {
      playerRef.current = null;
      player.close();
    };
  }, [toast]);

  async function toggleMuted() {
    const on = !soundOn.current;
    const session = activeSession.current;
    soundOn.current = on;
    setMuted(!on);
    try {
      await playerRef.current?.setActive(on);
      if (session !== activeSession.current || soundOn.current !== on) return;
      if (!(await api.setSound(on))) throw new Error("视频连接尚未建立");
    } catch (e) {
      if (session !== activeSession.current || soundOn.current !== on) return;
      soundOn.current = false;
      setMuted(true);
      playerRef.current?.setActive(false);
      toast.push("切换摄像头声音失败", { description: String(e), tone: "error" });
    }
  }

  useEffect(() => {
    let last = videoFrames.current;
    const id = window.setInterval(() => {
      const total = videoFrames.current;
      setStats({ fps: total - last, frames: decodedFrames.current, audio: audioFrames.current });
      last = total;
    }, 1000);
    return () => window.clearInterval(id);
  }, []);

  // Start on mount (or when the login session changes), stop on unmount.
  //
  // The id is allocated here, before the command is sent, so events that beat
  // the command's own reply are already accepted. Cleanup passes it back:
  // a superseded component can only stop its own stream, never the one that
  // replaced it (React StrictMode mounts effects twice in development).
  const sid = session?.sid;
  useEffect(() => {
    if (!sid) {
      setStreamState("idle");
      return;
    }
    const id = nextStreamId();
    activeSession.current = id;
    videoFrames.current = 0;
    audioFrames.current = 0;
    decodedFrames.current = 0;
    setStats({ fps: 0, frames: 0, audio: 0 });
    // The browser mock produces no media events, so it never gets past
    // "connecting" unless the snapshot says a stream is running; keep the
    // decoder check for real Tauri builds.
    setStreamState(decoderSupported() || !isTauri ? "connecting" : "no-decoder");

    api
      .startStream(device.ip, device.devId, sid, 0, false, id)
      .then(() => {
        // The status event carries the resolution on real hardware; in the
        // browser mock there are no events, so fall back to the snapshot.
        api
          .streamStatus()
          .then((info) => {
            if (activeSession.current !== id || !info?.running) return;
            if (!info.width) return;
            if (!isTauri) {
              setStreamState("live");
            } else if (info.receiving) {
              // Only claim "live" once frames flow; the status event also
              // flips this as soon as a keyframe arrives.
              setStreamState("live");
            }
            setStreamSize({ width: info.width, height: info.height });
          })
          .catch(() => {});
      })
      .catch((e) => {
        if (activeSession.current !== id) return;
        setStreamState("error");
        toast.push("视频流启动失败", {
          description: e instanceof Error ? e.message : String(e),
          tone: "error",
        });
      });

    return () => {
      if (activeSession.current === id) activeSession.current = 0;
      soundOn.current = false;
      playerRef.current?.setActive(false);
      setMuted(true);
      api.stopStream(id).catch(() => {});
    };
  }, [device.ip, device.devId, sid, toast]);

  // Talk uses its own connection to the camera, opened on first press and
  // closed when the button is released: leaving it open would keep the
  // microphone live, which nobody expects from a push-to-talk button.
  async function startTalking() {
    if (!sid || talkingRef.current) return;
    const attempt = ++talkAttempt.current;
    talkingRef.current = true;
    setTalking(true);
    try {
      let info = await api.startTalk(device.ip, device.devId, sid);
      if (attempt !== talkAttempt.current) {
        if (!talkingRef.current) void api.stopTalk().catch(() => {});
        return;
      }
      while (attempt === talkAttempt.current) {
        if (!info.running) throw new Error(info.error || "喊话连接已关闭");
        setTalkReady(info.linked);
        await new Promise((resolve) => window.setTimeout(resolve, info.linked ? 500 : 100));
        if (attempt !== talkAttempt.current) return;
        const status = await api.talkStatus();
        if (!status) throw new Error("喊话连接已关闭");
        info = status;
      }
    } catch (e) {
      if (attempt !== talkAttempt.current) return;
      stopTalking();
      toast.push("喊话中断", {
        description: e instanceof Error ? e.message : String(e),
        tone: "error",
      });
    }
  }

  function stopTalking() {
    if (!talkingRef.current) return;
    talkAttempt.current++;
    talkingRef.current = false;
    setTalking(false);
    setTalkReady(false);
    api.stopTalk().catch(() => {});
  }

  useEffect(() => {
    return () => {
      talkAttempt.current++;
      talkingRef.current = false;
      api.stopTalk().catch(() => {});
    };
  }, []);

  // Flip to "live" the moment the decoder draws its first frame. Keyed off
  // `stats.frames` (updated once a second) so this runs rarely.
  useEffect(() => {
    if (stats.frames > 0) setStreamState((s) => (s === "live" ? s : "live"));
  }, [stats.frames]);

  const time = now.toLocaleTimeString("zh-CN", { hour12: false });

  // A held direction repeats, because one frame is one small nudge. Releasing
  // sends a stop frame so the camera never keeps moving after the user lets go.
  // Panels that only support one axis simply ignore the other one.
  function sendPtz() {
    const dirs = heldDirs.current;
    api
      .ptzMove({
        left: dirs.has("left"),
        right: dirs.has("right"),
        up: dirs.has("up"),
        down: dirs.has("down"),
      })
      .catch(() => {});
  }

  function pressDir(dir: Direction) {
    if (heldDirs.current.has(dir)) return;
    heldDirs.current.add(dir);
    sendPtz();
  }

  function releaseDir(dir: Direction) {
    if (!heldDirs.current.delete(dir)) return;
    sendPtz();
  }

  useEffect(() => {
    const id = window.setInterval(() => {
      if (heldDirs.current.size > 0) sendPtz();
    }, PTZ_REPEAT_MS);
    return () => {
      window.clearInterval(id);
      if (heldDirs.current.size > 0) {
        heldDirs.current.clear();
        sendPtz();
      }
    };
  }, []);

  // Light and night vision are one-shot commands. The camera has no status
  // channel for them, so the UI records the requested mode optimistically and
  // warns when the frame could not be sent (no live socket).
  function chooseLight(mode: LightMode) {
    setLight(mode);
    api.setLight(mode).then((sent) => {
      if (!sent) toast.push("灯光命令未送达", { description: "视频流未连接", tone: "error" });
    }).catch(() => {});
  }

  function chooseNight(mode: LightMode) {
    setNight(mode);
    api.setNightVision(mode).then((sent) => {
      if (!sent) toast.push("夜视命令未送达", { description: "视频流未连接", tone: "error" });
    }).catch(() => {});
  }

  function snapshot() {
    toast.push("已请求截图", { description: "后端接入后会把截图保存到图片目录。", tone: "info" });
  }

  async function toggleFullscreen() {
    if (!stageRef.current) return;
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await stageRef.current.requestFullscreen();
    } catch {
      toast.push("无法进入全屏", { tone: "error" });
    }
  }

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <header className="flex items-center justify-between gap-4 px-7 pb-4 pt-7">
        <div className="flex min-w-0 items-center gap-3">
          <button
            onClick={onBack}
            aria-label="返回设备列表"
            title="返回设备列表"
            className="grid size-9 shrink-0 place-items-center rounded-xl border border-line bg-panel/60 text-muted transition-colors hover:border-brand/40 hover:text-fg"
          >
            <ChevronLeft className="size-4" />
          </button>
          <div className="grid size-10 shrink-0 place-items-center rounded-xl border border-line bg-bg-soft text-brand">
            <Cctv className="size-5" />
          </div>
          <div className="min-w-0">
            <h1 className="truncate text-[16px] font-semibold tracking-tight">{name}</h1>
            <p className="mt-0.5 flex items-center gap-1.5 text-[11px] text-muted">
              <Wifi className="size-3" />
              {device.ip}:{device.mainPort}
              <span className="text-muted/40">·</span>
              ID {device.devId}
            </p>
          </div>
        </div>
        <div className="flex items-center gap-2">
          <span
            className={`flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[10.5px] font-medium ${
              session
                ? "border-emerald-500/25 bg-emerald-500/10 text-emerald-400"
                : "border-line bg-bg-soft text-muted"
            }`}
          >
            <span className={`size-1.5 rounded-full ${session ? "bg-emerald-400" : "bg-muted/50"}`} />
            {session ? "已登录" : "未登录"}
          </span>
          <IconButton label="全屏" onClick={toggleFullscreen}>
            <Maximize2 className="size-4" />
          </IconButton>
        </div>
      </header>

      <div className="flex min-h-0 flex-1 flex-col gap-4 px-7 pb-7">
        <div
          ref={stageRef}
          className="relative min-h-0 flex-1 overflow-hidden rounded-2xl border border-line bg-[#05080a]"
        >
          <div className="absolute inset-0 opacity-[0.35]">
            <div
              className="absolute inset-0"
              style={{
                backgroundImage:
                  "linear-gradient(rgba(45,212,191,0.07) 1px, transparent 1px), linear-gradient(90deg, rgba(45,212,191,0.07) 1px, transparent 1px)",
                backgroundSize: "48px 48px",
              }}
            />
            <div className="drift absolute -left-24 top-1/4 size-80 rounded-full bg-brand/10 blur-3xl" />
            <div className="drift absolute -right-20 bottom-0 size-96 rounded-full bg-cyan-500/10 blur-3xl" />
          </div>
          <div className="grain absolute inset-0 opacity-[0.15]" />

          {/* The canvas is sized to the decoded frame and drawn by the
              WebCodecs sink; the backdrop stays visible until the first frame. */}
          <canvas
            ref={canvasRef}
            className="absolute inset-0 size-full object-contain transition-transform duration-200 ease-out"
            style={{ transform: `scale(${zoom})` }}
          />

          {streamState !== "live" && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-4">
              <motion.div
                animate={{ scale: [1, 1.04, 1], opacity: [0.85, 1, 0.85] }}
                transition={{ duration: 4.5, repeat: Infinity, ease: "easeInOut" }}
                className="relative grid size-20 place-items-center rounded-3xl border border-brand/25 bg-brand/5 text-brand"
              >
                <Cctv className="size-9" strokeWidth={1.4} />
                <span className="absolute inset-0 rounded-3xl border border-brand/10" />
              </motion.div>
              <div className="text-center">
                <p className="text-[13px] font-medium text-white/85">
                  {streamState === "connecting"
                    ? "正在建立视频通道"
                    : streamState === "no-decoder"
                      ? "当前环境不支持视频解码"
                      : streamState === "error"
                        ? "视频流已中断"
                        : streamState === "stopped"
                          ? "视频流已停止"
                          : "正在连接摄像头"}
                </p>
                <p className="mt-1 text-[11px] text-white/40">
                  {streamState === "connecting"
                    ? "正在等待设备返回关键帧"
                    : streamState === "no-decoder"
                      ? "需要支持 WebCodecs 的 WebKitGTK 2.46+"
                      : streamState === "error"
                        ? "请检查设备连接后重新进入"
                        : "正在恢复会话，实时画面随后显示"}
                </p>
              </div>
            </div>
          )}

          <div className="pointer-events-none absolute inset-x-4 top-4 flex items-start justify-between">
            <div className="flex items-center gap-2">
              <span className="flex items-center gap-1.5 rounded-lg border border-white/10 bg-black/40 px-2 py-1 text-[10px] font-medium text-white/70 backdrop-blur">
                <span
                  className={`size-1.5 rounded-full ${
                    streamState === "live"
                      ? "bg-emerald-400 shadow-[0_0_6px_rgba(52,211,153,0.8)]"
                      : streamState === "error"
                        ? "bg-red-400"
                        : "bg-white/30"
                  }`}
                />
                LIVE
              </span>
              <span className="rounded-lg border border-white/10 bg-black/40 px-2 py-1 text-[10px] tabular-nums text-white/50 backdrop-blur">
                {streamSize ? `${streamSize.width}×${streamSize.height}` : "待接入"}
              </span>
            </div>
            <div className="flex items-center gap-1.5 rounded-lg border border-white/10 bg-black/40 px-2 py-1 text-[10px] tabular-nums text-white/60 backdrop-blur">
              <Clock3 className="size-3" />
              {time}
            </div>
          </div>

          {streamState === "live" && (
            <div className="pointer-events-none absolute bottom-4 right-4 flex items-center gap-2 rounded-lg border border-white/10 bg-black/40 px-2.5 py-1 text-[10px] tabular-nums text-white/60 backdrop-blur">
              <span>{stats.fps} fps</span>
              <span className="text-white/25">·</span>
              <span>已解码 {stats.frames} 帧</span>
              {stats.audio > 0 && (
                <>
                  <span className="text-white/25">·</span>
                  <span>音频 {stats.audio}</span>
                </>
              )}
            </div>
          )}

          {recording && (
            <motion.div
              initial={{ opacity: 0, y: 6 }}
              animate={{ opacity: 1, y: 0 }}
              className="pointer-events-none absolute bottom-4 left-4 flex items-center gap-2 rounded-lg border border-red-500/30 bg-black/50 px-2.5 py-1.5 text-[11px] font-medium text-red-300 backdrop-blur"
            >
              <span className="pulse-dot size-2 rounded-full bg-red-500" />
              REC {String(Math.floor(elapsed / 60)).padStart(2, "0")}:{String(elapsed % 60).padStart(2, "0")}
            </motion.div>
          )}
        </div>

        <div className="flex items-stretch gap-4">
          <div className="flex items-center gap-4 rounded-2xl border border-line bg-panel/70 px-4 py-3 backdrop-blur-sm">
            <DPad onPress={pressDir} onRelease={releaseDir} />
            <div className="flex flex-col gap-1.5">
              <button
                onClick={() => setZoom((z) => Math.min(ZOOM_MAX, z * ZOOM_STEP))}
                disabled={zoom >= ZOOM_MAX}
                title="放大"
                aria-label="放大"
                className="grid size-8 place-items-center rounded-lg border border-line bg-bg-soft/60 text-muted transition-colors hover:border-brand/40 hover:text-brand disabled:opacity-40"
              >
                <ZoomIn className="size-4" />
              </button>
              <button
                onClick={() => setZoom((z) => Math.max(ZOOM_MIN, z / ZOOM_STEP))}
                disabled={zoom <= ZOOM_MIN}
                title="缩小"
                aria-label="缩小"
                className="grid size-8 place-items-center rounded-lg border border-line bg-bg-soft/60 text-muted transition-colors hover:border-brand/40 hover:text-brand disabled:opacity-40"
              >
                <ZoomOut className="size-4" />
              </button>
              <span className="text-center text-[10px] tabular-nums text-muted/70">{zoom.toFixed(1)}×</span>
            </div>
          </div>

          <div className="flex flex-1 flex-col justify-center gap-2.5 rounded-2xl border border-line bg-panel/70 px-4 py-3 backdrop-blur-sm">
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-2 text-[11px] text-muted">
                <Radio className={`size-3.5 ${streamState === "live" ? "text-brand/70" : "text-muted/50"}`} />
                {streamState === "live" ? "控制通道已连接" : "控制通道未连接"}
              </div>
              <div className="flex items-center gap-4">
                <div className="flex items-center gap-2">
                  {light === "off" ? (
                    <LightbulbOff className="size-3.5 text-muted" />
                  ) : (
                    <Lightbulb className={`size-3.5 ${light === "on" ? "text-amber-300" : "text-muted"}`} />
                  )}
                  <span className="text-[11px] text-muted">灯光</span>
                  <ModeSwitch value={light} onChange={chooseLight} />
                </div>
                <div className="flex items-center gap-2">
                  <MoonStar className={`size-3.5 ${night === "on" ? "text-brand" : "text-muted"}`} />
                  <span className="text-[11px] text-muted">夜视</span>
                  <ModeSwitch value={night} onChange={chooseNight} />
                </div>
              </div>
            </div>
            <div className="flex items-center justify-end gap-1.5">
              <button
                onClick={snapshot}
                aria-label="截图"
                title="截图"
                className="flex h-9 items-center gap-1.5 rounded-lg border border-line bg-bg-soft/60 px-3 text-[11.5px] text-fg transition-all hover:border-brand/40 hover:text-brand active:scale-95"
              >
                <Camera className="size-3.5" />
                截图
              </button>
              <button
                onClick={() => setRecording((r) => !r)}
                aria-label={recording ? "停止录制" : "录制"}
                title={recording ? "停止录制" : "录制"}
                className={`flex h-9 items-center gap-1.5 rounded-lg border px-3 text-[11.5px] transition-all active:scale-95 ${
                  recording
                    ? "border-red-500/40 bg-red-500/10 text-red-300"
                    : "border-line bg-bg-soft/60 text-fg hover:border-red-400/40 hover:text-red-300"
                }`}
              >
                {recording ? <Square className="size-3.5 fill-current" /> : <Video className="size-3.5" />}
                {recording ? "停止" : "录制"}
              </button>
              <button
                onPointerDown={(e) => {
                  e.currentTarget.setPointerCapture(e.pointerId);
                  void startTalking();
                }}
                onPointerUp={stopTalking}
                onPointerCancel={stopTalking}
                onLostPointerCapture={stopTalking}
                onContextMenu={(e) => e.preventDefault()}
                disabled={!session}
                aria-label="按住说话"
                title={session ? "按住说话" : "登录后才能喊话"}
                className={`flex h-9 touch-none select-none items-center gap-1.5 rounded-lg border px-3 text-[11.5px] transition-all disabled:cursor-not-allowed disabled:opacity-40 ${
                  talking
                    ? "border-brand/60 bg-brand/15 text-brand"
                    : "border-line bg-bg-soft/60 text-fg hover:border-brand/40 hover:text-brand"
                }`}
              >
                {talking && talkReady ? (
                  <Mic className="size-3.5 animate-pulse" />
                ) : (
                  <MicOff className="size-3.5" />
                )}
                {talking ? (talkReady ? "正在喊话" : "连接中") : "按住说话"}
              </button>
              <IconButton label={muted ? "取消静音" : "静音"} onClick={toggleMuted} className="size-9 rounded-lg border border-line bg-bg-soft/60">
                {muted ? <VolumeX className="size-4" /> : <Volume2 className="size-4" />}
              </IconButton>
            </div>
          </div>
        </div>

        <div className="flex items-center justify-between px-1 text-[10.5px] text-muted/70">
          <span className="flex items-center gap-1.5">
            <Cctv className="size-3" />
            {session ? `会话 ${session.domain || "本地"} · sid ${session.sid}` : "会话未建立"}
          </span>
          <span>xvv desktop 0.1.0</span>
        </div>
      </div>
    </div>
  );
}
