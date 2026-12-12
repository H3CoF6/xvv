import { AnimatePresence, motion } from "framer-motion";
import { Loader2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { LoginModal } from "./components/LoginModal";
import { SettingsModal } from "./components/SettingsModal";
import { Sidebar, type View } from "./components/Sidebar";
import { Logo } from "./components/ui";
import { api, onDiscovery, type DeviceInfo, type LoginSession } from "./lib/bridge";
import { clearPrefs, loadPrefs, savePrefs, type Prefs, type SavedDevice } from "./lib/prefs";
import { useToast } from "./lib/toast";
import { ConsoleScreen } from "./screens/ConsoleScreen";
import { LockScreen } from "./screens/LockScreen";
import { ScanScreen } from "./screens/ScanScreen";
import { SetupScreen } from "./screens/SetupScreen";

type Stage = "boot" | "setup" | "lock" | "app";

function fallbackDevice(devId: number, ip: string): DeviceInfo {
  return {
    devId,
    mac: "",
    ip,
    netmask: "",
    gateway: "",
    mainPort: 8800,
    online: false,
    firstSeenMs: 0,
    lastSeenMs: 0,
  };
}

export default function App() {
  const [stage, setStage] = useState<Stage>("boot");
  const [prefs, setPrefs] = useState<Prefs>(loadPrefs);
  // Land on the camera view when a device is already chosen, so a second
  // launch goes straight back to the picture instead of the scan page.
  const [view, setView] = useState<View>(prefs.activeDevId ? "console" : "scan");
  // Auto-login attempts are keyed by `devId@ip`, so a discovery update that
  // reports a new address can retry, but an offline camera cannot spam logins.
  const autoLoginTried = useRef(new Set<string>());
  const [devices, setDevices] = useState<Record<number, DeviceInfo>>({});
  const [sessions, setSessions] = useState<Record<number, LoginSession>>({});
  const [loginDevice, setLoginDevice] = useState<DeviceInfo | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const toast = useToast();

  const updatePrefs = useCallback((patch: Partial<Prefs>) => {
    setPrefs((prev) => {
      const next = { ...prev, ...patch };
      savePrefs(next);
      return next;
    });
  }, []);

  useEffect(() => {
    api
      .appStatus()
      .then((s) => setStage(!s.initialized ? "setup" : s.unlocked ? "app" : "lock"))
      .catch(() => setStage("lock"));
  }, []);

  useEffect(() => {
    if (stage !== "app") return;
    api.startDiscovery().catch((e) => {
      toast.push("扫描启动失败", { description: e instanceof Error ? e.message : String(e), tone: "error" });
    });
    api
      .listDevices()
      .then((list) =>
        setDevices((prev) => {
          const next = { ...prev };
          list.forEach((d) => (next[d.devId] = d));
          return next;
        }),
      )
      .catch(() => {});
    const unlisten = onDiscovery((delta) => {
      setDevices((prev) => {
        const next = { ...prev };
        delta.added.forEach((d) => (next[d.devId] = d));
        delta.updated.forEach((d) => {
          if (next[d.devId]?.online === d.online && next[d.devId]?.ip === d.ip) return;
          next[d.devId] = d;
        });
        delta.removed.forEach((id) => {
          if (next[id]) next[id] = { ...next[id], online: false };
        });
        return next;
      });
    });
    return unlisten;
  }, [stage, toast]);

  const deviceList = useMemo(
    () =>
      Object.values(devices).sort(
        (a, b) => Number(b.online) - Number(a.online) || b.devId - a.devId,
      ),
    [devices],
  );

  const activeDevice = useMemo(() => {
    if (!prefs.activeDevId) return null;
    const live = devices[prefs.activeDevId];
    if (live) return live;
    const saved = prefs.devices.find((d) => d.devId === prefs.activeDevId);
    return saved ? fallbackDevice(saved.devId, saved.ip) : null;
  }, [devices, prefs.activeDevId, prefs.devices]);

  const nameFor = useCallback(
    (devId: number) =>
      prefs.devices.find((d) => d.devId === devId)?.name || `摄像头 ${String(devId).slice(-4)}`,
    [prefs.devices],
  );

  // Restore the camera session after a relaunch. The credential lives in the
  // vault, so the console can go straight to the picture instead of asking for
  // a login the user already completed once.
  useEffect(() => {
    if (stage !== "app" || view !== "console") return;
    const dev = activeDevice;
    if (!dev || sessions[dev.devId]) return;
    // Wait for the device to come back online before trying; discovery will
    // re-run this effect with the fresh address when that happens.
    const discovered = devices[dev.devId];
    if (discovered && !discovered.online) return;
    const key = `${dev.devId}@${dev.ip}`;
    // Synchronous guard: React StrictMode runs effects twice in development,
    // and a second attempt would otherwise race the first one.
    if (autoLoginTried.current.has(key)) return;
    autoLoginTried.current.add(key);

    (async () => {
      try {
        const cred = await api.loadCredential(dev.devId);
        if (!cred) {
          setLoginDevice(dev);
          return;
        }
        const session = await api.login(dev.ip, dev.devId, cred.username || "admin", cred.password);
        if (!session.result.ok) {
          setLoginDevice(dev);
          return;
        }
        setSessions((prev) => ({ ...prev, [dev.devId]: session }));
        // A previous attempt may have opened the login modal for this camera.
        setLoginDevice((cur) => (cur && cur.devId === dev.devId ? null : cur));
      } catch {
        // Camera unreachable or vault locked: fall back to the manual login.
        setLoginDevice(dev);
      }
    })();
  }, [stage, view, activeDevice, devices, sessions]);

  function handleLoginSuccess(session: LoginSession, username: string, password: string, remember: boolean) {
    const dev = loginDevice;
    if (!dev) return;
    setSessions((prev) => ({ ...prev, [dev.devId]: session }));
    if (remember) {
      api
        .saveCredential(dev.devId, username, password)
        .catch((e) =>
          toast.push("密码保存失败", { description: e instanceof Error ? e.message : String(e), tone: "error" }),
        );
    }
    setPrefs((prev) => {
      const exists = prev.devices.some((d) => d.devId === dev.devId);
      const next: Prefs = {
        ...prev,
        activeDevId: dev.devId,
        devices: exists
          ? prev.devices
          : [...prev.devices, { devId: dev.devId, ip: dev.ip, name: `摄像头 ${String(dev.devId).slice(-4)}` }],
      };
      savePrefs(next);
      return next;
    });
    setLoginDevice(null);
    setView("console");
    toast.push("登录成功", { description: `${nameFor(dev.devId)} 已连接`, tone: "success" });
  }

  function handleAddDevice(device: SavedDevice) {
    setPrefs((prev) => {
      const next: Prefs = { ...prev, devices: [...prev.devices.filter((d) => d.devId !== device.devId), device] };
      savePrefs(next);
      return next;
    });
    toast.push("设备已添加", { description: device.name, tone: "success" });
  }

  function handleDeleteDevice(devId: number) {
    setPrefs((prev) => {
      const next: Prefs = {
        ...prev,
        devices: prev.devices.filter((d) => d.devId !== devId),
        activeDevId: prev.activeDevId === devId ? null : prev.activeDevId,
      };
      savePrefs(next);
      return next;
    });
    api.deleteCredential(devId).catch(() => {});
    // The device is gone; allow a future re-add to auto-login again.
    autoLoginTried.current.clear();
    setSessions((prev) => {
      const next = { ...prev };
      delete next[devId];
      return next;
    });
    if (prefs.activeDevId === devId) setView("scan");
    toast.push("设备已删除", { description: "本机记录已清除", tone: "info" });
  }

  function handleSwitchDevice(devId: number) {
    updatePrefs({ activeDevId: devId });
    setSettingsOpen(false);
    // The console view is what retries the saved credential; the login modal
    // only appears there if the stored login no longer works.
    setView("console");
  }

  async function handleLock() {
    try {
      await api.lockApp();
    } finally {
      setSessions({});
      setLoginDevice(null);
      setSettingsOpen(false);
      setView("scan");
      // The vault is closed; unlocking must be allowed to auto-login again.
      autoLoginTried.current.clear();
      setStage("lock");
    }
  }

  async function handleResetAll() {
    await api.resetAppConfiguration();
    clearPrefs();
    setPrefs(loadPrefs());
    setSessions({});
    setDevices({});
    setSettingsOpen(false);
    setView("scan");
    autoLoginTried.current.clear();
    setStage("setup");
    toast.push("配置已重置", { description: "请重新设置应用密码。", tone: "success" });
  }

  if (stage === "boot") {
    return (
      <div className="grid h-full place-items-center">
        <div className="flex flex-col items-center gap-4">
          <Logo size={52} />
          <div className="flex items-center gap-2 text-[11px] text-muted">
            <Loader2 className="size-3.5 animate-spin" />
            正在启动…
          </div>
        </div>
      </div>
    );
  }

  if (stage === "setup") {
    return <SetupScreen onDone={() => setStage("app")} />;
  }

  if (stage === "lock") {
    return (
      <LockScreen
        onUnlocked={() => {
          // Unlocking restores the previously selected camera, not the scan
          // page; `handleLock` reset the view on the way out.
          setView(prefs.activeDevId ? "console" : "scan");
          setStage("app");
        }}
        onReset={() => {
          setPrefs(loadPrefs());
          setStage("setup");
        }}
      />
    );
  }

  const showConsole = view === "console" && activeDevice;

  return (
    <div className="flex h-full">
      <Sidebar
        view={view}
        onView={(v) => setView(v)}
        onSettings={() => setSettingsOpen(true)}
        onLock={handleLock}
        hasActiveDevice={!!activeDevice}
      />

      <main className="relative min-h-0 flex-1 overflow-hidden">
        <AnimatePresence mode="wait" initial={false}>
          {showConsole ? (
            <motion.div
              key="console"
              initial={{ opacity: 0, x: 18 }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, x: -12 }}
              transition={{ duration: 0.22, ease: [0.22, 1, 0.36, 1] }}
              className="h-full"
            >
              <ConsoleScreen
                device={activeDevice}
                name={nameFor(activeDevice.devId)}
                session={sessions[activeDevice.devId] ?? null}
                onBack={() => setView("scan")}
              />
            </motion.div>
          ) : (
            <motion.div
              key="scan"
              initial={{ opacity: 0, x: -16 }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, x: 12 }}
              transition={{ duration: 0.22, ease: [0.22, 1, 0.36, 1] }}
              className="h-full"
            >
              <ScanScreen
                devices={deviceList}
                saved={prefs.devices}
                onSelect={(d) => setLoginDevice(d)}
                onAdd={() => setSettingsOpen(true)}
              />
            </motion.div>
          )}
        </AnimatePresence>
      </main>

      <LoginModal
        device={loginDevice}
        open={!!loginDevice}
        onClose={() => setLoginDevice(null)}
        onSuccess={handleLoginSuccess}
        savedName={loginDevice ? nameFor(loginDevice.devId) : undefined}
      />

      <SettingsModal
        open={settingsOpen}
        onClose={() => setSettingsOpen(false)}
        devices={deviceList}
        saved={prefs.devices}
        activeDevId={prefs.activeDevId}
        onAddDevice={handleAddDevice}
        onDeleteDevice={handleDeleteDevice}
        onSwitch={handleSwitchDevice}
        onReset={() => {
          handleResetAll().catch((e) =>
            toast.push("重置失败", { description: e instanceof Error ? e.message : String(e), tone: "error" }),
          );
        }}
      />
    </div>
  );
}
