import { AnimatePresence, motion } from "framer-motion";
import { Lock, MonitorPlay, Moon, Radar, Settings2, Sun } from "lucide-react";
import { useRef } from "react";
import { useTheme } from "../lib/theme";
import { IconButton, Logo } from "./ui";

export type View = "scan" | "console";

export function Sidebar({
  view,
  onView,
  onSettings,
  onLock,
  hasActiveDevice,
}: {
  view: View;
  onView: (v: View) => void;
  onSettings: () => void;
  onLock: () => void;
  hasActiveDevice: boolean;
}) {
  const { mode, toggle } = useTheme();
  const themeBtn = useRef<HTMLButtonElement>(null);

  function toggleTheme() {
    const rect = themeBtn.current?.getBoundingClientRect();
    toggle(rect ? { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 } : undefined);
  }

  return (
    <nav className="relative z-20 flex w-[4.75rem] shrink-0 flex-col items-center gap-2 border-r border-line bg-panel/40 py-5 backdrop-blur-xl">
      <div className="mb-3">
        <Logo size={38} />
      </div>

      <IconButton label="设备扫描" active={view === "scan"} onClick={() => onView("scan")}>
        <Radar className="size-[18px]" />
      </IconButton>
      <IconButton
        label={hasActiveDevice ? "控制台" : "控制台（先选择设备）"}
        active={view === "console"}
        disabled={!hasActiveDevice}
        onClick={() => onView("console")}
        className="disabled:opacity-40"
      >
        <MonitorPlay className="size-[18px]" />
      </IconButton>

      <div className="my-1 h-px w-7 bg-line" />

      <IconButton label="设置" onClick={onSettings}>
        <Settings2 className="size-[18px]" />
      </IconButton>

      <div className="flex-1" />

      <button
        ref={themeBtn}
        onClick={toggleTheme}
        aria-label={mode === "dark" ? "切换到浅色模式" : "切换到深色模式"}
        title={mode === "dark" ? "切换到浅色模式" : "切换到深色模式"}
        className="group relative grid size-10 place-items-center overflow-hidden rounded-xl text-muted transition-colors hover:bg-fg/5 hover:text-fg"
      >
        <AnimatePresence mode="wait" initial={false}>
          <motion.span
            key={mode}
            initial={{ y: 14, opacity: 0, rotate: -45 }}
            animate={{ y: 0, opacity: 1, rotate: 0 }}
            exit={{ y: -14, opacity: 0, rotate: 45 }}
            transition={{ duration: 0.25, ease: "easeOut" }}
            className="absolute"
          >
            {mode === "dark" ? <Sun className="size-[18px]" /> : <Moon className="size-[18px]" />}
          </motion.span>
        </AnimatePresence>
        <span className="pointer-events-none absolute left-full z-50 ml-2 hidden whitespace-nowrap rounded-lg border border-line bg-panel px-2 py-1 text-[11px] font-medium text-fg opacity-0 shadow-lg transition-opacity duration-150 group-hover:opacity-100 lg:block">
          {mode === "dark" ? "浅色模式" : "深色模式"}
        </span>
      </button>

      <IconButton label="锁定应用" onClick={onLock}>
        <Lock className="size-[18px]" />
      </IconButton>
    </nav>
  );
}
