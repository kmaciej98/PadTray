// SPDX-License-Identifier: Apache-2.0

import icon from "../../icons/icon.svg";
import { useEffect, useState } from "preact/hooks";
import { toFailure, type DriverSetup, type OldVersion, type SetupStep, type Start } from "./backend";
import { Button, Checkbox, FailureMessage, Icon, ProgressBar, useUi } from "./components";
import { compareVersions, isUnnumbered } from "./version";

/** In this order. The progress bar shows how many are done. */
const STEPS: SetupStep[] = [
  "preparing",
  "closing_old_version",
  "copying_files",
  "registering",
  "starting_service",
  "installing_driver",
  "starting_tray",
];

type Phase =
  | { name: "ask"; refused: boolean }
  | { name: "running"; step: SetupStep }
  | { name: "done"; oldKept: boolean; driver: DriverSetup | null }
  | { name: "failed"; error: unknown };

export function Setup({ start }: { start: Start }) {
  const { t, backend } = useUi();
  const [phase, setPhase] = useState<Phase>(
    start.installNow ? { name: "running", step: "preparing" } : { name: "ask", refused: false },
  );
  const [old, setOld] = useState<OldVersion | null>(null);
  // The user decides with the button: ticked, because two versions at once only get in each other's way.
  const [removeOld, setRemoveOld] = useState(true);

  const install = async () => {
    setPhase({ name: "running", step: "preparing" });
    try {
      // After asking for the rights, the new process gets the choice from its command line.
      const remove = start.installNow ? start.removeOld : old !== null && removeOld;
      const result = await backend.install((step) => setPhase({ name: "running", step }), remove);
      setPhase(
        result.allowed
          ? { name: "done", oldKept: result.oldKept, driver: result.driver }
          : { name: "ask", refused: true },
      );
    } catch (error) {
      setPhase({ name: "failed", error });
    }
  };

  useEffect(() => {
    if (start.installNow) void install();
    else void backend.oldVersion().then(setOld, () => {});
  }, []);

  const { installed, version } = start;
  // Without a number there is nothing to compare: it simply replaces what is installed.
  const unnumbered = isUnnumbered(version) || (installed !== null && isUnnumbered(installed));
  const order = installed === null || unnumbered ? null : compareVersions(installed, version);
  const updating = order !== null && order < 0;
  const older = order !== null && order > 0;

  return (
    <main class="setup">
      <img src={icon} alt="" width="88" height="88" />
      <h1>{t.productName}</h1>

      {phase.name === "ask" && (
        <>
          {updating && <p class="label">{t.setup.updateTitle}</p>}
          {older && <p class="label">{t.setup.olderTitle}</p>}
          <p>
            {unnumbered && installed !== null
              ? t.setup.replaceHint
              : updating
              ? t.setup.updateHint(installed!, version)
              : older
                ? t.setup.olderHint(installed!, version)
                : t.setup.intro}
          </p>
          {old && (
            <div class="message notice old">
              <Icon name="warning" />
              <div>
                <p class="label">{t.setup.old}</p>
                <p class="hint">{t.setup.oldHint(old.path)}</p>
                <Checkbox label={t.setup.removeOld} checked={removeOld} onChange={setRemoveOld} />
              </div>
            </div>
          )}
          <div class="setup-action">
            <Button primary large onClick={install}>
              {updating || (unnumbered && installed !== null) ? t.setup.update : older ? t.setup.older : t.setup.install}
            </Button>
            {phase.refused ? (
              <p class="note" role="alert">
                {t.setup.refused}
              </p>
            ) : (
              <p class="hint">{t.setup.installHint}</p>
            )}
          </div>
        </>
      )}

      {phase.name === "running" && (
        <div class="setup-action">
          <ProgressBar
            label={t.setup.steps[phase.step]}
            fraction={STEPS.includes(phase.step) ? STEPS.indexOf(phase.step) / STEPS.length : null}
          />
        </div>
      )}

      {phase.name === "done" && (
        <div class="setup-action" role="status">
          <p class="done">
            <Icon name="check" />
            {t.setup.done}
          </p>
          <p class="hint">{t.setup.doneHint}</p>
          {phase.oldKept && (
            <div class="message notice">
              <Icon name="warning" />
              <p>{t.setup.oldKept}</p>
            </div>
          )}
          {(phase.driver === "needsRestart" || phase.driver === "oldInUse") && (
            <div class="message notice">
              <Icon name="warning" />
              <p>{phase.driver === "oldInUse" ? t.setup.driverInUse : t.setup.driverRestart}</p>
            </div>
          )}
          {phase.driver !== null && typeof phase.driver === "object" && (
            <div class="message notice">
              <Icon name="warning" />
              <div>
                <p>{t.setup.driverFailed}</p>
                <details>
                  <summary>{t.details}</summary>
                  <p class="technical">{phase.driver.failed}</p>
                </details>
              </div>
            </div>
          )}
          {(phase.oldKept || (phase.driver !== null && phase.driver !== "ready")) && (
            <Button onClick={() => void backend.close()}>{t.setup.close}</Button>
          )}
        </div>
      )}

      {phase.name === "failed" && (
        <FailureMessage
          failure={toFailure(phase.error)}
          title={t.setup.failed}
          advice={
            // A known cause has its own advice.
            toFailure(phase.error).code !== "other"
              ? undefined
              : installed === null
                ? t.setup.failedHint
                : t.setup.failedUpdateHint
          }
        >
          {/* The same file would only fail the same way, and a broken installation needs a restart first. */}
          {!["setupFileChanged", "setupBroken"].includes(toFailure(phase.error).code) && (
            <Button onClick={install}>{t.tryAgain}</Button>
          )}
        </FailureMessage>
      )}

      {!isUnnumbered(version) && <footer>{t.setup.version(version)}</footer>}
    </main>
  );
}
