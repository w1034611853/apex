import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useReducer, useRef } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, Update } from "@tauri-apps/plugin-updater";
import { desktop } from "./data";

export const FALLBACK_VERSION = "0.8.0";
export const RELEASES_URL =
  "https://github.com/w1034611853/apex/releases/latest";
export const RECORDING_WARNING = "当前正在录制对局，建议等本局结束后再重启更新";

export type DownloadProgress = { downloaded: number; total: number };
export type UpdatePhase =
  | "idle"
  | "checking"
  | "up-to-date"
  | "available"
  | "downloading"
  | "ready"
  | "error";
export type UpdateState = {
  phase: UpdatePhase;
  currentVersion: string;
  update: Update | null;
  progress: DownloadProgress;
  error: string;
};
export type UpdateAction =
  | { type: "version"; version: string }
  | { type: "checking" }
  | { type: "available"; update: Update }
  | { type: "up-to-date" }
  | { type: "downloading"; progress: DownloadProgress }
  | { type: "ready" }
  | { type: "error"; error: string };

export const initialUpdateState: UpdateState = {
  phase: "idle",
  currentVersion: FALLBACK_VERSION,
  update: null,
  progress: { downloaded: 0, total: 0 },
  error: "",
};

export function updateReducer(
  state: UpdateState,
  action: UpdateAction,
): UpdateState {
  switch (action.type) {
    case "version":
      return { ...state, currentVersion: action.version };
    case "checking":
      return {
        ...initialUpdateState,
        currentVersion: state.currentVersion,
        phase: "checking",
      };
    case "available":
      return {
        ...state,
        phase: "available",
        update: action.update,
        progress: { downloaded: 0, total: 0 },
        error: "",
      };
    case "up-to-date":
      return { ...state, phase: "up-to-date", update: null, error: "" };
    case "downloading":
      return {
        ...state,
        phase: "downloading",
        progress: action.progress,
        error: "",
      };
    case "ready":
      return { ...state, phase: "ready", error: "" };
    case "error":
      return { ...state, phase: "error", error: action.error };
  }
}

export function downloadPercent({ downloaded, total }: DownloadProgress) {
  if (total <= 0) return 0;
  return Math.min(100, Math.max(0, Math.round((downloaded / total) * 100)));
}

export function formatMB(bytes: number) {
  return (Math.max(0, bytes) / 1024 / 1024).toFixed(1);
}

export function assertUpdateAllowed(recording: boolean) {
  if (recording) throw new Error(RECORDING_WARNING);
}

export async function getCurrentVersion() {
  if (!desktop) return FALLBACK_VERSION;
  try {
    return await getVersion();
  } catch {
    return FALLBACK_VERSION;
  }
}

export async function checkForUpdate() {
  if (!desktop)
    throw new Error("浏览器预览无法检查更新，请前往 Releases 下载桌面版。");
  return check();
}

export async function downloadUpdate(
  update: Update,
  onProgress: (progress: DownloadProgress) => void,
  recording: boolean,
) {
  assertUpdateAllowed(recording);
  let downloaded = 0;
  let total = 0;
  await update.download((event) => {
    if (event.event === "Started") {
      total = event.data.contentLength ?? 0;
      downloaded = 0;
    } else if (event.event === "Progress") {
      downloaded += event.data.chunkLength;
    }
    onProgress({ downloaded, total });
  });
}

export async function installDownloaded(update: Update) {
  await invoke("prepare_install");
  try {
    await update.install();
    await relaunch();
  } catch (error) {
    await invoke("cancel_install");
    throw error;
  }
}

export function useUpdater(recording: boolean) {
  const [state, dispatch] = useReducer(updateReducer, initialUpdateState);
  const stateRef = useRef(state);
  const downloaded = useRef<Update | null>(null);
  const recordingRef = useRef(recording);
  stateRef.current = state;
  recordingRef.current = recording;

  const runCheck = useCallback(async (silent = false) => {
    if (!silent) dispatch({ type: "checking" });
    try {
      const version = await getCurrentVersion();
      dispatch({ type: "version", version });
      const update = await checkForUpdate();
      if (update) dispatch({
        type: "available",
        update: downloaded.current?.version === update.version ? downloaded.current : update,
      });
      else if (!silent) dispatch({ type: "up-to-date" });
    } catch (error) {
      if (!silent) dispatch({ type: "error", error: String(error) });
    }
  }, []);

  useEffect(() => {
    void getCurrentVersion().then((version) =>
      dispatch({ type: "version", version }),
    );
    if (!desktop) return;
    const timer = window.setTimeout(() => void runCheck(true), 3000);
    return () => window.clearTimeout(timer);
  }, [runCheck]);

  const install = useCallback(async () => {
    const update = stateRef.current.update;
    if (!update) return;
    try {
      assertUpdateAllowed(recordingRef.current);
      if (downloaded.current !== update) {
        await downloadUpdate(
          update,
          (progress) => dispatch({ type: "downloading", progress }),
          recordingRef.current,
        );
        downloaded.current = update;
      }
      await installDownloaded(update);
      dispatch({ type: "ready" });
    } catch (error) {
      dispatch({ type: "error", error: String(error) });
    }
  }, []);

  const restart = useCallback(async () => {
    try {
      assertUpdateAllowed(recordingRef.current);
      await invoke("prepare_install");
      await relaunch().catch(async error => { await invoke("cancel_install"); throw error; });
    } catch (error) {
      dispatch({ type: "error", error: String(error) });
    }
  }, []);

  return { state, check: runCheck, install, restart };
}
