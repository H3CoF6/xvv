import { motion } from "framer-motion";
import {
  ArrowUpRight,
  Cctv,
  CirclePlus,
  HardDrive,
  MapPin,
  Radar,
  ShieldCheck,
  Wifi,
  WifiOff,
} from "lucide-react";
import type { DeviceInfo } from "../lib/bridge";
import type { SavedDevice } from "../lib/prefs";
import { Button } from "../components/ui";

type Display = DeviceInfo & { name?: string; manual?: boolean };

function blipPosition(index: number) {
  const angle = ((index * 137.5) % 360) * (Math.PI / 180);
  const radius = 26 + ((index * 17) % 22);
  return { x: 50 + Math.cos(angle) * radius, y: 50 + Math.sin(angle) * radius };
}

function RadarView({ devices }: { devices: Display[] }) {
  const online = devices.filter((d) => d.online);
  return (
    <div className="relative aspect-square w-full">
      <div className="absolute inset-0 rounded-full border border-line" />
      <div className="absolute inset-[12%] rounded-full border border-line" />
      <div className="absolute inset-[26%] rounded-full border border-line" />
      <div className="absolute inset-[40%] rounded-full border border-line" />
      <div className="absolute left-1/2 top-0 h-full w-px -translate-x-1/2 bg-line/60" />
      <div className="absolute top-1/2 left-0 h-px w-full -translate-y-1/2 bg-line/60" />
      <div
        className="radar-sweep absolute inset-0 rounded-full"
        style={{
          background: "conic-gradient(from 0deg, transparent 0deg, transparent 300deg, var(--brand-soft) 350deg, color-mix(in oklab, var(--brand) 45%, transparent) 360deg)",
          maskImage: "radial-gradient(circle, black 0%, black 70%, transparent 71%)",
        }}
      />
      <div className="absolute left-1/2 top-1/2 grid size-9 -translate-x-1/2 -translate-y-1/2 place-items-center rounded-full border border-brand/30 bg-panel/70 text-brand backdrop-blur">
        <Cctv className="size-4" />
      </div>
      {online.map((d, i) => {
        const pos = blipPosition(i + d.devId % 7);
        return (
          <motion.div
            key={d.devId}
            className="absolute"
            style={{ left: `${pos.x}%`, top: `${pos.y}%` }}
            initial={{ opacity: 0, scale: 0 }}
            animate={{ opacity: 1, scale: 1 }}
            transition={{ type: "spring", stiffness: 300, damping: 18 }}
          >
            <span className="absolute left-1/2 top-1/2 size-2 -translate-x-1/2 -translate-y-1/2 rounded-full bg-brand shadow-[0_0_12px_var(--brand)]" />
            <span className="pulse-dot absolute left-1/2 top-1/2 size-5 -translate-x-1/2 -translate-y-1/2 rounded-full border border-brand/50" />
          </motion.div>
        );
      })}
    </div>
  );
}

function DeviceCard({
  device,
  index,
  onOpen,
}: {
  device: Display;
  index: number;
  onOpen: () => void;
}) {
  return (
    <motion.button
      layout
      initial={{ opacity: 0, y: 14, scale: 0.98 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, scale: 0.97 }}
      transition={{ delay: Math.min(index * 0.04, 0.24), type: "spring", stiffness: 320, damping: 28 }}
      whileHover={{ y: -3 }}
      onClick={onOpen}
      className="no-drag group relative overflow-hidden rounded-2xl border border-line bg-panel/75 p-4 text-left backdrop-blur-sm transition-colors hover:border-brand/40 hover:bg-panel"
    >
      <div className="pointer-events-none absolute inset-x-0 top-0 h-px bg-gradient-to-r from-transparent via-brand/40 to-transparent opacity-0 transition-opacity duration-300 group-hover:opacity-100" />
      <div className="flex items-start justify-between">
        <div className="relative grid size-11 place-items-center rounded-xl border border-line bg-bg-soft text-brand">
          <Cctv className="size-5" />
        </div>
        <span
          className={`flex items-center gap-1 rounded-full px-2 py-0.5 text-[10px] font-medium ${
            device.online ? "bg-emerald-500/10 text-emerald-400" : "bg-fg/5 text-muted"
          }`}
        >
          {device.online ? <Wifi className="size-3" /> : <WifiOff className="size-3" />}
          {device.online ? "在线" : "离线"}
        </span>
      </div>

      <h3 className="mt-3 truncate text-[13.5px] font-semibold tracking-tight">
        {device.name || "V380 摄像头"}
      </h3>
      <div className="mt-1 flex items-center gap-1.5 text-[11px] text-muted">
        <MapPin className="size-3 shrink-0" />
        <span className="truncate">
          {device.ip}:{device.mainPort}
        </span>
      </div>
      <div className="mt-1 flex items-center gap-1.5 text-[10.5px] text-muted/70">
        <HardDrive className="size-3 shrink-0" />
        <span className="truncate">
          ID {device.devId} · {device.mac || "MAC 未知"}
        </span>
      </div>

      <div className="mt-3 flex items-center justify-between border-t border-line pt-2.5">
        <span className="text-[10.5px] text-muted/70">{device.manual ? "手动添加" : "局域网发现"}</span>
        <span className="flex items-center gap-1 text-[10.5px] font-medium text-brand opacity-0 transition-opacity group-hover:opacity-100">
          登录
          <ArrowUpRight className="size-3" />
        </span>
      </div>
    </motion.button>
  );
}

export function ScanScreen({
  devices,
  saved,
  onSelect,
  onAdd,
}: {
  devices: DeviceInfo[];
  saved: SavedDevice[];
  onSelect: (device: DeviceInfo) => void;
  onAdd: () => void;
}) {
  const display: Display[] = devices.map((d) => {
    const s = saved.find((x) => x.devId === d.devId);
    return { ...d, name: s?.name, manual: s?.manual };
  });
  // Saved devices that are not on the LAN right now still get a card.
  const seen = new Set(display.map((d) => d.devId));
  saved.forEach((s) => {
    if (seen.has(s.devId)) return;
    display.push({
      devId: s.devId,
      mac: "",
      ip: s.ip,
      netmask: "",
      gateway: "",
      mainPort: 8800,
      online: false,
      firstSeenMs: 0,
      lastSeenMs: 0,
      name: s.name,
      manual: true,
    });
  });
  const online = display.filter((d) => d.online).length;

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <header className="flex items-end justify-between gap-6 px-8 pb-5 pt-8">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="text-[22px] font-semibold tracking-tight">设备发现</h1>
            <span className="flex items-center gap-1.5 rounded-full border border-brand/25 bg-brand-soft px-2 py-0.5 text-[10.5px] font-medium text-brand">
              <span className="pulse-dot size-1.5 rounded-full bg-brand" />
              扫描中
            </span>
          </div>
          <p className="mt-1 text-[12.5px] text-muted">同一局域网内的 V380 设备会自动出现</p>
        </div>
        <Button variant="subtle" onClick={onAdd}>
          <CirclePlus className="size-4" />
          添加设备
        </Button>
      </header>

      <div className="flex min-h-0 flex-1 gap-7 px-8 pb-8">
        <aside className="flex w-[268px] shrink-0 flex-col gap-4">
          <div className="rounded-2xl border border-line bg-panel/60 p-5 backdrop-blur-sm">
            <RadarView devices={display} />
            <div className="mt-4 flex items-center justify-between rounded-xl border border-line bg-bg-soft/60 px-3.5 py-2.5">
              <div>
                <p className="text-[10px] uppercase tracking-wider text-muted">在线设备</p>
                <p className="mt-0.5 text-lg font-semibold leading-none">{online}</p>
              </div>
              <div className="h-8 w-px bg-line" />
              <div className="text-right">
                <p className="text-[10px] uppercase tracking-wider text-muted">已保存</p>
                <p className="mt-0.5 text-lg font-semibold leading-none">{saved.length}</p>
              </div>
            </div>
          </div>

          <div className="flex items-start gap-3 rounded-2xl border border-line bg-panel/50 p-4">
            <ShieldCheck className="mt-0.5 size-4 shrink-0 text-brand" />
            <p className="text-[11px] leading-relaxed text-muted">
              账号密码使用应用密码派生的密钥加密保存在本机。
            </p>
          </div>
        </aside>

        <div className="min-h-0 flex-1 overflow-y-auto pr-1">
          {display.length === 0 ? (
            <div className="flex h-full flex-col items-center justify-center gap-3 text-center">
              <div className="grid size-16 place-items-center rounded-2xl border border-line bg-panel/60 text-muted">
                <Radar className="size-7" />
              </div>
              <p className="text-sm font-medium">正在扫描局域网…</p>
              <p className="max-w-[16rem] text-xs leading-relaxed text-muted">
                设备会在此自动出现。也可以手动添加。
              </p>
            </div>
          ) : (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(230px,1fr))] gap-4">
              {display.map((d, i) => (
                <DeviceCard key={d.devId} device={d} index={i} onOpen={() => onSelect(d)} />
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
