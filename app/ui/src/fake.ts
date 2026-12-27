// SPDX-License-Identifier: Apache-2.0

// Stands in for the program while the interface runs in an ordinary browser (`npm run dev`).
//
//   ?scene=pads               a state from SCENES below
//   &lang=pl                  language, otherwise the browser's
//   &mode=setup               the setup window; with &installed=1.0.0 an update, with &old the first version is found
//   &error=other              actions fail with this code; setup fails too
//   &readonly                 the window is not at the screen of the PC
//   &kept                     the installation could not remove the first version
//   &freeze                   the installation stops half way, to look at the progress

import type { Backend, ErrorCode, Language, Pad, SetupStep, Start, State, View } from "./backend";

const VERSION = "1.0.0";

const pad = (change: Partial<Pad>): Pad => ({
  number: 1,
  model: "dualSense",
  connection: "bluetooth",
  online: true,
  battery: 45,
  charge: "discharging",
  idleSeconds: 200,
  canTurnOff: true,
  xbox: "off",
  ...change,
});

/** What the setup leaves behind. */
const ready: State["xboxDriver"] = { state: "installed", version: "1.21.442", outdated: false };

const state = (change: Partial<State> = {}): State => ({
  pads: [],
  settings: { idleMinutes: 15, notices: true, xboxMode: false },
  startWithWindows: true,
  xboxDriver: ready,
  ...change,
});

const twoPads = [
  pad({ number: 1 }),
  pad({
    number: 2,
    model: "dualSenseEdge",
    connection: "usb",
    battery: 85,
    charge: "charging",
    idleSeconds: 0,
    canTurnOff: false,
  }),
];

const running = (state: State): View => ({ service: "running", state, error: null, readOnly: false });
const without = (service: View["service"], error: string | null = null): View => ({
  service,
  state: null,
  error,
  readOnly: false,
});
const xboxOn = { idleMinutes: 30, notices: true, xboxMode: true };

const SCENES: Record<string, View> = {
  pads: running(state({ pads: twoPads })),
  one: running(state({ pads: [pad({ battery: 75, idleSeconds: 30 })] })),
  twins: running(state({ pads: [pad({ number: 1 }), pad({ number: 2, battery: 85, idleSeconds: 0 })] })),
  none: running(state()),
  low: running(state({ pads: [pad({ battery: 5, idleSeconds: 610 })] })),
  full: running(state({ pads: [pad({ connection: "usb", battery: 100, charge: "full", canTurnOff: false })] })),
  unknown: running(state({ pads: [pad({ battery: null, idleSeconds: 0 })] })),
  off: running(state({ pads: [pad({ online: false, battery: null, canTurnOff: false })] })),
  xbox: running(
    state({
      pads: [pad({ xbox: { on: { hidden: true } } }), { ...twoPads[1]!, xbox: { on: { hidden: false } } }],
      settings: xboxOn,
    }),
  ),
  xboxstarting: running(
    state({ pads: [pad({ xbox: "starting" })], settings: xboxOn }),
  ),
  nodriver: running(state({ pads: [pad({ battery: 65 })], settings: xboxOn, xboxDriver: { state: "missing" } })),
  olddriver: running(
    state({ pads: [pad({ battery: 65 })], xboxDriver: { state: "installed", version: "1.17.333", outdated: true } }),
  ),
  brokendriver: running(
    state({
      pads: [pad({ battery: 65 })],
      settings: xboxOn,
      xboxDriver: {
        state: "broken",
        reason: "it cannot be opened: Access is denied. (os error 5)",
      },
    }),
  ),
  failed: running(
    state({
      pads: [pad({ xbox: { failed: { reason: "Windows did not get the Xbox controller ready: The I/O operation has been aborted" } } })],
      settings: xboxOn,
    }),
  ),
  stopped: without("stopped"),
  starting: without("starting"),
  stopping: without("stopping"),
  notinstalled: without("not_installed"),
  silent: without("running", "the service answered: expected value at line 1 column 1"),
};

const STEPS: SetupStep[] = [
  "preparing",
  "closing_old_version",
  "copying_files",
  "registering",
  "starting_service",
  "installing_driver",
  "starting_tray",
];

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export function createFake(parameters: URLSearchParams): Backend {
  const asked = parameters.get("lang");
  const language: Language = asked === "pl" || asked === "en" ? asked : navigator.language.startsWith("pl") ? "pl" : "en";
  const error = parameters.get("error") as ErrorCode | null;
  const scene = SCENES[parameters.get("scene") ?? "pads"] ?? SCENES.pads!;
  let view: View = { ...structuredClone(scene), readOnly: parameters.has("readonly") };

  const fail = async () => {
    await wait(300);
    if (error) throw { code: error, detail: "made up by the fake" };
  };
  const current = () => {
    if (!view.state) throw { code: "notRunning", detail: null };
    return view.state;
  };

  return {
    start: async (): Promise<Start> => ({
      mode: parameters.get("mode") === "setup" ? "setup" : "settings",
      language,
      version: VERSION,
      installed: parameters.get("installed"),
      installNow: false,
      removeOld: false,
    }),
    ready: async () => {},
    view: async () => structuredClone(view),
    saveSettings: async (settings) => {
      await fail();
      const next = { ...current(), settings };
      view = { ...view, state: next };
      return structuredClone(next);
    },
    setStartWithWindows: async (on) => {
      await fail();
      const next = { ...current(), startWithWindows: on };
      view = { ...view, state: next };
      return structuredClone(next);
    },
    turnOff: async (number) => {
      await fail();
      const pads = current().pads.map((p) =>
        p.canTurnOff && (number === null || p.number === number)
          ? { ...p, online: false, battery: null, canTurnOff: false, idleSeconds: 0 }
          : p,
      );
      view = { ...view, state: { ...current(), pads } };
    },
    startService: async () => {
      await fail();
      view = without("starting");
      setTimeout(() => (view = structuredClone(SCENES.pads!)), 1500);
    },
    openLogs: fail,
    openLicences: fail,
    openLink: fail,
    uninstall: fail,
    installDriver: async () => {
      await fail();
      view = { ...view, state: { ...current(), xboxDriver: ready } };
      return true;
    },
    close: async () => {},
    oldVersion: async () =>
      parameters.has("old") ? { path: "C:\\PadTray\\PadTray.exe", running: true } : null,
    install: async (progress) => {
      for (const step of STEPS) {
        progress(step);
        await wait(500);
        if (parameters.has("freeze") && step === "copying_files") await new Promise(() => {});
      }
      if (error) {
        progress("rolling_back");
        await wait(500);
        throw { code: error, detail: "made up by the fake" };
      }
      const driver = parameters.get("driver");
      return {
        allowed: true,
        oldKept: parameters.has("kept"),
        driver:
          driver === "failed" ? { failed: "the installer ended with error 1603" } : driver === "restart" ? "needsRestart" : driver === "inuse" ? "oldInUse" : "ready",
      };
    },
  };
}
