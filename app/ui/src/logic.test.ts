// SPDX-License-Identifier: Apache-2.0

import { expect, test } from "vitest";
import { isXboxOn, padNames, toFailure, xboxFailure, type Pad } from "./backend";
import { describe } from "./settings";
import { SaveQueue } from "./saving";
import { texts } from "./texts";
import { compareVersions, isUnnumbered } from "./version";

test("a build without a number is no version to compare", () => {
  expect(isUnnumbered("0.0.0")).toBe(true);
  expect(isUnnumbered("1.0.0")).toBe(false);
});

test("versions are compared as numbers", () => {
  expect(compareVersions("1.9.0", "1.10.0")).toBeLessThan(0);
  expect(compareVersions("2.0", "1.99.99")).toBeGreaterThan(0);
  expect(compareVersions("1.0", "1.0.0")).toBe(0);
});

test("the Xbox state as the service sends it", () => {
  expect(isXboxOn({ on: { hidden: true } })).toBe(true);
  expect(isXboxOn("off")).toBe(false);
  expect(isXboxOn({ failed: { reason: "busy" } })).toBe(false);
  expect(xboxFailure({ failed: { reason: "busy" } })).toBe("busy");
  expect(xboxFailure({ on: { hidden: false } })).toBeNull();
});

test("pads of the same model get numbers, as in the tray", () => {
  const pad = (number: number, model: Pad["model"]) => ({ number, model }) as Pad;
  const names = padNames([pad(1, "dualSense"), pad(3, "dualSenseEdge"), pad(4, "dualSense")]);
  expect([...names.values()]).toEqual(["DualSense 1", "DualSense Edge", "DualSense 2"]);
});

test("a running service that does not answer is shown after a while", () => {
  const view = { service: "running", state: null, error: "boom", readOnly: false } as const;
  expect(describe(view, false, texts.en).title).toBe(texts.en.status.starting);
  expect(describe(view, true, texts.en).action).toBe("log");
  expect(describe({ ...view, service: "stopped" }, false, texts.en).action).toBe("start");
});

test("failures from the program keep their code, others become 'other'", () => {
  expect(toFailure({ code: "notRunning", detail: null }).code).toBe("notRunning");
  expect(toFailure("boom")).toEqual({ code: "other", detail: "boom" });
});

test("both languages count pads", () => {
  expect(texts.en.status.pads(1)).toBe("A pad is connected");
  expect(texts.pl.status.pads(3)).toBe("Połączone pady: 3");
  expect(texts.pl.pads.idle(0)).toBe("W użyciu");
});

const settled = () => new Promise((resolve) => setTimeout(resolve, 5));

test("only the newest change is saved and shown", async () => {
  const saved: number[] = [];
  const shown: number[] = [];
  const queue = new SaveQueue<number>(
    (value) => shown.push(value),
    () => expect.unreachable(),
  );
  for (const value of [1, 2, 3, 4]) {
    queue.add("settings", async () => {
      saved.push(value);
      return value;
    });
  }
  expect(queue.busy).toBe(true);
  await settled();
  expect(saved).toEqual([1, 4]);
  expect(shown).toEqual([4]);
  expect(queue.busy).toBe(false);
});

test("after a failure the next change is still saved", async () => {
  const errors: unknown[] = [];
  const shown: number[] = [];
  const queue = new SaveQueue<number>(
    (value) => shown.push(value),
    (error) => errors.push(error),
  );
  queue.add("settings", () => Promise.reject("disk full"));
  queue.add("start", async () => 5);
  await settled();
  expect(errors).toEqual(["disk full"]);
  expect(shown).toEqual([5]);
});
