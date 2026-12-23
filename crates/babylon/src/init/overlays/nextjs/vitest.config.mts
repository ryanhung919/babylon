import react from "@vitejs/plugin-react";
import { configDefaults, defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  // The `paths` of tsconfig.json, such as `@/`.
  resolve: { tsconfigPaths: true },
  test: {
    environment: "jsdom",
    setupFiles: ["vitest.setup.ts"],
    // The checkouts of other branches, which Git ignores too.
    exclude: [...configDefaults.exclude, ".claude/worktrees/**"],
  },
});
