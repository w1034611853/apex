import { disable, enable } from "@tauri-apps/plugin-autostart";

export type AspectMode =
  "auto" | "native" | "stretch4x3" | "stretch16x10" | "native21x9";

export type Preferences = {
  microphone?: boolean;
  output_dir: string;
  auto_analyze: boolean;
  overlay_enabled: boolean;
  aspect_mode: AspectMode;
  hwapex_unlocked: boolean;
  onboarding_completed: boolean;
};

export const DEFAULT_PREFERENCES: Preferences = {
  output_dir: "",
  auto_analyze: true,
  overlay_enabled: true,
  aspect_mode: "auto",
  hwapex_unlocked: false,
  onboarding_completed: false,
};

export const AUTO_START_WATCH_KEY = "apex-replay.auto-start-watch";
export const MINIMIZE_TO_TRAY_KEY = "apex-replay.minimize-to-tray";

export function shouldAutoOpenOnboarding({
  isDesktop,
  preferencesLoaded,
  matchesLoaded,
  onboardingCompleted,
  matchCount,
}: {
  isDesktop: boolean;
  preferencesLoaded: boolean;
  matchesLoaded: boolean;
  onboardingCompleted: boolean;
  matchCount: number;
}) {
  return (
    isDesktop &&
    preferencesLoaded &&
    matchesLoaded &&
    !onboardingCompleted &&
    matchCount === 0
  );
}

function browserStorage() {
  return typeof window === "undefined" ? undefined : window.localStorage;
}

export async function setAutostartEnabled(enabled: boolean) {
  if (enabled) await enable();
  else await disable();
}

export function readAutoStartWatch(
  storage: Pick<Storage, "getItem"> | undefined = browserStorage(),
) {
  return storage?.getItem(AUTO_START_WATCH_KEY) === "true";
}

export function persistAutoStartWatch(
  enabled: boolean,
  storage: Pick<Storage, "setItem"> | undefined = browserStorage(),
) {
  storage?.setItem(AUTO_START_WATCH_KEY, String(enabled));
}

export function readMinimizeToTray(
  storage: Pick<Storage, "getItem"> | undefined = browserStorage(),
) {
  return storage?.getItem(MINIMIZE_TO_TRAY_KEY) !== "false";
}

export function persistMinimizeToTray(
  enabled: boolean,
  storage: Pick<Storage, "setItem"> | undefined = browserStorage(),
) {
  storage?.setItem(MINIMIZE_TO_TRAY_KEY, String(enabled));
}
