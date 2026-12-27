// SPDX-License-Identifier: Apache-2.0

import { Channel, invoke } from "@tauri-apps/api/core";
import type { Backend } from "./backend";

function channel<Message>(listener: (message: Message) => void): Channel<Message> {
  const channel = new Channel<Message>();
  channel.onmessage = listener;
  return channel;
}

export const tauri: Backend = {
  start: () => invoke("start"),
  ready: () => invoke("ready"),
  view: () => invoke("view"),
  saveSettings: (settings) => invoke("save_settings", { settings }),
  setStartWithWindows: (on) => invoke("set_start_with_windows", { on }),
  turnOff: (pad) => invoke("turn_off", { pad }),
  startService: () => invoke("start_service"),
  openLogs: () => invoke("open_logs"),
  openLicences: () => invoke("open_licences"),
  openLink: (link) => invoke("open_link", { link }),
  uninstall: () => invoke("uninstall"),
  installDriver: () => invoke("install_driver"),
  oldVersion: () => invoke("old_version"),
  close: () => invoke("close"),
  install: (progress, removeOld) => invoke("install", { progress: channel(progress), removeOld }),
};
