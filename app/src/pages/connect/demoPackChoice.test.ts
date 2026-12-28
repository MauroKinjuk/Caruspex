import { expect, test } from "vitest";
import { demoPackArgs, demoPackChoice } from "./demoPackChoice";

test("a seed goes only with a pack, and the demo truck gets neither", () => {
  demoPackChoice.pack = "j1850-vpw";
  demoPackChoice.seed = "abc";
  expect(demoPackArgs(false)).toEqual({ pack: "j1850-vpw", seed: "abc" });
  // Back to the built-in demo car: the seed field is hidden, the seed stays typed.
  demoPackChoice.pack = "";
  expect(demoPackArgs(false)).toEqual({});
  demoPackChoice.pack = "j1850-vpw";
  expect(demoPackArgs(true)).toEqual({});
  demoPackChoice.seed = "";
  expect(demoPackArgs(false)).toEqual({ pack: "j1850-vpw", seed: undefined });
});
