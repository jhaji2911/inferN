// Thin React wrappers over the design-system CSS classes.
import type { ReactNode, ButtonHTMLAttributes, InputHTMLAttributes, TextareaHTMLAttributes } from "react";
import { haptic } from "../lib/haptics";

type Tone = "neutral" | "success" | "warning" | "error" | "info";

export function Stack({
  children,
  gap = "var(--space-4)",
  className = "",
}: {
  children: ReactNode;
  gap?: string;
  className?: string;
}) {
  return <div className={`stack ${className}`} style={{ gap }}>{children}</div>;
}

export function Row({
  children,
  gap = "var(--space-2)",
  className = "",
}: {
  children: ReactNode;
  gap?: string;
  className?: string;
}) {
  return <div className={`row ${className}`} style={{ gap }}>{children}</div>;
}

export function Card({
  children,
  className = "",
}: {
  children: ReactNode;
  className?: string;
}) {
  return <div className={`card ${className}`}>{children}</div>;
}

export function Title({ children }: { children: ReactNode }) {
  return <div className="t-title">{children}</div>;
}

export function Text({
  children,
  size = "body",
  muted = false,
  mono = false,
}: {
  children: ReactNode;
  size?: "body" | "small";
  muted?: boolean;
  mono?: boolean;
}) {
  const cls = [
    size === "small" ? "t-small" : "t-body",
    muted ? "t-muted" : "",
    mono ? "t-mono" : "",
  ]
    .filter(Boolean)
    .join(" ");
  return <span className={cls}>{children}</span>;
}

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "primary" | "secondary" | "ghost" | "danger";
};

export function Button({ variant = "secondary", className = "", ...rest }: ButtonProps) {
  return <button className={`btn btn-${variant} ${className}`} {...rest} />;
}

export function Badge({ tone = "neutral", children }: { tone?: Tone; children: ReactNode }) {
  return <span className={`badge badge-${tone}`}>{children}</span>;
}

/** Compact option group used for privacy, routing, and target selection. */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: { value: T; label: string; title?: string }[];
  onChange: (value: T) => void;
  label?: string;
}) {
  return (
    <div className="segmented" role="group" aria-label={label}>
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          className={value === option.value ? "active" : ""}
          aria-pressed={value === option.value}
          title={option.title}
          onClick={() => {
            if (option.value !== value) haptic("selection");
            onChange(option.value);
          }}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

/** A labeled on/off control. Reasoning is off unless the operator asks for it. */
export function Switch({
  checked,
  onChange,
  label,
  description,
  disabled,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  description?: string;
  disabled?: boolean;
}) {
  return (
    <button type="button" className="switch-row" role="switch" aria-checked={checked} disabled={disabled}
      onClick={() => {
        haptic("selection");
        onChange(!checked);
      }}>
      <span className="grow">
        <span className="t-body">{label}</span>
        {description && <span className="t-small t-muted switch-description">{description}</span>}
      </span>
      <span className={`switch-track ${checked ? "on" : ""}`} aria-hidden="true"><span /></span>
    </button>
  );
}

export function Callout({ children, tone = "info" }: { children: ReactNode; tone?: Tone }) {
  return <div className={`callout callout-${tone}`}>{children}</div>;
}

export function Stat({
  label,
  value,
  delta,
}: {
  label: string;
  value: string | number;
  delta?: string;
}) {
  return (
    <Card className="" >
      <div className="stack" style={{ gap: "var(--space-1)" }}>
        <Text size="small" muted>{label}</Text>
        <Row gap="var(--space-2)">
          <span style={{ fontSize: 24, fontWeight: 600, letterSpacing: "-0.02em" }}>{value}</span>
          {delta && <Badge tone="neutral">{delta}</Badge>}
        </Row>
      </div>
    </Card>
  );
}

export function Dot({ color }: { color: string }) {
  return <span className="dot" style={{ background: color }} />;
}

export function Spinner() {
  return <span className="spinner" />;
}

export function Input({ className = "", ...props }: InputHTMLAttributes<HTMLInputElement>) {
  return <input className={`input ${className}`} {...props} />;
}

export function TextArea(props: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return <textarea className="textarea" {...props} />;
}

export function Divider() {
  return <hr className="divider" />;
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <span
      className="mono t-small"
      style={{
        border: `1px solid var(--border-strong)`,
        borderRadius: "var(--radius-sm)",
        padding: "1px 6px",
        background: "var(--surface-2)",
        color: "var(--fg-muted)",
      }}
    >
      {children}
    </span>
  );
}
