import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { dictionaries, resolveLocale } from "@/lib/i18n";

function flattenDict(
  obj: Record<string, unknown>,
  prefix = "",
): Map<string, string> {
  const result = new Map<string, string>();
  for (const [key, value] of Object.entries(obj)) {
    const path = prefix ? `${prefix}.${key}` : key;
    if (value !== null && typeof value === "object" && !Array.isArray(value)) {
      for (const [nestedPath, nestedVal] of flattenDict(
        value as Record<string, unknown>,
        path,
      )) {
        result.set(nestedPath, nestedVal);
      }
    } else {
      assert.equal(
        typeof value,
        "string",
        `Expected string leaf at "${path}", got ${typeof value}`,
      );
      result.set(path, value as string);
    }
  }
  return result;
}

describe("i18n dictionary parity", () => {
  const zhEntries = flattenDict(dictionaries.zh as unknown as Record<string, unknown>);
  const enEntries = flattenDict(dictionaries.en as unknown as Record<string, unknown>);

  it("keeps 100% key parity between zh and en with zero missing or extra keys", () => {
    assert.ok(zhEntries.size > 0, "zh dictionary should not be empty");

    const missingInEn = [...zhEntries.keys()].filter((k) => !enEntries.has(k));
    const extraInEn = [...enEntries.keys()].filter((k) => !zhEntries.has(k));

    assert.deepEqual(missingInEn, [], `Keys present in zh but missing in en: ${missingInEn.join(", ")}`);
    assert.deepEqual(extraInEn, [], `Extra keys present in en but missing in zh: ${extraInEn.join(", ")}`);
    assert.equal(zhEntries.size, enEntries.size);
  });

  it("contains zero empty or whitespace-only translation strings", () => {
    const emptyZh = [...zhEntries.entries()]
      .filter(([, v]) => v.trim().length === 0)
      .map(([k]) => k);
    const emptyEn = [...enEntries.entries()]
      .filter(([, v]) => v.trim().length === 0)
      .map(([k]) => k);

    assert.deepEqual(emptyZh, [], `Empty zh values: ${emptyZh.join(", ")}`);
    assert.deepEqual(emptyEn, [], `Empty en values: ${emptyEn.join(", ")}`);
  });

  it("excludes retired internal jargon from user-facing dictionaries", () => {
    const allZh = [...zhEntries.values()].join("\n");
    const allEn = [...enEntries.values()].join("\n");

    assert.equal(allZh.includes("折中方案"), false);
    assert.equal(allEn.includes("4-layer model"), false);
    assert.equal(allEn.includes("Unreferenced (Orphan)"), false);
    assert.equal(allEn.includes("Confirm & Atomic Write"), false);
  });
});

describe("resolveLocale", () => {
  it("resolves explicit modes and system locale prefixes", () => {
    assert.equal(resolveLocale("zh_cn", "en-US"), "zh");
    assert.equal(resolveLocale("en", "zh-CN"), "en");
    assert.equal(resolveLocale("system", "zh-CN"), "zh");
    assert.equal(resolveLocale("system", "ZH-Hant-TW"), "zh");
    assert.equal(resolveLocale("system", "en-US"), "en");
    assert.equal(resolveLocale("system", "ja-JP"), "en");
  });
});
