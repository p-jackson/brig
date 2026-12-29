import { expect, test } from "@playwright/test";
import { Linter } from "eslint";
import tseslint from "typescript-eslint";

import { noComments } from "../eslint/no-comments.ts";

function complaints(code: string): number[] {
  const messages = new Linter().verify(code, {
    languageOptions: { parser: tseslint.parser },
    linterOptions: { noInlineConfig: true },
    plugins: { brig: { rules: { "no-comments": noComments } } },
    rules: { "brig/no-comments": "error" },
  });
  return messages.filter(({ severity }) => severity === 2).map(({ line }) => line);
}

test("a comment of any kind is refused", () => {
  for (const comment of [
    "// why",
    "/* why */",
    "/** why */",
    "// @ts-ignore",
    "// @ts-expect-errors",
    "// eslint-disable-next-line",
    "/* eslint-disable */",
    "/* eslint brig/no-comments: off */",
  ]) {
    expect(complaints(`let a = 1;\n${comment}\nlet b = 2;`), comment).toEqual([2]);
  }
});

test("@ts-expect-error and text that only looks like a comment are allowed", () => {
  expect(complaints("// @ts-expect-error the types are wrong\nlet a = 1;")).toEqual([]);
  expect(complaints('let a = "// not a comment";')).toEqual([]);
});
