import { describe, expect, it } from "vitest";

import { refinePercent } from "@/data/transcript-exports";

/*
 * The percent of a call's second pass (transcript-export design.md,
 * decision 11): the average over its recordings.
 */

const FIRST = { id: "first", refined: true };
const SECOND = { id: "second", refined: false };

describe("refinePercent", () => {
  it("counts a refined recording as 100", () => {
    expect(refinePercent([FIRST, SECOND], { second: 43 })).toBe(72);
  });

  it("counts a recording that waits its turn as 0", () => {
    expect(
      refinePercent([{ id: "first", refined: false }, SECOND], { second: 43 })
    ).toBe(22);
  });

  it("has no percent until a pass is heard of", () => {
    expect(refinePercent([FIRST, SECOND], {})).toBeNull();
    // Of a recording of another call.
    expect(refinePercent([SECOND], { other: 43 })).toBeNull();
    expect(refinePercent([], {})).toBeNull();
  });
});
