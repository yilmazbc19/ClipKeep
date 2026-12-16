import { beforeEach, describe, expect, it } from "vitest";
import {
  dismissContextNoteSuggestion,
  isContextNoteSuggestionDismissed,
  pickInitialCategoryId,
  pickInitialNoteIndex,
  recordCategoryUse,
  recordContextNoteUse,
  recordNoteUse,
  setActiveCategoryMemoryProfile,
  sortNotesByContextAndPin,
} from "./popupCategoryMemory";

describe("popupCategoryMemory", () => {
  beforeEach(() => {
    globalThis.localStorage?.clear();
    setActiveCategoryMemoryProfile("default");
  });

  it("remembers the most recently used category while fresh", () => {
    const cats = [{ id: "work" }, { id: "personal" }, { id: "code" }];
    const t0 = 1_700_000_000_000;
    recordCategoryUse("code", 1.0, t0);
    expect(pickInitialCategoryId(cats, t0 + 60_000)).toBe("code");
  });

  it("gravitate toward the highest frecency category after the freshness window expires", () => {
    const cats = [{ id: "work" }, { id: "personal" }, { id: "code" }];
    const t0 = 1_700_000_000_000;
    // Use "work" heavily
    recordCategoryUse("work", 1.0, t0);
    recordCategoryUse("work", 1.0, t0 + 1_000);
    recordCategoryUse("work", 1.0, t0 + 2_000);
    // Briefly switch to "personal"
    recordCategoryUse("personal", 0.25, t0 + 3_000);

    // Within 4h -> remembers "personal"
    expect(pickInitialCategoryId(cats, t0 + 60_000)).toBe("personal");
    // After 5h -> picks highest frecency ("work")
    expect(pickInitialCategoryId(cats, t0 + 5 * 60 * 60 * 1000)).toBe("work");
  });

  it("falls back to first note category when no memory exists or last was deleted", () => {
    const cats = [{ id: "work" }, { id: "code" }];
    expect(pickInitialCategoryId(cats)).toBe("work");

    recordCategoryUse("deleted-cat", 1.0, 1_700_000_000_000);
    expect(pickInitialCategoryId(cats, 1_700_000_001_000)).toBe("work");

    // Never defaults to "pano" on open when note categories exist
    recordCategoryUse("pano", 1.0, 1_700_000_002_000);
    expect(pickInitialCategoryId(cats, 1_700_000_003_000)).toBe("work");
  });

  it("isolates category memory per profile", () => {
    const cats = [{ id: "work" }, { id: "personal" }];
    const t0 = 1_700_000_000_000;
    setActiveCategoryMemoryProfile("profile-a");
    recordCategoryUse("work", 1.0, t0);
    setActiveCategoryMemoryProfile("profile-b");
    recordCategoryUse("personal", 1.0, t0 + 1_000);

    expect(pickInitialCategoryId(cats, t0 + 2_000)).toBe("personal");
    setActiveCategoryMemoryProfile("profile-a");
    expect(pickInitialCategoryId(cats, t0 + 2_000)).toBe("work");
  });

  it("remembers the last pasted note index per category and falls back to 0 when missing", () => {
    const notes = [{ id: "n1" }, { id: "n2" }, { id: "n3" }];
    expect(pickInitialNoteIndex("work", notes)).toBe(0);

    recordNoteUse("work", "n3");
    expect(pickInitialNoteIndex("work", notes)).toBe(2);

    // Falls back to 0 if that note was deleted or filtered out
    expect(pickInitialNoteIndex("work", [{ id: "n1" }, { id: "n2" }])).toBe(0);

    // Never applies to "pano"
    recordNoteUse("pano", "n2");
    expect(pickInitialNoteIndex("pano", notes)).toBe(0);
  });

  it("tracks repeated context+note usage and respects suggestion dismissals", () => {
    expect(recordContextNoteUse("github.com", "n1")).toBe(1);
    expect(recordContextNoteUse("github.com", "n1")).toBe(2);
    expect(isContextNoteSuggestionDismissed("github.com", "n1")).toBe(false);

    dismissContextNoteSuggestion("github.com", "n1");
    expect(isContextNoteSuggestionDismissed("github.com", "n1")).toBe(true);
  });

  it("sorts notes by context match first, then pinned, preserving relative order", () => {
    const notes = [
      { id: "n1", isPinned: false, ctx: false },
      { id: "n2", isPinned: true, ctx: false },
      { id: "n3", isPinned: false, ctx: true },
      { id: "n4", isPinned: true, ctx: true },
    ];
    const sorted = sortNotesByContextAndPin(notes, (n) => n.ctx);
    expect(sorted.map((n) => n.id)).toEqual(["n4", "n3", "n2", "n1"]);
  });
});
