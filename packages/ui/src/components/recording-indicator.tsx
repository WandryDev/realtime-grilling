import { cva, type VariantProps } from "class-variance-authority"
import { PauseIcon, TriangleAlertIcon } from "lucide-react"
import { cn } from "cn"

import { Spinner } from "./spinner"

/*
 * Paper "04 Метки и пилюли", "Запись и прослушивание".
 *
 * RecordingIndicator: a 32px white chip (it sits on the surface fill) with an
 * 8px red dot and the call time in JetBrains Mono. Paused swaps the dot for a
 * pause mark and grays everything out. A `label` ("идёт запись") adds a soft
 * red halo around the dot, used right after the recording starts. The
 * `inline` variant drops the chip, as in call history rows.
 *
 * While recording, `level` adds two 3×12 bars after the dot: the live input
 * of "Я" and of "Остальные", filling from the bottom. `warning` (a channel
 * without access or reconnecting) adds an orange triangle; its text joins
 * the accessible name and the tooltip.
 *
 * The root is a `timer` (implicitly aria-live="off") so screen readers don't
 * announce every second, nor the levels.
 */
const recordingIndicatorVariants = cva(
  "inline-flex w-fit shrink-0 items-center gap-2 whitespace-nowrap text-foreground data-paused:text-muted-foreground",
  {
    variants: {
      variant: {
        chip: "h-8 rounded-full bg-background px-3",
        inline: "",
      },
    },
    defaultVariants: {
      variant: "chip",
    },
  }
)

/** Live input of both channels, 0–1. */
type RecordingLevel = {
  me: number
  others: number
}

type RecordingIndicatorProps = React.ComponentProps<"span"> &
  VariantProps<typeof recordingIndicatorVariants> & {
    /** Elapsed call time, already formatted: "24:18". */
    time: string
    paused?: boolean
    /** Text before the time. Paused defaults to "пауза". */
    label?: React.ReactNode
    /** Live levels of "Я" and "Остальные"; none draws no bars. */
    level?: RecordingLevel | null
    /** A channel that doesn't capture: "Нет доступа к звуку собеседников". */
    warning?: string | null
  }

/** Bar height in px: 12 at full level, a 2px stub at silence. */
const LEVEL_BAR_PX = 12
const LEVEL_MIN_PX = 2

/**
 * The drawn height of a level bar in px. Two levels with the same heights
 * draw the same bars: a live feed can skip the change.
 */
function levelBarHeight(value: number): number {
  const clamped = Math.min(1, Math.max(0, value))
  return Math.max(LEVEL_MIN_PX, Math.round(clamped * LEVEL_BAR_PX))
}

/*
 * The fill is the whole bar, moved down by what is not lit, and the track
 * clips it. A level comes ~10 times a second: moving the fill is done by
 * the compositor, where animating its height would lay out and repaint the
 * window every frame (the overlay is a transparent window over the call).
 */
function LevelBar({ channel, value }: { channel: string; value: number }) {
  const unlit = LEVEL_BAR_PX - levelBarHeight(value)
  return (
    <span
      data-slot="recording-indicator-level-bar"
      data-channel={channel}
      className="flex h-3 w-[3px] overflow-hidden rounded-full bg-border-strong"
    >
      <span
        className="h-full w-full shrink-0 rounded-full bg-current transition-transform duration-100 ease-out motion-reduce:transition-none"
        style={{ transform: `translateY(${unlit}px)` }}
      />
    </span>
  )
}

function RecordingIndicator({
  className,
  variant = "chip",
  time,
  paused = false,
  label,
  level,
  warning,
  "aria-label": ariaLabel,
  ...props
}: RecordingIndicatorProps) {
  const text = label ?? (paused ? "пауза" : null)
  const name =
    ariaLabel ?? (paused ? `Запись на паузе, ${time}` : `Идёт запись, ${time}`)

  // A span, so the indicator can sit inside row buttons (CallRow).
  return (
    <span
      data-slot="recording-indicator"
      data-paused={paused ? "" : undefined}
      role="timer"
      aria-label={warning ? `${name}. ${warning}` : name}
      className={cn(recordingIndicatorVariants({ variant }), className)}
      {...props}
    >
      {paused ? (
        <PauseIcon
          aria-hidden
          data-slot="recording-indicator-pause"
          className="size-2.5 shrink-0 fill-current stroke-none"
        />
      ) : (
        <span
          aria-hidden
          data-slot="recording-indicator-dot"
          className={cn(
            "size-2 shrink-0 rounded-full bg-recording",
            label && "ring-4 ring-recording/18"
          )}
        />
      )}
      {level && !paused ? (
        <span
          aria-hidden
          data-slot="recording-indicator-level"
          className="flex items-end gap-px"
        >
          <LevelBar channel="me" value={level.me} />
          <LevelBar channel="others" value={level.others} />
        </span>
      ) : null}
      {warning ? (
        <TriangleAlertIcon
          aria-hidden
          data-slot="recording-indicator-warning"
          className="size-3.5 shrink-0 text-accent-ink"
        >
          <title>{warning}</title>
        </TriangleAlertIcon>
      ) : null}
      {text ? (
        <span data-slot="recording-indicator-label" className="text-sm">
          {text}
        </span>
      ) : null}
      <span
        data-slot="recording-indicator-time"
        className="font-mono text-xs tabular-nums"
      >
        {time}
      </span>
    </span>
  )
}

/*
 * Agent status next to the transcript: three fading orange dots for
 * "слушаю", a spinner for "думаю над вопросами". Muted 13px text.
 * `tone` recolors the dots when the agent can't work as usual (Paper
 * "Звонок", 05 and 07): `muted` gray for "тишина" or "вопросы на паузе",
 * `destructive` red for "слышу только вас".
 */
const AGENT_STATUS_DOT_TONES = {
  accent: "*:bg-accent",
  muted: "*:bg-subtle",
  destructive: "*:bg-contradiction",
} as const

type AgentStatusTone = keyof typeof AGENT_STATUS_DOT_TONES

const AGENT_STATUS_LABELS = {
  listening: "слушаю",
  thinking: "думаю над вопросами",
} as const

type AgentState = keyof typeof AGENT_STATUS_LABELS

function AgentStatus({
  className,
  state,
  tone = "accent",
  children,
  ...props
}: React.ComponentProps<"div"> & {
  state: AgentState
  /** Dot color of the listening state. */
  tone?: AgentStatusTone
}) {
  return (
    <div
      data-slot="agent-status"
      data-state={state}
      data-tone={tone}
      role="status"
      className={cn(
        "inline-flex w-fit shrink-0 items-center gap-2 text-sm whitespace-nowrap text-muted-foreground",
        className
      )}
      {...props}
    >
      {state === "listening" ? (
        <span
          aria-hidden
          data-slot="agent-status-dots"
          className={cn(
            "flex gap-[3px] *:size-1 *:rounded-full",
            AGENT_STATUS_DOT_TONES[tone]
          )}
        >
          <span />
          <span className="opacity-50" />
          <span className="opacity-25" />
        </span>
      ) : (
        <Spinner
          aria-hidden
          aria-label={undefined}
          role={undefined}
          className="text-foreground"
        />
      )}
      <span>{children ?? AGENT_STATUS_LABELS[state]}</span>
    </div>
  )
}

export {
  AgentStatus,
  levelBarHeight,
  RecordingIndicator,
  recordingIndicatorVariants,
}
export type {
  AgentState,
  AgentStatusTone,
  RecordingIndicatorProps,
  RecordingLevel,
}
