import { AnimatePresence, motion } from "framer-motion";
import { Cctv, KeyRound, Loader2, LogIn, MapPin, ShieldCheck, TriangleAlert, User } from "lucide-react";
import { useEffect, useState } from "react";
import { api, type DeviceInfo, type LoginSession } from "../lib/bridge";
import { Button, Modal, PasswordField, TextField } from "./ui";

const codeMessage: Record<number, string> = {
  1011: "该设备不存在这个用户名",
  1012: "密码不正确",
  1018: "设备 ID 不匹配，请检查是否连错设备",
};

export function LoginModal({
  device,
  open,
  onClose,
  onSuccess,
  savedName,
}: {
  device: DeviceInfo | null;
  open: boolean;
  onClose: () => void;
  onSuccess: (session: LoginSession, username: string, password: string, remember: boolean) => void;
  savedName?: string;
}) {
  const [username, setUsername] = useState("admin");
  const [password, setPassword] = useState("");
  const [remember, setRemember] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open || !device) return;
    setError(null);
    setBusy(false);
    setUsername("admin");
    setPassword("");
    api
      .loadCredential(device.devId)
      .then((cred) => {
        if (cred) {
          setUsername(cred.username || "admin");
          setPassword(cred.password);
        }
      })
      .catch(() => {});
  }, [open, device]);

  async function submit() {
    if (!device || !username || !password || busy) return;
    setBusy(true);
    setError(null);
    try {
      const session = await api.login(device.ip, device.devId, username, password);
      if (!session.result.ok) {
        setError(codeMessage[session.result.code] ?? `登录失败（错误码 ${session.result.code}）`);
        setBusy(false);
        return;
      }
      onSuccess(session, username, password, remember);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setBusy(false);
    }
  }

  return (
    <Modal
      open={open}
      onClose={() => !busy && onClose()}
      title={savedName || "登录摄像头"}
      description="使用摄像头自身的账号密码登录"
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            取消
          </Button>
          <Button onClick={submit} disabled={!username || !password || busy}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : <LogIn className="size-4" />}
            {busy ? "正在登录…" : "登录"}
          </Button>
        </>
      }
    >
      {device && (
        <div className="mb-4 flex items-center gap-3 rounded-xl border border-line bg-bg-soft/60 p-3">
          <div className="grid size-10 place-items-center rounded-lg border border-line bg-panel text-brand">
            <Cctv className="size-5" />
          </div>
          <div className="min-w-0 flex-1">
            <p className="text-[12px] font-medium">V380 摄像头</p>
            <p className="mt-0.5 flex items-center gap-1 text-[10.5px] text-muted">
              <MapPin className="size-3" />
              {device.ip}:{device.mainPort} · ID {device.devId}
            </p>
          </div>
          <span
            className={`rounded-full px-2 py-0.5 text-[10px] font-medium ${
              device.online ? "bg-emerald-500/10 text-emerald-400" : "bg-fg/5 text-muted"
            }`}
          >
            {device.online ? "在线" : "离线"}
          </span>
        </div>
      )}

      <div className="space-y-3">
        <div>
          <label className="mb-1.5 block text-xs font-medium text-muted">用户名</label>
          <TextField
            icon={<User className="size-4" />}
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            placeholder="摄像头用户名"
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                void submit();
              }
            }}
          />
        </div>
        <div>
          <label className="mb-1.5 block text-xs font-medium text-muted">密码</label>
          <PasswordField
            icon={<KeyRound className="size-4" />}
            value={password}
            onChange={setPassword}
            placeholder="摄像头密码"
            invalid={!!error}
            onEnter={submit}
          />
        </div>
      </div>

      <AnimatePresence>
        {error && (
          <motion.div
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto" }}
            exit={{ opacity: 0, height: 0 }}
            className="overflow-hidden"
          >
            <div className="mt-3 flex items-start gap-2 rounded-lg border border-danger/25 bg-danger/8 px-3 py-2">
              <TriangleAlert className="mt-0.5 size-3.5 shrink-0 text-danger" />
              <p className="text-[11px] leading-relaxed text-danger">{error}</p>
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      <button
        type="button"
        onClick={() => setRemember((r) => !r)}
        className="mt-4 flex w-full items-center gap-2.5 rounded-lg text-left text-[11px] text-muted transition-colors hover:text-fg"
      >
        <span
          className={`grid size-4 shrink-0 place-items-center rounded border transition-colors ${
            remember ? "border-brand bg-brand text-[#03120f]" : "border-line bg-bg-soft"
          }`}
        >
          {remember && <ShieldCheck className="size-3" strokeWidth={3} />}
        </span>
        记住密码（使用应用密码派生的密钥加密保存）
      </button>
    </Modal>
  );
}
