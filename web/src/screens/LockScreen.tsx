import { motion } from "framer-motion";
import { ArrowRight, Fingerprint, Loader2, Lock, RotateCcw, TriangleAlert } from "lucide-react";
import { useState } from "react";
import { api } from "../lib/bridge";
import { clearPrefs } from "../lib/prefs";
import { useToast } from "../lib/toast";
import { Button, Logo, Modal, PasswordField } from "../components/ui";

export function LockScreen({
  onUnlocked,
  onReset,
}: {
  onUnlocked: () => void;
  onReset: () => void;
}) {
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [shake, setShake] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [confirmReset, setConfirmReset] = useState(false);
  const [resetting, setResetting] = useState(false);
  const toast = useToast();

  async function submit() {
    if (!password || busy) return;
    setBusy(true);
    setError(null);
    try {
      const ok = await api.unlock(password);
      if (ok) {
        onUnlocked();
      } else {
        setError("密码不正确，请重试");
        setShake((s) => s + 1);
        setPassword("");
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setShake((s) => s + 1);
    } finally {
      setBusy(false);
    }
  }

  async function reset() {
    setResetting(true);
    try {
      await api.resetAppConfiguration();
      clearPrefs();
      toast.push("配置已重置", { description: "请重新设置应用密码。", tone: "success" });
      onReset();
    } catch (e) {
      toast.push("重置失败", { description: e instanceof Error ? e.message : String(e), tone: "error" });
    } finally {
      setResetting(false);
      setConfirmReset(false);
    }
  }

  return (
    <div className="relative flex h-full items-center justify-center overflow-hidden px-6">
      <motion.div
        className="drift pointer-events-none absolute -right-32 top-8 size-[30rem] rounded-full"
        style={{ background: "radial-gradient(circle, var(--glow-2), transparent 70%)" }}
      />
      <motion.div
        key={shake}
        initial={shake ? { x: -8 } : false}
        animate={{ x: 0 }}
        transition={{ type: "spring", stiffness: 900, damping: 12 }}
        className="relative w-full max-w-[24rem]"
      >
        <div className="mb-7 flex flex-col items-center text-center">
          <div className="relative">
            <Logo size={60} />
            <motion.span
              initial={{ scale: 0, y: 6 }}
              animate={{ scale: 1, y: 0 }}
              transition={{ delay: 0.25, type: "spring", stiffness: 400, damping: 22 }}
              className="absolute -bottom-1 -right-1 grid size-6 place-items-center rounded-full border-2 border-bg bg-panel text-brand shadow"
            >
              <Lock className="size-3" strokeWidth={2.6} />
            </motion.span>
          </div>
          <h1 className="mt-5 text-[24px] font-semibold tracking-tight">xvv desktop</h1>
          <p className="mt-1.5 flex items-center gap-1.5 text-[13px] text-muted">
            <Fingerprint className="size-3.5" />
            输入应用密码以解锁
          </p>
        </div>

        <div className="rounded-[1.4rem] border border-line bg-panel/80 p-6 shadow-[var(--shadow-panel)] backdrop-blur-xl">
          <PasswordField
            icon={<Lock className="size-4" />}
            value={password}
            onChange={setPassword}
            placeholder="应用密码"
            autoFocus
            invalid={!!error}
            onEnter={submit}
          />
          <div className="h-5 pt-1.5">
            {error && <p className="text-[11px] text-danger">{error}</p>}
          </div>
          <Button size="lg" className="w-full" disabled={!password || busy} onClick={submit}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : <ArrowRight className="size-4" />}
            {busy ? "正在解锁…" : "解锁"}
          </Button>
          <button
            onClick={() => setConfirmReset(true)}
            className="mt-4 flex w-full items-center justify-center gap-1.5 text-[11.5px] text-muted transition-colors hover:text-danger"
          >
            <RotateCcw className="size-3" />
            忘记密码？重置应用全部配置
          </button>
        </div>
      </motion.div>

      <Modal
        open={confirmReset}
        onClose={() => !resetting && setConfirmReset(false)}
        title="重置应用全部配置？"
        description="此操作会删除应用密码和本机保存的所有摄像头账号，无法撤销。"
        footer={
          <>
            <Button variant="ghost" onClick={() => setConfirmReset(false)} disabled={resetting}>
              取消
            </Button>
            <Button variant="danger" onClick={reset} disabled={resetting}>
              {resetting ? <Loader2 className="size-4 animate-spin" /> : <RotateCcw className="size-4" />}
              确认重置
            </Button>
          </>
        }
      >
        <div className="flex items-start gap-3 rounded-xl border border-danger/25 bg-danger/8 p-3.5">
          <TriangleAlert className="mt-0.5 size-4 shrink-0 text-danger" />
          <p className="text-xs leading-relaxed text-muted">
            重置后应用回到首次启动状态，需要重新设置应用密码。已保存的摄像头密码将永久丢失，需要重新登录。
          </p>
        </div>
      </Modal>
    </div>
  );
}
