import { expect, it } from "vitest";
import { badgeLabels } from "./separation";

it("orders badges twin, same name, separation and merges the two separation kinds", () => {
  expect(badgeLabels(["one_to_many", "group", "same_name", "twin"])).toEqual(["쌍둥이", "동명이인", "분리 규칙"]);
  expect(badgeLabels(["group", "same_name"])[0]).toBe("동명이인");
  expect(badgeLabels([])).toEqual([]);
});
