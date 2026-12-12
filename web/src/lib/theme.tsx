import { AnimatePresence, motion } from "framer-motion";
import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from "react";
import { loadPrefs, savePrefs } from "./prefs";

type Mode = "dark" | "light";
type Origin = { x: number; y: number };

type ThemeCtx = {
  mode: Mode;
  toggle: (origin?: Origin) => void;
};

const Ctx = createContext<ThemeCtx>({ mode: "dark", toggle: () => {} });

export function useTheme() {
  return useContext(Ctx);
}

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [mode, setMode] = useState<Mode>(() => loadPrefs().theme);
  const [wave, setWave] = useState<{ origin: Origin; mode: Mode; id: number } | null>(null);

  useEffect(() => {
    const root = document.documentElement;
    root.classList.toggle("dark", mode === "dark");
    const prefs = loadPrefs();
    savePrefs({ ...prefs, theme: mode });
  }, [mode]);

  const toggle = useCallback(
    (origin?: Origin) => {
      const next: Mode = mode === "dark" ? "light" : "dark";
      const point = origin ?? {
        x: window.innerWidth - 60,
        y: window.innerHeight - 60,
      };
      setMode(next);
      setWave({ origin: point, mode: next, id: Date.now() });
    },
    [mode],
  );

  return (
    <Ctx.Provider value={{ mode, toggle }}>
      {children}
      <AnimatePresence>
        {wave && (
          <motion.div
            key={wave.id}
            className="pointer-events-none fixed inset-0 z-[200]"
            initial={{ clipPath: `circle(0px at ${wave.origin.x}px ${wave.origin.y}px)` }}
            animate={{ clipPath: `circle(160% at ${wave.origin.x}px ${wave.origin.y}px)` }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.75, ease: [0.22, 1, 0.36, 1] }}
            onAnimationComplete={() => setWave((w) => (w && w.id === wave.id ? null : w))}
            style={{
              background:
                wave.mode === "dark"
                  ? "radial-gradient(circle at 50% 50%, #0a1014 0%, #06090b 70%)"
                  : "radial-gradient(circle at 50% 50%, #f7f9fb 0%, #eef1f5 70%)",
            }}
          />
        )}
      </AnimatePresence>
    </Ctx.Provider>
  );
}
