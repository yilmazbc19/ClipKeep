import { describe, expect, it } from "vitest";
import { extractTextEntities, fuzzyMatchScore } from "./smartTextHelpers";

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
});
