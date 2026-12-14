/**
 * The only place the Studio talks to Tauri.
 *
 * Kept separate from `connection.ts` so the translation logic can be tested
 * without a Tauri runtime.
 */
import { invoke } from '@tauri-apps/api/core';
import type { RenderSettings, SceneCorrection } from './wallpaper';

/** Asks the Rust side for the current engine view. */
export async function fetchEngineStatus(): Promise<unknown> {
  return invoke<unknown>('engine_status');
}

/** Asks the Rust side for live audio telemetry. */
export async function fetchAudioTelemetry(): Promise<unknown> {
  return invoke<unknown>('audio_telemetry');
}

/** Asks the Rust side for the desktop wallpaper Windows is showing. */
export async function fetchWallpapers(): Promise<unknown> {
  return invoke<unknown>('wallpapers');
}

/** Asks the Rust side for the current wallpaper analysis and cache status. */
export async function fetchWallpaperAnalysis(): Promise<unknown> {
  return invoke<unknown>('wallpaper_analysis');
}

/** Asks the engine to load and analyse a discovered wallpaper. */
export async function selectWallpaper(
  source: string,
  monitorId: string | null,
): Promise<unknown> {
  return invoke<unknown>('select_wallpaper', { source, monitorId });
}

/** Asks the engine to re-analyse the loaded wallpaper, ignoring the cache. */
export async function analyzeWallpaper(): Promise<unknown> {
  return invoke<unknown>('analyze_wallpaper');
}

/** Asks the Rust side for renderer state, adapter, and frame timings. */
export async function fetchRenderTelemetry(): Promise<unknown> {
  return invoke<unknown>('render_telemetry');
}

/** Asks the engine for the model registry, disk state and active providers. */
export async function fetchModelStatus(): Promise<unknown> {
  return invoke<unknown>('model_status');
}

/** Sends render settings to the engine. */
export async function saveRenderSettings(settings: RenderSettings): Promise<unknown> {
  return invoke<unknown>('set_render_settings', { settings });
}

/** Replaces the stored, non-destructive corrections for the selected wallpaper. */
export async function setSceneCorrections(
  sourceSha256: string,
  objects: SceneCorrection[],
): Promise<unknown> {
  return invoke<unknown>('set_scene_corrections', { sourceSha256, objects });
}

/** Asks the engine for one preview frame rendered by its GPU renderer. */
export async function fetchPreviewFrame(quality?: number): Promise<unknown> {
  return invoke<unknown>('preview_frame', { quality });
}

/** Asks the engine for one visualizer frame rendered from the live audio features. */
export async function fetchVisualizerFrame(
  settings: Record<string, unknown>,
  width: number,
  height: number,
): Promise<unknown> {
  return invoke<unknown>('visualizer_frame', { settings, width, height });
}

/** Asks the engine to start hosting the wallpaper behind the desktop icons. */
export async function startDesktopHost(): Promise<unknown> {
  return invoke<unknown>('start_desktop_host');
}

/** Asks the engine to stop desktop hosting. */
export async function stopDesktopHost(): Promise<unknown> {
  return invoke<unknown>('stop_desktop_host');
}

/** Asks the Rust side for the desktop host status. */
export async function fetchDesktopHostStatus(): Promise<unknown> {
  return invoke<unknown>('desktop_host_status');
}

/** Asks the Rust side for the dock status, position and settings. */
export async function fetchDockStatus(): Promise<unknown> {
  return invoke<unknown>('dock_status');
}

/** Asks the engine to show the native dock. */
export async function startDock(): Promise<unknown> {
  return invoke<unknown>('start_dock');
}

/** Asks the engine to hide the native dock. */
export async function stopDock(): Promise<unknown> {
  return invoke<unknown>('stop_dock');
}

/** Sends the complete dock settings object to the engine and persists it. */
export async function saveDockSettings(settings: Record<string, unknown>): Promise<unknown> {
  return invoke<unknown>('set_dock_settings', { settings });
}

/** Asks the Rust side for the endpoint it is using (diagnostics only). */
export async function fetchEndpoint(): Promise<string> {
  return invoke<string>('engine_endpoint');
}

/**
 * Releases this client's engine connection without affecting the engine.
 *
 * Called when the Studio window unloads.
 */
export async function disconnectFromEngine(): Promise<void> {
  await invoke<void>('engine_disconnect');
}
