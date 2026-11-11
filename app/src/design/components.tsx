// Thin React wrappers over the design-system CSS classes.
import type { ReactNode, ButtonHTMLAttributes, InputHTMLAttributes, TextareaHTMLAttributes } from "react";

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

export function Input(props: InputHTMLAttributes<HTMLInputElement>) {
  return <input className="input" {...props} />;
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
