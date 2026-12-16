"use client";

import { platform } from "@tauri-apps/plugin-os";
import { useSyncExternalStore } from "react";

import { inTauri } from "@/effect/runtime";

/*
 * Which variant of the onboarding steps to show. The app asks the OS
 * plugin; the browser, the tests and the prerender are macOS (the Windows
 * variant opens there with `?demo=windows`).
 */

const onWindows = () => inTauri && platform() === "windows";
const never = () => () => undefined;
const notOnServer = () => false;

/** The app runs on Windows. */
export function useRunsOnWindows(): boolean {
  return useSyncExternalStore(never, onWindows, notOnServer);
}

const labelFor = (windows: boolean) =>
  windows ? "Показать в проводнике" : "Показать в Finder";

/** The button that shows a file or a folder in the system's file manager. */
export function useRevealLabel(): string {
  return labelFor(useRunsOnWindows());
}

/** The same outside of a render, e.g. in a toast of an event. */
export const revealLabelNow = () => labelFor(onWindows());
