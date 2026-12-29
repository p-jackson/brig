import { defineConfig, globalIgnores } from "eslint/config";
import tseslint from "typescript-eslint";

import { noComments } from "./eslint/no-comments.ts";

export default defineConfig(
  globalIgnores(["test-results/", "playwright-report/"]),
  tseslint.configs.strictTypeChecked,
  {
    files: ["**/*.ts"],
    languageOptions: { parserOptions: { projectService: true, tsconfigRootDir: import.meta.dirname } },
    linterOptions: { noInlineConfig: true },
    plugins: { brig: { rules: { "no-comments": noComments } } },
    rules: { "brig/no-comments": "error" },
  },
);
