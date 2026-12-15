"use client";

import {
  RecordingIndicator,
  type RecordingLevel,
} from "@grill/ui/recording-indicator";
import type { ComponentProps } from "react";

import { useRecordingLevel } from "./api";

/*
 * The live levels come up to 10 times a second. A screen that read them
 * would redraw everything it shows each time (the overlay over the call,
 * the call window); instead it hands `LIVE_LEVEL` down and only the
 * indicator reads them.
 */

/** A level the indicator reads itself: the recording's live one. */
export const LIVE_LEVEL = "live" as const;

/** What an indicator draws as its bars: given levels, none or the live ones. */
export type ShownLevel = RecordingLevel | null | typeof LIVE_LEVEL;

/** RecordingIndicator whose `level` may be `LIVE_LEVEL`. */
export function LiveRecordingIndicator({
  level,
  ...props
}: Omit<ComponentProps<typeof RecordingIndicator>, "level"> & {
  level?: ShownLevel;
}) {
  const live = level === LIVE_LEVEL;
  const liveLevel = useRecordingLevel(live);
  return <RecordingIndicator level={live ? liveLevel : level} {...props} />;
}
