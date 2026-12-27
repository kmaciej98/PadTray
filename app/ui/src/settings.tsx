// SPDX-License-Identifier: Apache-2.0

import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import {
  IDLE_CHOICES,
  isXboxOn,
  padNames,
  toFailure,
  xboxFailure,
  type Pad,
  type Settings as SettingsData,
  type State,
  type View,
} from "./backend";
import {
  ActionRow,
  Button,
  Card,
  FailureMessage,
  Icon,
  Row,
  Section,
  Select,
  Spinner,
  Switch,
  useTask,
  useUi,
  type IconName,
} from "./components";
import { SaveQueue } from "./saving";
import type { Texts } from "./texts";

/** The battery and the idle time change all the time. */
const VIEW_INTERVAL_MS = 1000;
/** A running service that has not answered for this long has a problem worth showing. */
const NO_ANSWER_AFTER_MS = 10_000;

export function Settings({ version }: { version: string }) {
  const { t, backend } = useUi();
  const [view, setView] = useState<View | null>(null);
  const [failure, setFailure] = useState<unknown>(null);
  const [moreOpen, setMoreOpen] = useState(false);
  // Since when a running service has not said how the pads are.
  const silentSince = useRef<number | null>(null);
  const [silent, setSilent] = useState(false);

  const showState = (state: State) => setView((current) => current && { ...current, state });
  const queue = useMemo(
    () =>
      new SaveQueue<State>((state) => {
        setFailure(null);
        showState(state);
      }, setFailure),
    [],
  );

  useEffect(() => {
    let stopped = false;
    let timer = 0;
    const poll = async () => {
      try {
        const next = await backend.view();
        if (stopped) return;
        const waiting = next.service === "running" && next.state === null;
        silentSince.current = waiting ? (silentSince.current ?? Date.now()) : null;
        setSilent(waiting && Date.now() - silentSince.current! >= NO_ANSWER_AFTER_MS);
        // While a change is on its way, the page shows it and not what the service said before it.
        if (!queue.busy) setView(next);
      } catch (error) {
        if (!stopped) setFailure(error);
      } finally {
        if (!stopped) timer = window.setTimeout(poll, VIEW_INTERVAL_MS);
      }
    };
    void poll();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, []);

  if (!view) {
    return (
      <main>
        <p class="loading" role="status">
          <Spinner />
          {t.loading}
        </p>
      </main>
    );
  }

  const state = view.state;
  const locked = view.readOnly;
  const saveSettings = (change: Partial<SettingsData>) => {
    if (!state) return;
    const settings = { ...state.settings, ...change };
    setFailure(null);
    showState({ ...state, settings });
    queue.add("settings", () => backend.saveSettings(settings));
  };
  const saveStart = (on: boolean) => {
    if (!state) return;
    setFailure(null);
    showState({ ...state, startWithWindows: on });
    queue.add("start", () => backend.setStartWithWindows(on));
  };

  return (
    <main>
      <h1 class="visually-hidden">{t.productName}</h1>
      <StatusLine view={view} silent={silent} />
      {locked && state && (
        <div class="message notice">
          <Icon name="warning" />
          <p>{t.readOnly}</p>
        </div>
      )}
      {failure !== null && <FailureMessage failure={toFailure(failure)} onDismiss={() => setFailure(null)} />}

      {state && state.pads.length > 0 && (
        <Section heading={t.pads.heading}>
          <Card>
            <ul class="pads">
              {state.pads.map((pad) => (
                <PadRow
                  key={pad.number}
                  pad={pad}
                  name={padNames(state.pads).get(pad.number)!}
                  xboxMode={state.settings.xboxMode}
                  locked={locked}
                  onFailure={setFailure}
                />
              ))}
            </ul>
          </Card>
        </Section>
      )}

      {state && (
        <Section heading={t.settings.heading}>
          <Card>
            <Row
              label={t.settings.idle}
              hint={t.settings.idleHint}
              control={({ id, describedBy }) => (
                <Select<number | null>
                  id={id}
                  describedBy={describedBy}
                  disabled={locked}
                  value={state.settings.idleMinutes}
                  options={[
                    ...withCurrent(IDLE_CHOICES, state.settings.idleMinutes).map((minutes) => ({
                      value: minutes,
                      label: t.settings.minutes(minutes),
                    })),
                    { value: null, label: t.settings.never },
                  ]}
                  onChange={(idleMinutes) => saveSettings({ idleMinutes })}
                />
              )}
            />
            <Row
              label={t.settings.notices}
              hint={t.settings.noticesHint}
              control={(ids) => (
                <Switch
                  {...ids}
                  disabled={locked}
                  checked={state.settings.notices}
                  onChange={(notices) => saveSettings({ notices })}
                />
              )}
            />
            <Row
              label={t.settings.startWithWindows}
              hint={t.settings.startWithWindowsHint}
              control={(ids) => (
                <Switch {...ids} disabled={locked} checked={state.startWithWindows} onChange={saveStart} />
              )}
            />
          </Card>
        </Section>
      )}

      {state && (
        <XboxSection
          state={state}
          locked={locked}
          onChange={(xboxMode) => saveSettings({ xboxMode })}
          onFailure={setFailure}
        />
      )}

      <details class="more" open={moreOpen} onToggle={(event) => setMoreOpen(event.currentTarget.open)}>
        <summary>
          <Icon name="chevronRight" />
          <h2>{t.more.heading}</h2>
        </summary>
        <More version={version} state={state} locked={locked} onFailure={setFailure} />
      </details>
    </main>
  );
}

/** The usual choices, and the current value if it is not one of them. */
function withCurrent(values: number[], current: number | null): number[] {
  return current === null || values.includes(current) ? values : [...values, current].sort((a, b) => a - b);
}

/* Status */

interface StatusView {
  tone: "good" | "neutral" | "bad";
  icon: IconName | "busy";
  title: string;
  hint: string;
  action?: "start" | "log";
}

export function describe(view: View, silent: boolean, t: Texts): StatusView {
  const s = t.status;
  switch (view.service) {
    case "not_installed":
      return { tone: "bad", icon: "warning", title: s.notInstalled, hint: s.notInstalledHint };
    case "starting":
      return { tone: "neutral", icon: "busy", title: s.starting, hint: s.startingHint };
    case "stopping":
      return { tone: "neutral", icon: "busy", title: s.stopping, hint: s.stoppingHint };
    case "running":
      break;
    default:
      return { tone: "bad", icon: "warning", title: s.stopped, hint: s.stoppedHint, action: "start" };
  }
  if (!view.state) {
    // It has just started, or something keeps it from answering.
    return silent
      ? { tone: "bad", icon: "warning", title: s.noAnswer, hint: s.noAnswerHint, action: "log" }
      : { tone: "neutral", icon: "busy", title: s.starting, hint: s.startingHint };
  }
  const online = view.state.pads.filter((pad) => pad.online).length;
  return online > 0
    ? { tone: "good", icon: "check", title: s.pads(online), hint: s.padsHint }
    : { tone: "neutral", icon: "pad", title: s.noPad, hint: s.noPadHint };
}

function StatusLine({ view, silent }: { view: View; silent: boolean }) {
  const { t, backend } = useUi();
  const { busy, failure, run, clear } = useTask();
  const status = describe(view, silent, t);
  return (
    <>
      <section class={`status ${status.tone}`} aria-label={t.status.label}>
        <span class="status-icon">{status.icon === "busy" ? <Spinner /> : <Icon name={status.icon} />}</span>
        <div role="status">
          <p class="status-title">{status.title}</p>
          <p class="hint">{status.hint}</p>
          {silent && view.error && (
            <details>
              <summary class="hint">{t.details}</summary>
              <p class="technical">{view.error}</p>
            </details>
          )}
        </div>
        {status.action === "start" && (
          <Button disabled={busy} onClick={() => void run(() => backend.startService())}>
            {t.status.start}
          </Button>
        )}
        {status.action === "log" && (
          <Button disabled={busy} onClick={() => void run(() => backend.openLogs())}>
            {t.status.openLog}
          </Button>
        )}
      </section>
      {failure !== null && <FailureMessage failure={toFailure(failure)} onDismiss={clear} />}
    </>
  );
}

/* Pads */

function PadRow(props: {
  pad: Pad;
  name: string;
  xboxMode: boolean;
  locked: boolean;
  onFailure: (error: unknown) => void;
}) {
  const { t, backend } = useUi();
  const { busy, run } = useTask();
  const { pad, name } = props;
  const connection = pad.connection === "usb" ? t.pads.usb : t.pads.bluetooth;
  const details = pad.online
    ? [connection, pad.connection === "bluetooth" ? t.pads.idle(Math.floor(pad.idleSeconds / 60)) : null]
    : [connection, t.pads.off];
  const failure = xboxFailure(pad.xbox);
  const xbox =
    !props.xboxMode || !pad.online
      ? null
      : failure !== null
        ? { text: t.pads.xboxFailed, bad: true, detail: failure }
        : pad.xbox === "starting"
          ? { text: t.pads.xboxStarting, bad: false, detail: null }
          : isXboxOn(pad.xbox)
            ? { text: t.pads.xboxOn, bad: false, detail: null }
            : null;

  return (
    <li class={pad.online ? "pad" : "pad off"}>
      <Icon name="pad" />
      <div class="pad-text">
        <p class="label">{name}</p>
        <p class="hint">{details.filter(Boolean).join(" · ")}</p>
        {xbox && (
          <div class={xbox.bad ? "note pad-xbox" : "hint pad-xbox"}>
            <Icon name={xbox.bad ? "warning" : "check"} />
            <div>
              <p>{xbox.text}</p>
              {xbox.detail && (
                <details>
                  <summary>{t.details}</summary>
                  <p class="technical">{xbox.detail}</p>
                </details>
              )}
            </div>
          </div>
        )}
      </div>
      {pad.online && <Battery pad={pad} />}
      {pad.canTurnOff && (
        <Button
          disabled={busy || props.locked}
          onClick={() => {
            props.onFailure(null);
            void run(() => backend.turnOff(pad.number).catch(props.onFailure));
          }}
        >
          <Icon name="power" />
          {t.pads.turnOff}
          <span class="visually-hidden"> {name}</span>
        </Button>
      )}
    </li>
  );
}

/** Level in colour, like the icon next to the clock. */
function Battery({ pad }: { pad: Pad }) {
  const { t } = useUi();
  const percent = pad.battery;
  const level = percent === null ? "unknown" : percent <= 25 ? "low" : percent <= 45 ? "medium" : "high";
  const charging = pad.charge !== "discharging";
  const text =
    percent === null
      ? pad.connection === "usb"
        ? t.pads.charging
        : t.pads.batteryUnknown
      : t.pads.battery(percent);
  const state = pad.charge === "full" ? t.pads.full : pad.charge === "charging" ? t.pads.charging : null;
  return (
    <div class={`battery ${level}`}>
      <svg viewBox="0 0 36 18" aria-hidden="true">
        <rect class="battery-outline" x="1" y="1" width="30" height="16" rx="3.5" />
        <rect class="battery-nub" x="32" y="6" width="3" height="6" rx="1" />
        {percent !== null && (
          <rect
            class="battery-level"
            x="4"
            y="4"
            width={Math.max(1.5, (24 * Math.min(percent, 100)) / 100)}
            height="10"
            rx="1.5"
          />
        )}
        {charging && <path class="battery-bolt" d="M18.5 2 12 10h4.5l-1.5 6 7-8.5h-4.5L19 2Z" />}
      </svg>
      <div>
        <p class="battery-percent">{text}</p>
        {state && percent !== null && <p class="hint">{state}</p>}
      </div>
    </div>
  );
}

/* Xbox */

function XboxSection(props: {
  state: State;
  locked: boolean;
  onChange: (on: boolean) => void;
  onFailure: (error: unknown) => void;
}) {
  const { t, backend } = useUi();
  const { state, locked, onChange, onFailure } = props;
  const x = t.xbox;
  const driver = state.xboxDriver;
  // Another process shows the progress, and the state of the driver changes here when it is done.
  const install = () => {
    onFailure(null);
    void backend.installDriver().catch(onFailure);
  };
  return (
    <Section heading={x.heading}>
      <Card>
        <Row
          label={x.mode}
          hint={x.modeHint}
          control={(ids) => (
            <Switch {...ids} disabled={locked} checked={state.settings.xboxMode} onChange={onChange} />
          )}
        />
        {(driver.state === "missing" || driver.state === "broken") && (
          <div class="message notice">
            <Icon name="warning" />
            <div>
              <p class="label">{driver.state === "missing" ? x.driverMissing : x.driverBroken}</p>
              <p>{driver.state === "missing" ? x.driverMissingHint : x.driverBrokenHint}</p>
              {driver.state === "broken" && (
                <details>
                  <summary>{t.details}</summary>
                  <p class="technical">{driver.reason}</p>
                </details>
              )}
              <div class="actions">
                <Button onClick={install}>{driver.state === "missing" ? x.driverInstall : x.driverRepair}</Button>
              </div>
            </div>
          </div>
        )}
        {driver.state === "installed" && driver.outdated && (
          <ActionRow
            label={x.driverOutdated(driver.version)}
            hint={x.driverOutdatedHint}
            control={(describedBy) => (
              <Button describedBy={describedBy} onClick={install}>
                {x.driverUpdate}
              </Button>
            )}
          />
        )}
        {state.settings.xboxMode && state.pads.some((pad) => isXboxOn(pad.xbox) && !pad.xbox.on.hidden) && (
          <p class="hint">{x.hidingLimit}</p>
        )}
      </Card>
    </Section>
  );
}

/* More */

function More(props: {
  version: string;
  state: State | null;
  locked: boolean;
  onFailure: (error: unknown) => void;
}) {
  const { t, backend } = useUi();
  const { onFailure } = props;
  const m = t.more;
  const canTurnOff = props.state?.pads.some((pad) => pad.canTurnOff) ?? false;
  return (
    <Card>
      <ActionRow
        label={m.turnOffAll}
        hint={m.turnOffAllHint}
        control={(describedBy) => (
          <Button
            describedBy={describedBy}
            disabled={!canTurnOff || props.locked}
            onClick={() => {
              onFailure(null);
              void backend.turnOff(null).catch(onFailure);
            }}
          >
            {m.turnOffAllButton}
          </Button>
        )}
      />
      <ActionRow
        label={m.logs}
        control={(describedBy) => (
          <Button
            describedBy={describedBy}
            onClick={() => {
              onFailure(null);
              void backend.openLogs().catch(onFailure);
            }}
          >
            {m.open}
          </Button>
        )}
      />
      <ActionRow
        label={m.about(props.version)}
        hint={m.aboutHint}
        control={(describedBy) => (
          <span class="buttons">
            <Button describedBy={describedBy} onClick={() => void backend.openLink("repository").catch(onFailure)}>
              {m.website}
            </Button>
            <Button describedBy={describedBy} onClick={() => void backend.openLicences().catch(onFailure)}>
              {m.licences}
            </Button>
          </span>
        )}
      />
      <ActionRow
        label={m.uninstall}
        control={(describedBy) => (
          <Button describedBy={describedBy} onClick={() => void backend.uninstall().catch(onFailure)}>
            {m.uninstallButton}
          </Button>
        )}
      />
    </Card>
  );
}
