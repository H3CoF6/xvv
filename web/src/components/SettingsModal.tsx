import { AnimatePresence, motion } from "framer-motion";
import {
  Camera,
  Check,
  ChevronRight,
  CirclePlus,
  Cctv,
  KeyRound,
  Loader2,
  MapPin,
  RotateCcw,
  ShieldAlert,
  Trash2,
  Wifi,
  WifiOff,
  X,
} from "lucide-react";
import { useMemo, useState } from "react";
import { api, type DeviceInfo } from "../lib/bridge";
import { evaluatePassword, PASSWORD_RULES } from "../lib/password";
import type { SavedDevice } from "../lib/prefs";
import { useToast } from "../lib/toast";
import { Button, Modal, PasswordField, TextField } from "./ui";

type Tab = "devices" | "security";

export function SettingsModal({
  open,
  onClose,
  devices,
  saved,
  activeDevId,
  onAddDevice,
  onDeleteDevice,
  onSwitch,
  onReset,
}: {
  open: boolean;
  onClose: () => void;
  devices: DeviceInfo[];
  saved: SavedDevice[];
  activeDevId: number | null;
  onAddDevice: (device: SavedDevice) => void;
  onDeleteDevice: (devId: number) => void;
  onSwitch: (devId: number) => void;
  onReset: () => void;
}) {
  const [tab, setTab] = useState<Tab>("devices");
  return (
    <Modal
      open={open}
      onClose={onClose}
      title="设置"
      description="管理设备与应用安全"
      width="max-w-lg"
    >
      <div className="mb-5 flex rounded-xl border border-line bg-bg-soft/60 p-1">
        {(
          [
            ["devices", "设备", Camera],
            ["security", "安全", KeyRound],
          ] as const
        ).map(([id, label, Icon]) => (
          <button
            key={id}
            onClick={() => setTab(id)}
            className={`relative flex h-8 flex-1 items-center justify-center gap-1.5 rounded-lg text-[12px] font-medium transition-colors ${
              tab === id ? "text-fg" : "text-muted hover:text-fg"
            }`}
          >
            {tab === id && (
              <motion.span
                layoutId="settings-tab"
                className="absolute inset-0 rounded-lg border border-line bg-panel shadow-sm"
                transition={{ type: "spring", stiffness: 450, damping: 34 }}
              />
            )}
            <Icon className="relative size-3.5" />
            <span className="relative">{label}</span>
          </button>
        ))}
      </div>

      {tab === "devices" ? (
        <DevicesTab
          devices={devices}
          saved={saved}
          activeDevId={activeDevId}
          onAddDevice={onAddDevice}
          onDeleteDevice={onDeleteDevice}
          onSwitch={onSwitch}
        />
      ) : (
        <SecurityTab onReset={onReset} />
      )}
    </Modal>
  );
}

function DevicesTab({
  devices,
  saved,
  activeDevId,
  onAddDevice,
  onDeleteDevice,
  onSwitch,
}: {
  devices: DeviceInfo[];
  saved: SavedDevice[];
  activeDevId: number | null;
  onAddDevice: (device: SavedDevice) => void;
  onDeleteDevice: (devId: number) => void;
  onSwitch: (devId: number) => void;
}) {
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState("");
  const [ip, setIp] = useState("");
  const [devId, setDevId] = useState("");
  const [error, setError] = useState<string | null>(null);

  const rows = useMemo(() => {
    const map = new Map<number, SavedDevice & { live?: DeviceInfo }>();
    devices.forEach((d) => map.set(d.devId, { devId: d.devId, ip: d.ip, name: "", live: d }));
    saved.forEach((s) => {
      const live = map.get(s.devId)?.live ?? devices.find((d) => d.devId === s.devId);
      map.set(s.devId, { ...s, live });
    });
    return [...map.values()].sort(
      (a, b) => Number(b.live?.online ?? false) - Number(a.live?.online ?? false),
    );
  }, [devices, saved]);

  function submitAdd() {
    const id = Number(devId.trim());
    if (!name.trim()) return setError("请填写设备名称");
    if (!/^\d{1,3}(\.\d{1,3}){3}$/.test(ip.trim())) return setError("IP 地址格式不正确");
    if (!Number.isInteger(id) || id <= 0) return setError("设备 ID 必须是正整数");
    if (rows.some((r) => r.devId === id)) return setError("这个设备 ID 已经添加过了");
    onAddDevice({ devId: id, ip: ip.trim(), name: name.trim(), manual: true });
    setAdding(false);
    setName("");
    setIp("");
    setDevId("");
    setError(null);
  }

  return (
    <div className="space-y-4">
      <div className="flex items-center justify-between">
        <p className="text-[11px] font-semibold uppercase tracking-[0.14em] text-muted">我的设备</p>
        <Button size="sm" variant={adding ? "ghost" : "subtle"} onClick={() => setAdding((a) => !a)}>
          {adding ? <X className="size-3.5" /> : <CirclePlus className="size-3.5" />}
          {adding ? "取消" : "添加设备"}
        </Button>
      </div>

      <AnimatePresence initial={false}>
        {adding && (
          <motion.div
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
            className="overflow-hidden"
          >
            <div className="space-y-2.5 rounded-xl border border-line bg-bg-soft/50 p-3.5">
              <TextField
                icon={<Cctv className="size-4" />}
                placeholder="设备名称，例如 客厅摄像头"
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
              <div className="grid grid-cols-2 gap-2.5">
                <TextField
                  icon={<MapPin className="size-4" />}
                  placeholder="192.168.1.103"
                  value={ip}
                  onChange={(e) => setIp(e.target.value)}
                />
                <TextField
                  icon={<Camera className="size-4" />}
                  placeholder="设备 ID"
                  value={devId}
                  inputMode="numeric"
                  onChange={(e) => setDevId(e.target.value)}
                />
              </div>
              {error && <p className="text-[11px] text-danger">{error}</p>}
              <Button size="sm" className="w-full" onClick={submitAdd}>
                <CirclePlus className="size-3.5" />
                保存设备
              </Button>
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      {rows.length === 0 ? (
        <div className="flex flex-col items-center gap-2 rounded-xl border border-dashed border-line px-4 py-8 text-center">
          <Cctv className="size-6 text-muted/60" />
          <p className="text-[12px] text-muted">还没有设备</p>
          <p className="text-[10.5px] text-muted/60">扫描到的设备登录后会自动保存</p>
        </div>
      ) : (
        <ul className="space-y-1.5">
          {rows.map((row) => (
            <motion.li layout key={row.devId}>
              <div
                className={`group flex items-center gap-2.5 rounded-xl border px-3 py-2.5 transition-colors ${
                  activeDevId === row.devId
                    ? "border-brand/40 bg-brand-soft/50"
                    : "border-line bg-bg-soft/40 hover:border-brand/30"
                }`}
              >
                <button
                  onClick={() => onSwitch(row.devId)}
                  className="flex min-w-0 flex-1 items-center gap-2.5 text-left"
                  title="切换到这个设备"
                >
                  <span className="grid size-8 shrink-0 place-items-center rounded-lg border border-line bg-panel text-brand">
                    <Cctv className="size-4" />
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[12px] font-medium">
                      {row.name || `摄像头 ${row.devId}`}
                    </span>
                    <span className="mt-0.5 flex items-center gap-1 text-[10px] text-muted">
                      {row.live?.online ? <Wifi className="size-3" /> : <WifiOff className="size-3" />}
                      {row.live?.online ? "在线" : "离线"} · {row.ip}
                    </span>
                  </span>
                  {activeDevId === row.devId ? (
                    <span className="rounded-full bg-brand/15 px-1.5 py-0.5 text-[9.5px] font-medium text-brand">
                      当前
                    </span>
                  ) : (
                    <ChevronRight className="size-3.5 text-muted/50 transition-transform group-hover:translate-x-0.5" />
                  )}
                </button>
                <button
                  onClick={() => onDeleteDevice(row.devId)}
                  aria-label="删除设备"
                  title="删除设备"
                  className="grid size-7 shrink-0 place-items-center rounded-md text-muted/60 transition-colors hover:bg-danger/10 hover:text-danger"
                >
                  <Trash2 className="size-3.5" />
                </button>
              </div>
            </motion.li>
          ))}
        </ul>
      )}
      <p className="text-[10.5px] leading-relaxed text-muted/70">
        点击设备可切换；删除仅清除本机保存，不影响摄像头本身。
      </p>
    </div>
  );
}

function SecurityTab({ onReset }: { onReset: () => void }) {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmReset, setConfirmReset] = useState(false);
  const toast = useToast();
  const check = evaluatePassword(next);

  async function submit() {
    if (busy) return;
    if (!check.ok) return setError("新密码不满足要求");
    if (next !== confirm) return setError("两次输入的新密码不一致");
    setBusy(true);
    setError(null);
    try {
      await api.changeAppPassword(current, next, confirm);
      toast.push("应用密码已更新", { description: "已保存的摄像头密码已用新密钥重新加密。", tone: "success" });
      setCurrent("");
      setNext("");
      setConfirm("");
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="space-y-5">
      <div>
        <p className="mb-3 text-[11px] font-semibold uppercase tracking-[0.14em] text-muted">修改应用密码</p>
        <div className="space-y-2.5">
          <PasswordField icon={<KeyRound className="size-4" />} value={current} onChange={setCurrent} placeholder="当前密码" />
          <PasswordField icon={<KeyRound className="size-4" />} value={next} onChange={setNext} placeholder="新密码" invalid={!!next && !check.ok} />
          <PasswordField icon={<KeyRound className="size-4" />} value={confirm} onChange={setConfirm} placeholder="确认新密码" invalid={!!confirm && confirm !== next} />
        </div>
        <div className="mt-2.5 flex flex-wrap gap-x-3 gap-y-1">
          {PASSWORD_RULES.map((r) => {
            const ok = r.test(next);
            return (
              <span key={r.id} className={`flex items-center gap-1 text-[10px] ${ok ? "text-brand" : "text-muted/60"}`}>
                <Check className={`size-3 ${ok ? "opacity-100" : "opacity-30"}`} strokeWidth={3} />
                {r.label}
              </span>
            );
          })}
        </div>
        <AnimatePresence>
          {error && (
            <motion.p initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} className="mt-2 text-[11px] text-danger">
              {error}
            </motion.p>
          )}
        </AnimatePresence>
        <Button
          size="sm"
          className="mt-3 w-full"
          disabled={busy || !current || !check.ok || next !== confirm}
          onClick={submit}
        >
          {busy ? <Loader2 className="size-3.5 animate-spin" /> : <KeyRound className="size-3.5" />}
          更新密码
        </Button>
      </div>

      <div className="rounded-xl border border-danger/25 bg-danger/8 p-3.5">
        <div className="flex items-start gap-2.5">
          <ShieldAlert className="mt-0.5 size-4 shrink-0 text-danger" />
          <div className="min-w-0 flex-1">
            <p className="text-[12px] font-medium text-danger">重置应用</p>
            <p className="mt-0.5 text-[10.5px] leading-relaxed text-muted">
              删除应用密码与本机保存的全部摄像头账号。
            </p>
          </div>
          {confirmReset ? (
            <div className="flex shrink-0 gap-1.5">
              <Button size="sm" variant="ghost" onClick={() => setConfirmReset(false)}>
                取消
              </Button>
              <Button size="sm" variant="danger" onClick={onReset}>
                <RotateCcw className="size-3.5" />
                确认
              </Button>
            </div>
          ) : (
            <Button size="sm" variant="outline" className="shrink-0 border-danger/30 text-danger" onClick={() => setConfirmReset(true)}>
              重置
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

