import { AnimatePresence, motion } from "framer-motion";
import { AlertTriangle, CheckCircle2, Info } from "lucide-react";
import { createContext, useCallback, useContext, useMemo, useRef, useState, type ReactNode } from "react";

type Tone = "info" | "success" | "error";
type Toast = { id: number; title: string; description?: string; tone: Tone };

type ToastCtx = {
  push: (title: string, opts?: { description?: string; tone?: Tone }) => void;
};

const Ctx = createContext<ToastCtx>({ push: () => {} });

export function useToast() {
  return useContext(Ctx);
}

const iconFor = {
  info: Info,
  success: CheckCircle2,
  error: AlertTriangle,
} as const;

const toneClass = {
  info: "text-brand",
  success: "text-emerald-400",
  error: "text-danger",
} as const;

export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<Toast[]>([]);
  const seq = useRef(0);

  const push = useCallback(
    (title: string, opts?: { description?: string; tone?: Tone }) => {
      const id = ++seq.current;
      setToasts((prev) => [...prev.slice(-2), { id, title, description: opts?.description, tone: opts?.tone ?? "info" }]);
      window.setTimeout(() => {
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, 4200);
    },
    [],
  );

  const value = useMemo(() => ({ push }), [push]);

  return (
    <Ctx.Provider value={value}>
      {children}
      <div className="pointer-events-none fixed bottom-6 left-1/2 z-[300] flex w-[min(26rem,86vw)] -translate-x-1/2 flex-col gap-2">
        <AnimatePresence>
          {toasts.map((t) => {
            const Icon = iconFor[t.tone];
            return (
              <motion.div
                key={t.id}
                layout
                initial={{ opacity: 0, y: 16, scale: 0.97 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={{ opacity: 0, y: 10, scale: 0.98 }}
                transition={{ type: "spring", stiffness: 420, damping: 32 }}
                className="pointer-events-auto flex items-start gap-3 rounded-2xl border border-line bg-panel/90 px-4 py-3 shadow-[0_20px_50px_-24px_rgba(0,0,0,0.7)] backdrop-blur-xl"
              >
                <Icon className={`mt-0.5 size-4 shrink-0 ${toneClass[t.tone]}`} />
                <div className="min-w-0">
                  <p className="text-[13px] font-medium leading-snug">{t.title}</p>
                  {t.description && <p className="mt-0.5 text-xs leading-snug text-muted">{t.description}</p>}
                </div>
              </motion.div>
            );
          })}
        </AnimatePresence>
      </div>
    </Ctx.Provider>
  );
}
