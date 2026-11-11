import { useCallback, useEffect, useState } from "react";
import { CellClient, type AuditEntry, type Device } from "../lib/cell";
import {
  Badge,
  Button,
  Card,
  Dot,
  Stack,
  Stat,
  Text,
  Title,
} from "../design/components";

const cell = new CellClient();

export function Dashboard() {
  const [health, setHealth] = useState<{ status: string } | null>(null);
  const [devices, setDevices] = useState<Device[]>([]);
  const [audit, setAudit] = useState<AuditEntry[]>([]);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const [h, d, a] = await Promise.all([cell.health(), cell.devices(), cell.audit()]);
      setHealth(h);
      setDevices(d);
      setAudit(a.slice(-40).reverse());
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  const activeCount = devices.filter((d) => d.status === "Active").length;

  return (
    <Stack gap="var(--space-5)">
      <Stack gap="var(--space-2)">
        <h1 style={{ fontSize: 22 }}>Overview</h1>
        <Text muted>Local intelligence cell — live status, devices, and audit trail.</Text>
      </Stack>

      {error ? (
        <Card>
          <Stack gap="var(--space-3)">
            <Badge tone="error">cell unreachable</Badge>
            <Text muted>
              Could not reach the cell at the configured URL. Start it with{" "}
              <code>cargo run -p aetherion-server</code>.
            </Text>
            <Text size="small" mono muted>{error}</Text>
            <Button onClick={load}>Retry</Button>
          </Stack>
        </Card>
      ) : (
        <>
          <div className="grid-stats">
            <Stat
              label="System"
              value={health?.status === "ok" ? "Online" : "—"}
            />
            <Stat label="Devices" value={devices.length} />
            <Stat label="Active" value={activeCount} />
            <Stat label="Audit events" value={audit.length} />
          </div>

          <Card>
            <Stack gap="var(--space-3)">
              <Title>Devices</Title>
              {devices.length === 0 ? (
                <Text muted>No devices enrolled.</Text>
              ) : (
                <table className="table">
                  <thead>
                    <tr>
                      <th>Device</th>
                      <th>Status</th>
                      <th>Zones</th>
                      <th>Key</th>
                      <th></th>
                    </tr>
                  </thead>
                  <tbody>
                    {devices.map((d) => (
                      <tr key={d.device_id}>
                        <td className="mono">{d.device_id}</td>
                        <td>
                          <Badge tone={d.status === "Active" ? "success" : "error"}>
                            {d.status}
                          </Badge>
                        </td>
                        <td>{d.zones.length ? d.zones.join(", ") : "all"}</td>
                        <td className="mono t-muted">
                          {d.public_key.slice(0, 12)}…
                        </td>
                        <td>
                          {d.status === "Active" && (
                            <Button
                              variant="ghost"
                              onClick={async () => {
                                await cell.revoke(d.device_id);
                                load();
                              }}
                            >
                              Revoke
                            </Button>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </Stack>
          </Card>

          <Card>
            <Stack gap="var(--space-3)">
              <Title>Audit trail</Title>
              {audit.length === 0 ? (
                <Text muted>No events yet.</Text>
              ) : (
                <div className="panel-list">
                  {audit.map((e, i) => (
                    <div className="panel-item" key={i}>
                      <Dot color={stageColor(e.stage)} />
                      <Stack gap="0" className="grow">
                        <Text size="small" mono muted>
                          {e.stage} · {new Date(e.timestamp_unix_ms).toLocaleTimeString()}
                        </Text>
                        <Text size="small">{e.message}</Text>
                      </Stack>
                    </div>
                  ))}
                </div>
              )}
            </Stack>
          </Card>
        </>
      )}
    </Stack>
  );
}

function stageColor(stage: string): string {
  switch (stage) {
    case "verify":
      return "var(--info)";
    case "authorize":
      return "var(--accent)";
    case "policy":
      return "var(--warning)";
    case "infer":
      return "var(--success)";
    default:
      return "var(--fg-faint)";
  }
}
