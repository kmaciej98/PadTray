// SPDX-License-Identifier: Apache-2.0

// What the interface needs from the program. `tauri.ts` implements it for real, `fake.ts` for the browser.
// The types mirror `app/src/view.rs` and `crates/host/src/protocol.rs`.

export type Language = "en" | "pl";

export interface Start {
  mode: "setup" | "settings";
  language: Language;
  /** Version of this program. */
  version: string;
  /** Version that is installed on this PC, if any. */
  installed: string | null;
  /** Setup was already started with administrator rights: begin without asking again. */
  installNow: boolean;
  /** With `installNow`: the user agreed to remove the first version of PadTray. */
  removeOld: boolean;
}

export interface Installed {
  /** False if the user refused administrator rights. */
  allowed: boolean;
  /** The user agreed to remove the first version, but the rights came from another account, which cannot reach it. */
  oldKept: boolean;
  /** How the driver for the Xbox mode went, null if nothing was installed. */
  driver: DriverSetup | null;
}

export type DriverSetup = "ready" | "needsRestart" | "oldInUse" | { failed: string };

export interface Settings {
  /** Minutes without use after which a Bluetooth pad is turned off, null for never. */
  idleMinutes: number | null;
  notices: boolean;
  xboxMode: boolean;
}

/** The choices offered for `Settings.idleMinutes`, see `crates/host/src/config.rs`. */
export const IDLE_CHOICES = [5, 10, 15, 20, 30, 60];

export type Model = "dualSense" | "dualSenseEdge";
export type Charge = "discharging" | "charging" | "full";

export type Xbox = "off" | "starting" | { on: { hidden: boolean } } | { failed: { reason: string } };

export interface Pad {
  /** Stays while it is connected, from 1. */
  number: number;
  model: Model;
  connection: "usb" | "bluetooth";
  /** False while connected but turned off. */
  online: boolean;
  /** Percent, null until the pad has said. */
  battery: number | null;
  charge: Charge;
  idleSeconds: number;
  canTurnOff: boolean;
  xbox: Xbox;
}

export type Driver =
  | { state: "missing" }
  /** `outdated`: it works, but is older than the one PadTray brings. */
  | { state: "installed"; version: string | null; outdated: boolean }
  /** It is there, but does not work. */
  | { state: "broken"; reason: string };

export interface State {
  pads: Pad[];
  settings: Settings;
  startWithWindows: boolean;
  xboxDriver: Driver;
}

export type ServiceState = "not_installed" | "stopped" | "starting" | "running" | "stopping";

export interface View {
  service: ServiceState;
  /** Null while the service does not answer. */
  state: State | null;
  /** Why a running service did not answer, in English. */
  error: string | null;
  /** The service takes changes only from the user at the screen of this PC, or from an administrator. */
  readOnly: boolean;
}

/** The first version of PadTray, which starts from the user's startup programs. */
export interface OldVersion {
  path: string;
  running: boolean;
}

export type ErrorCode =
  | "notRunning"
  | "notAllowed"
  /** The service takes changes only from the user at the screen of this PC, or from an administrator. */
  | "readOnly"
  /** Windows did not let this user start the service. */
  | "startRefused"
  | "noLog"
  | "cannotTurnOff"
  /** The installation failed and could not be undone completely. */
  | "setupBroken"
  | "serviceBeingRemoved"
  | "setupFileChanged"
  | "other";

/** What a rejected promise carries. */
export interface Failure {
  code: ErrorCode;
  /** Technical detail, in English. */
  detail: string | null;
}

/** See `crates/host/src/setup/mod.rs`. */
export type SetupStep =
  | "preparing"
  | "closing_old_version"
  | "copying_files"
  | "registering"
  | "starting_service"
  | "installing_driver"
  | "starting_tray"
  | "rolling_back";

export type Link = "repository";

export interface Backend {
  start(): Promise<Start>;
  /** The page is on the screen. The window stays hidden until then. */
  ready(): Promise<void>;

  view(): Promise<View>;
  saveSettings(settings: Settings): Promise<State>;
  setStartWithWindows(on: boolean): Promise<State>;
  /** A pad by its number, or all that can be turned off. */
  turnOff(pad: number | null): Promise<void>;
  startService(): Promise<void>;

  openLogs(): Promise<void>;
  openLicences(): Promise<void>;
  openLink(link: Link): Promise<void>;
  uninstall(): Promise<void>;
  /** Installs, repairs or updates the driver for the Xbox mode. False if the user refused administrator rights. */
  installDriver(): Promise<boolean>;

  /** Setup window: the first version of PadTray, if this user starts it with Windows. */
  oldVersion(): Promise<OldVersion | null>;
  /** Closes the window. */
  close(): Promise<void>;
  /** Setup window. */
  install(progress: (step: SetupStep) => void, removeOld: boolean): Promise<Installed>;
}

export function toFailure(error: unknown): Failure {
  if (typeof error === "object" && error !== null && "code" in error) return error as Failure;
  return { code: "other", detail: String(error) };
}

export const isXboxOn = (xbox: Xbox): xbox is { on: { hidden: boolean } } => typeof xbox === "object" && "on" in xbox;
export const xboxFailure = (xbox: Xbox): string | null =>
  typeof xbox === "object" && "failed" in xbox ? xbox.failed.reason : null;

const MODEL_NAMES: Record<Model, string> = { dualSense: "DualSense", dualSenseEdge: "DualSense Edge" };

/** Names that tell pads of the same model apart: "DualSense 1", "DualSense 2". The same rule as in the tray. */
export function padNames(pads: Pad[]): Map<number, string> {
  const names = new Map<number, string>();
  for (const pad of pads) {
    const same = pads.filter((other) => other.model === pad.model);
    const name = MODEL_NAMES[pad.model];
    names.set(pad.number, same.length > 1 ? `${name} ${same.indexOf(pad) + 1}` : name);
  }
  return names;
}
