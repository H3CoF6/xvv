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

/**
 * How long the colour cross-fade runs. Must match `--theme-fade` in index.css.
 *
 * Switching the theme used to play a full-screen circular wipe that painted an
 * opaque overlay over the whole window; on WebKitGTK the overlay and the theme
 * change landed in different frames, so the app flashed to a blank page. A
 * plain colour transition on the existing elements has no overlay and cannot
 * hide the UI.
 */
const FADE_MS = 260;
let fadeTimer = 0;

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [mode, setMode] = useState<Mode>(() => loadPrefs().theme);

  useEffect(() => {
    const root = document.documentElement;
    root.classList.toggle("dark", mode === "dark");
    const prefs = loadPrefs();
    savePrefs({ ...prefs, theme: mode });
  }, [mode]);

  const toggle = useCallback(
    (_origin?: Origin) => {
      // Transition only while the switch happens: keeping it always on would
      // make hover and modal animations feel sluggish.
      const root = document.documentElement;
      root.classList.add("theme-fade");
      window.clearTimeout(fadeTimer);
      fadeTimer = window.setTimeout(() => root.classList.remove("theme-fade"), FADE_MS + 40);
      setMode((current) => (current === "dark" ? "light" : "dark"));
    },
    [],
  );

  return <Ctx.Provider value={{ mode, toggle }}>{children}</Ctx.Provider>;
}
