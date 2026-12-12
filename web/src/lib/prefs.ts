export type SavedDevice = {
  devId: number;
  ip: string;
  name: string;
  manual?: boolean;
};

export type Prefs = {
  theme: "dark" | "light";
  devices: SavedDevice[];
  activeDevId: number | null;
};

const KEY = "xvv.prefs.v1";

const defaults: Prefs = { theme: "dark", devices: [], activeDevId: null };

export function loadPrefs(): Prefs {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return { ...defaults };
    const parsed = JSON.parse(raw) as Partial<Prefs>;
    return {
      theme: parsed.theme === "light" ? "light" : "dark",
      devices: Array.isArray(parsed.devices) ? parsed.devices : [],
      activeDevId: typeof parsed.activeDevId === "number" ? parsed.activeDevId : null,
    };
  } catch {
    return { ...defaults };
  }
}

export function savePrefs(prefs: Prefs) {
  try {
    localStorage.setItem(KEY, JSON.stringify(prefs));
  } catch {
    /* storage full or blocked: UI still works for this session */
  }
}

export function clearPrefs() {
  try {
    localStorage.removeItem(KEY);
  } catch {
    /* ignore */
  }
}
