"use client";

// «Все вопросы»: every question the agent suggested in the call, in the
// order it made them, with where each ended up. A row opens the question's
// lineage beside the timeline, so nobody has to look for it in the chat.

import { PinIcon } from "lucide-react";
import { useCallback, useMemo } from "react";
import { Panel } from "@/components/shell";
import {
  clock,
  GAP_NAMES,
  LENS_NAMES,
  plural,
  QUESTION_STATUS_NAMES,
} from "@/lib/format";
import { type Question, type Selection, startOf, type Timeline } from "./model";

const QUESTIONS = ["вопрос", "вопроса", "вопросов"] as const;

const STATUS_TONES: Record<string, string> = {
  answered: "bg-confirmed-soft text-confirmed",
  asked: "bg-surface text-foreground",
  hidden: "bg-surface text-muted-foreground",
  open: "bg-accent-soft text-accent-ink",
};

const GAP_TONES: Record<string, string> = {
  assumption: "text-assumption",
  contradiction: "text-contradiction",
};

/** The statuses in the order the summary counts them. */
const STATUS_ORDER = ["asked", "answered", "hidden", "open"];

/** `задано 3 · отвечено 2 · скрыто 1`: how many ended where. */
const breakdown = (questions: readonly Question[]): string => {
  const counts = new Map<string, number>();
  for (const question of questions) {
    counts.set(question.status, (counts.get(question.status) ?? 0) + 1);
  }
  return STATUS_ORDER.filter((status) => counts.has(status))
    .map((status) => `${QUESTION_STATUS_NAMES[status]} ${counts.get(status)}`)
    .join(" · ");
};

const Row = ({
  active,
  at,
  onSelect,
  question,
  topic,
}: {
  active: boolean;
  at: number;
  onSelect: (selection: Selection) => void;
  question: Question;
  topic: string | undefined;
}) => {
  const open = useCallback(
    () => onSelect({ id: question.id, kind: "question" }),
    [onSelect, question.id]
  );
  const hidden = question.status === "hidden";
  const lens = question.cardField
    ? (LENS_NAMES[question.cardField] ?? question.cardField)
    : null;
  return (
    <li>
      <button
        aria-pressed={active}
        className={`flex w-full gap-4 rounded-[12px] px-3 py-2.5 text-left transition-colors ${
          active ? "bg-surface" : "hover:bg-surface"
        }`}
        data-testid="question-row"
        onClick={open}
        type="button"
      >
        <span className="text-muted-foreground w-12 shrink-0 pt-px text-[13px] tabular-nums">
          {clock(at)}
        </span>
        <span className="flex min-w-0 flex-1 flex-col gap-1">
          <span
            className={`text-[14px] leading-5 ${hidden ? "text-muted-foreground" : ""}`}
          >
            {question.text}
          </span>
          <span className="text-muted-foreground flex flex-wrap items-center gap-x-2 gap-y-1 text-[12px]">
            <span className={GAP_TONES[question.gapType] ?? ""}>
              {GAP_NAMES[question.gapType] ?? question.gapType}
            </span>
            {lens ? <span>· {lens}</span> : null}
            {topic ? <span className="truncate">· {topic}</span> : null}
            {question.shownAt === null ? <span>· не показан</span> : null}
          </span>
        </span>
        <span className="flex shrink-0 items-start gap-1.5">
          {question.pinned ? (
            <PinIcon
              aria-label="закреплён"
              className="text-muted-foreground mt-1 size-3.5"
            />
          ) : null}
          <span
            className={`rounded-full px-2.5 py-0.5 text-[12px] whitespace-nowrap ${
              STATUS_TONES[question.status] ?? "bg-surface"
            }`}
          >
            {QUESTION_STATUS_NAMES[question.status] ?? question.status}
          </span>
        </span>
      </button>
    </li>
  );
};

export const QuestionsPanel = ({
  onSelect,
  selected,
  timeline,
}: {
  onSelect: (selection: Selection) => void;
  selected: Selection | null;
  timeline: Timeline;
}) => {
  const start = startOf(timeline);
  const topics = useMemo(
    () => new Map(timeline.topics.map((topic) => [topic.id, topic.title])),
    [timeline.topics]
  );
  const questions = useMemo(
    () =>
      [...timeline.questions].sort(
        (a, b) => a.createdAt - b.createdAt || a.id.localeCompare(b.id)
      ),
    [timeline.questions]
  );
  return (
    <Panel
      aside={
        questions.length > 0
          ? `${plural(questions.length, QUESTIONS)} · ${breakdown(questions)}`
          : null
      }
      title="Все вопросы"
    >
      {questions.length === 0 ? (
        <p className="text-muted-foreground text-sm">
          Агент пока не предложил ни одного вопроса.
        </p>
      ) : (
        <ol
          className="-mx-3 flex max-h-[420px] flex-col overflow-y-auto overscroll-contain"
          data-testid="questions"
        >
          {questions.map((question) => (
            <Row
              active={
                selected?.kind === "question" && selected.id === question.id
              }
              at={question.createdAt - start}
              key={question.id}
              onSelect={onSelect}
              question={question}
              topic={
                question.topicId ? topics.get(question.topicId) : undefined
              }
            />
          ))}
        </ol>
      )}
    </Panel>
  );
};
