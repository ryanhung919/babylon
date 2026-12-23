import { expect, test } from "vitest";

import { greeting } from "../src/greeting.ts";

test("the greeting names the project", () => {
  expect(greeting()).toContain("PROJECT_NAME");
});
