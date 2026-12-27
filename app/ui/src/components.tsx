// SPDX-License-Identifier: Apache-2.0

import { createContext, type ComponentChildren } from "preact";
import { useContext, useEffect, useId, useRef, useState } from "preact/hooks";
import type { Backend, Failure } from "./backend";
import type { Texts } from "./texts";

export const Ui = createContext<{ t: Texts; backend: Backend } | null>(null);

export function useUi() {
  const ui = useContext(Ui);
  if (!ui) throw new Error("Ui context is missing");
  return ui;
}

/* Icons: 20 px, drawn with the text colour */

const ICONS = {
  check: <path d="m4 10.5 4 4 8-9" />,
  chevronDown: <path d="m5 8 5 5 5-5" />,
  chevronRight: <path d="m8 5 5 5-5 5" />,
  close: <path d="m5 5 10 10M15 5 5 15" />,
  link: <path d="M11 3.5h5.5V9M16.5 3.5 9 11M14 12v3.5a1 1 0 0 1-1 1H4.5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1H8" />,
  pad: (
    <>
      <path d="M6.5 5h7c1.7 0 2.8 1 3.2 2.7l1.2 5.6c.4 1.9-.6 3.2-2.1 3.2-1.1 0-1.7-.7-2.3-1.7l-.9-1.6H7.4l-.9 1.6c-.6 1-1.2 1.7-2.3 1.7-1.5 0-2.5-1.3-2.1-3.2l1.2-5.6C3.7 6 4.8 5 6.5 5Z" />
      <path d="M6 8v2.5M4.75 9.25h2.5M13.5 8.5v.01M15 10v.01" />
    </>
  ),
  power: <path d="M10 2.5v7M6 5a6 6 0 1 0 8 0" />,
  warning: <path d="M10 2.5a7.5 7.5 0 1 1 0 15 7.5 7.5 0 0 1 0-15ZM10 6.3v4.4M10 13.4v.1" />,
};

export type IconName = keyof typeof ICONS;

export function Icon({ name }: { name: IconName }) {
  return (
    <svg class="icon" viewBox="0 0 20 20" aria-hidden="true">
      {ICONS[name]}
    </svg>
  );
}

export function Spinner() {
  return <span class="spinner" aria-hidden="true" />;
}

/* Controls */

interface ButtonProps {
  describedBy?: string;
  children: ComponentChildren;
  onClick?: () => void;
  primary?: boolean;
  large?: boolean;
  disabled?: boolean;
  submit?: boolean;
}

export function Button({ describedBy, children, onClick, primary, large, disabled, submit }: ButtonProps) {
  return (
    <button
      aria-describedby={describedBy}
      type={submit ? "submit" : "button"}
      class={`button${primary ? " primary" : ""}${large ? " large" : ""}`}
      disabled={disabled}
      onClick={onClick}
    >
      {children}
    </button>
  );
}

export interface Option<T> {
  value: T;
  label: string;
}

interface SelectProps<T> {
  id?: string;
  describedBy?: string;
  label?: string;
  value: T;
  options: Option<T>[];
  onChange: (value: T) => void;
  disabled?: boolean;
}

/** A native list, so that keyboard and screen readers work as everywhere else. Values may be of any type. */
export function Select<T>({ id, describedBy, label, value, options, onChange, disabled }: SelectProps<T>) {
  return (
    <span class="select">
      <select
        id={id}
        aria-label={label}
        aria-describedby={describedBy}
        disabled={disabled}
        value={String(options.findIndex((option) => option.value === value))}
        onChange={(event) => {
          const option = options[Number(event.currentTarget.value)];
          if (option) onChange(option.value);
        }}
      >
        {options.map((option, index) => (
          <option key={index} value={String(index)}>
            {option.label}
          </option>
        ))}
      </select>
      <Icon name="chevronDown" />
    </span>
  );
}

export function Switch(props: {
  id?: string;
  checked: boolean;
  onChange: (on: boolean) => void;
  describedBy?: string;
  disabled?: boolean;
}) {
  return (
    <input
      id={props.id}
      class="switch"
      type="checkbox"
      role="switch"
      checked={props.checked}
      disabled={props.disabled}
      aria-describedby={props.describedBy}
      onChange={(event) => props.onChange(event.currentTarget.checked)}
    />
  );
}

export function Checkbox(props: { label: string; checked: boolean; onChange: (on: boolean) => void }) {
  return (
    <label class="checkbox">
      <input
        type="checkbox"
        checked={props.checked}
        onChange={(event) => props.onChange(event.currentTarget.checked)}
      />
      {props.label}
    </label>
  );
}

/* Layout */

export function Card({ children }: { children: ComponentChildren }) {
  return <div class="card">{children}</div>;
}

export function Section({ heading, children }: { heading: string; children: ComponentChildren }) {
  const id = useId();
  return (
    <section aria-labelledby={id}>
      <h2 id={id}>{heading}</h2>
      {children}
    </section>
  );
}

interface RowProps {
  /** For a control that something else refers to. */
  id?: string;
  label: string;
  hint?: string;
  /** Shown in the colour of notices, under the hint. */
  note?: string | false;
  /** Gets the ids that connect the control with its label and hint. */
  control: (ids: { id: string; describedBy: string }) => ComponentChildren;
}

/** One setting: text on the left, its control on the right. */
export function Row({ id: known, label, hint, note, control }: RowProps) {
  const generated = useId();
  const id = known ?? generated;
  const describedBy = `${id}-hint`;
  return (
    <div class="row">
      <div class="row-text">
        <label class="label" for={id}>
          {label}
        </label>
        <div id={describedBy}>
          {hint && <p class="hint">{hint}</p>}
          {note && <p class="note">{note}</p>}
        </div>
      </div>
      <div class="row-control">{control({ id, describedBy })}</div>
    </div>
  );
}

/**
 * A row whose control is a button with its own text. The text of the row only describes it: a screen reader reads the
 * button's text first, as it is seen.
 */
export function ActionRow(props: { label: string; hint?: string; control: (describedBy: string) => ComponentChildren }) {
  const id = useId();
  return (
    <div class="row">
      <div class="row-text">
        <p class="label" id={`${id}-label`}>
          {props.label}
        </p>
        {props.hint && (
          <p class="hint" id={`${id}-hint`}>
            {props.hint}
          </p>
        )}
      </div>
      <div class="row-control">{props.control(props.hint ? `${id}-label ${id}-hint` : `${id}-label`)}</div>
    </div>
  );
}

/* Messages */

/** The step is announced once, by its text; the bar is named by that text without being read again. */
export function ProgressBar({ label, fraction }: { label: string; fraction: number | null }) {
  const id = useId();
  const percent = fraction === null ? undefined : Math.round(fraction * 100);
  return (
    <div class="progress">
      <p role="status" id={id}>
        {label}
      </p>
      <div
        class={percent === undefined ? "bar busy" : "bar"}
        role="progressbar"
        aria-labelledby={id}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent}
      >
        <span style={percent === undefined ? undefined : { width: `${percent}%` }} />
      </div>
    </div>
  );
}

/** An error with its advice. It comes into view when it appears, and can be dismissed if `onDismiss` is given. */
export function FailureMessage(props: {
  failure: Failure;
  title?: string;
  advice?: string;
  onDismiss?: () => void;
  children?: ComponentChildren;
}) {
  const { t } = useUi();
  const element = useRef<HTMLDivElement>(null);
  const explained = t.errors[props.failure.code] ?? t.errors.other;
  useEffect(() => element.current?.scrollIntoView({ block: "nearest", behavior: "smooth" }), [props.failure]);
  return (
    <div class="message error" role="alert" ref={element}>
      <Icon name="warning" />
      <div>
        <p class="label">{props.title ?? explained.title}</p>
        <p>{props.advice ?? explained.advice}</p>
        {props.failure.detail && (
          <details>
            <summary>{t.details}</summary>
            <p class="technical">{props.failure.detail}</p>
          </details>
        )}
        {props.children && <div class="actions">{props.children}</div>}
      </div>
      {props.onDismiss && (
        <button type="button" class="dismiss" title={t.dismiss} aria-label={t.dismiss} onClick={props.onDismiss}>
          <Icon name="close" />
        </button>
      )}
    </div>
  );
}

/** Runs something that can fail and remembers how it went. */
export function useTask() {
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);
  const run = async (task: () => Promise<void>) => {
    setBusy(true);
    setFailure(null);
    try {
      await task();
    } catch (error) {
      setFailure(error);
    } finally {
      setBusy(false);
    }
  };
  return { busy, failure, run, clear: () => setFailure(null) };
}
