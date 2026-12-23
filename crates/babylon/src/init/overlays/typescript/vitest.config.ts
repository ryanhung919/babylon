import { configDefaults, defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    // Git ignores these too: build results and the checkouts of other branches.
    exclude: [...configDefaults.exclude, "dist/**", ".claude/worktrees/**"],
  },
});
