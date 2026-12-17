import { describe, expect, it } from "vitest";
import {
  evaluateSimpleMath,
  extractTextEntities,
  flattenFolderTree,
  fuzzyMatchScore,
  getFolderDescendantIds,
  getFolderPath,
  parseTableCellsForTabFill,
} from "./smartTextHelpers";

describe("smartTextHelpers", () => {
  it("extracts IBAN, URL, email, and phone entities from mixed clipboard text", () => {
    const sample =
      "Fatura linki: https://ornek.com/fatura?id=42 Mail: destek@ornek.com Tel: 0532 123 45 67 IBAN: TR12 0006 1005 1978 6457 8413 26";
    const found = extractTextEntities(sample);
    expect(found.map((e) => e.kind)).toEqual(["iban", "url", "email", "phone"]);
    expect(found[0].value).toContain("TR12");
    expect(found[1].value).toBe("https://ornek.com/fatura?id=42");
  });

  it("matches exact substrings, subsequences, and minor typos", () => {
    expect(fuzzyMatchScore("fatura", "Elektrik Fatura Ödeme")).toBeGreaterThan(100);
    expect(fuzzyMatchScore("fatrua", "Elektrik Fatura Ödeme")).toBeGreaterThan(0);
    expect(fuzzyMatchScore("guthub", "GitHub 2FA")).toBeGreaterThan(0);
    expect(fuzzyMatchScore("ghub", "GitHub")).toBeGreaterThan(0);
    expect(fuzzyMatchScore("zzzzzz", "Elektrik Fatura")).toBe(0);
  });

  it("safely evaluates simple arithmetic expressions and rejects non-math", () => {
    expect(evaluateSimpleMath("1450*1.20")).toBe("1740");
    expect(evaluateSimpleMath("(250 + 50) / 4")).toBe("75");
    expect(evaluateSimpleMath("12,5 * 2")).toBe("25");
    expect(evaluateSimpleMath("12345")).toBeNull();
    expect(evaluateSimpleMath("10/0")).toBeNull();
    expect(evaluateSimpleMath("alert(1)")).toBeNull();
  });

  it("parses TSV and Markdown tables into flat cell values for Tab Fill", () => {
    expect(parseTableCellsForTabFill("Ad\tSoyad\nAli\tVeli")).toEqual([
      "Ad",
      "Soyad",
      "Ali",
      "Veli",
    ]);
    expect(parseTableCellsForTabFill("| Ad | Kod |\n| --- | --- |\n| X | 123 |")).toEqual([
      "Ad",
      "Kod",
      "X",
      "123",
    ]);
  });

  it("resolves nested folder tree paths, descendants, and DFS flatten order", () => {
    const tree = [
      { id: "work", parentId: null, name: "İş" },
      { id: "cust", parentId: "work", name: "Müşteriler" },
      { id: "vip", parentId: "cust", name: "VIP" },
      { id: "pers", parentId: null, name: "Kişisel" },
    ];
    expect(getFolderPath(tree, "vip").map((f) => f.id)).toEqual(["work", "cust", "vip"]);
    expect([...getFolderDescendantIds(tree, "work")]).toEqual(["work", "cust", "vip"]);
    expect(flattenFolderTree(tree).map((x) => `${x.depth}:${x.folder.id}`)).toEqual([
      "0:work",
      "1:cust",
      "2:vip",
      "0:pers",
    ]);
  });
});
