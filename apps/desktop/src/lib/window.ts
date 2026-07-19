import { getCurrentWindow } from "@tauri-apps/api/window";

/**
 * Toggle the window between maximized and its previous size — the standard
 * macOS double-click-the-titlebar zoom, wired to the app's custom overlay
 * titlebar drag strips (a custom drag region doesn't get the native zoom).
 */
export function toggleMaximize(): void {
  void getCurrentWindow().toggleMaximize();
}
