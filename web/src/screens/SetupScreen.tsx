import { motion } from "framer-motion";
import { Check, KeyRound, Loader2, ShieldCheck, Sparkles } from "lucide-react";
import { useMemo, useState } from "react";
import { api } from "../lib/bridge";
import { evaluatePassword, PASSWORD_RULES, strengthLevel } from "../lib/password";
import { useToast } from "../lib/toast";
import { Button, Logo, PasswordField } from "../components/ui";

const strengthColors = ["", "#ef4444", "#f59e0b", "#eab308", "#10b981"];

export function SetupScreen({ onDone }: { onDone: () => void }) {
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const toast = useToast();

  const check = useMemo(() => evaluatePassword(password), [password]);
  const level = strengthLevel(password);
  const mismatch = confirm.length > 0 && confirm !== password;
  const canSubmit = check.ok && confirm === password && !busy;

  async function submit() {
    if (!canSubmit) return;
    setBusy(true);
    setError(null);
    try {
      await api.setupAppPassword(password, confirm);
      toast.push("应用密码已设置", { description: "配置已加密保存，正在进入设备扫描。", tone: "success" });
      onDone();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="relative flex h-full items-center justify-center overflow-hidden px-6">
      <motion.div
        className="drift pointer-events-none absolute -left-40 top-10 size-[34rem] rounded-full"
        style={{ background: "radial-gradient(circle, var(--glow-1), transparent 70%)" }}
      />
      <motion.div
        initial={{ opacity: 0, y: 20 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.5, ease: [0.22, 1, 0.36, 1] }}
        className="relative w-full max-w-[26rem]"
      >
        <div className="mb-8 flex flex-col items-center text-center">
          <motion.div
            initial={{ scale: 0.8, opacity: 0 }}
            animate={{ scale: 1, opacity: 1 }}
            transition={{ type: "spring", stiffness: 260, damping: 20, delay: 0.05 }}
          >
            <Logo size={64} />
          </motion.div>
          <h1 className="mt-5 text-[26px] font-semibold tracking-tight">xvv desktop</h1>
          <p className="mt-1.5 text-[13px] text-muted">首次启动，请先设置应用密码</p>
        </div>

        <div className="rounded-[1.4rem] border border-line bg-panel/80 p-6 shadow-[var(--shadow-panel)] backdrop-blur-xl">
          <div className="mb-5 flex items-start gap-3 rounded-xl border border-line bg-bg-soft/60 p-3">
            <ShieldCheck className="mt-0.5 size-4 shrink-0 text-brand" />
            <p className="text-[11.5px] leading-relaxed text-muted">
              密码只保存在本机，用于解锁应用并加密摄像头账号。忘记密码只能重置全部配置。
            </p>
          </div>

          <label className="mb-2 block text-xs font-medium text-muted">应用密码</label>
          <PasswordField
            readOnly={busy}
            icon={<KeyRound className="size-4" />}
            value={password}
            onChange={setPassword}
            placeholder="输入新密码"
            autoFocus
            invalid={!!password && !check.ok}
          />

          <div className="mt-3 flex items-center gap-3">
            <div className="flex h-1 flex-1 gap-1">
              {[1, 2, 3, 4].map((i) => (
                <div
                  key={i}
                  className="h-full flex-1 rounded-full bg-fg/10 transition-all duration-300"
                  style={{ background: i <= level ? strengthColors[level] : undefined }}
                />
              ))}
            </div>
            <span className="w-12 text-right text-[10px] font-medium text-muted">
              {["", "很弱", "一般", "较强", "很强"][level]}
            </span>
          </div>

          <div className="mt-4 grid grid-cols-2 gap-x-3 gap-y-2">
            {PASSWORD_RULES.map((rule, i) => {
              const ok = rule.test(password);
              return (
                <motion.div
                  key={rule.id}
                  initial={{ opacity: 0, x: -6 }}
                  animate={{ opacity: 1, x: 0 }}
                  transition={{ delay: 0.08 + i * 0.03 }}
                  className={`flex items-center gap-1.5 text-[11px] transition-colors ${ok ? "text-brand" : "text-muted/70"}`}
                >
                  <span
                    className={`grid size-3.5 place-items-center rounded-full border transition-all duration-200 ${
                      ok ? "border-brand bg-brand text-[#03120f]" : "border-line"
                    }`}
                  >
                    {ok && <Check className="size-2.5" strokeWidth={3.5} />}
                  </span>
                  {rule.label}
                </motion.div>
              );
            })}
          </div>

          <label className="mb-2 mt-5 block text-xs font-medium text-muted">确认密码</label>
          <PasswordField
            readOnly={busy}
            icon={<KeyRound className="size-4" />}
            value={confirm}
            onChange={setConfirm}
            placeholder="再次输入密码"
            invalid={mismatch}
          />
          <div className="h-5 pt-1.5">
            {mismatch && <p className="text-[11px] text-danger">两次输入的密码不一致</p>}
            {error && <p className="text-[11px] text-danger">{error}</p>}
          </div>

          <Button size="lg" className="w-full" disabled={!canSubmit} onClick={submit}>
            {busy ? <Loader2 className="size-4 animate-spin" /> : <Sparkles className="size-4" />}
            {busy ? "正在生成加密密钥…" : "开始使用"}
          </Button>
        </div>

        <p className="mt-5 text-center text-[11px] text-muted/60">所有数据均保存在本机，不会上传</p>
      </motion.div>
    </div>
  );
}
