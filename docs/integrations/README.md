# Connecting inferN to other apps

inferN sends what happens on a device to any app that accepts a webhook
(n8n, Node-RED, Home Assistant, Zapier, your own server). AI assistants can
also use it directly over MCP. Set both up in the app under **Integrations**.

## Webhooks

Add a webhook with the address your app gives you and the events you want.
inferN `POST`s each event as JSON. If your app is down or answers with anything
other than 2xx, it tries again after 10 s, 30 s, 2 min, 10 min, 30 min, 1 h and
3 h, then gives up. Every attempt shows under **Recent deliveries**.

### Events

| Event | When |
|---|---|
| `alert.raised` | A watch starts an alert (a reading out of range, or a sensor gone quiet). |
| `alert.unacknowledged` | Nobody has answered an alert for 10 minutes. Use it to call someone. |
| `alert.acknowledged` | Someone answered an alert, on any paired device. |
| `reading.recorded` | A watch got a reading. Frequent: one per reading. |
| `source.added` / `source.removed` | A document or note was added to, or removed from, the library. |
| `limits.found` | Limits were found in a document. |

### What arrives

```http
POST /webhook/infern
Content-Type: application/json
X-InferN-Event: alert.raised
X-InferN-Delivery: e3f9a0c1d2b4e5f60718
X-InferN-Signature: t=1763830000,v1=5c0f…

{
  "id": "e3f9a0c1d2b4e5f60718",
  "kind": "alert.raised",
  "at": 1763830000123,
  "device": "aetherion-cell",
  "data": {
    "id": "a1b2c3d4e5f6",
    "watch_name": "Freezer compartment",
    "severity": "critical",
    "title": "Freezer compartment: -9.4 °C",
    "detail": "-9.4 °C has been outside at most -17.8 °C for 0 min. frigidaire says: “Keep the freezer compartment at 0°F or lower.”",
    "basis": { "source_title": "frigidaire", "quote": "Keep the freezer compartment at 0°F or lower." },
    "acknowledge": "/watches/alerts/a1b2c3d4e5f6/ack"
  }
}
```

`alert.unacknowledged` adds `open_minutes`.

### Checking that a request came from inferN

Each webhook has a secret, shown once when you create it. The signature is
`HMAC-SHA256(secret, "<t>.<raw body>")`, in hex. Compare it with the `v1` value, and reject old `t` values if you want replay protection.

```js
// Node.js, e.g. an n8n Code node (allow the built-in with NODE_FUNCTION_ALLOW_BUILTIN=crypto)
const crypto = require("crypto");
function fromInfern(secret, header, rawBody) {
  const parts = Object.fromEntries(header.split(",").map((p) => p.split("=")));
  const expected = crypto.createHmac("sha256", secret).update(`${parts.t}.${rawBody}`).digest("hex");
  return crypto.timingSafeEqual(Buffer.from(expected), Buffer.from(parts.v1));
}
```

```python
import hashlib, hmac
def from_infern(secret: str, header: str, raw_body: bytes) -> bool:
    parts = dict(p.split("=", 1) for p in header.split(","))
    expected = hmac.new(secret.encode(), f"{parts['t']}.".encode() + raw_body, hashlib.sha256).hexdigest()
    return hmac.compare_digest(expected, parts["v1"])
```

### Answering an alert from a workflow

`POST http://127.0.0.1:8080/mesh/watches/alerts/<id>/ack` on the desktop marks
it answered. Every
paired device then hears about it, the same as tapping **I'm on it**.

## AI assistants (MCP)

On the desktop, add `http://127.0.0.1:8080/mesh/mcp` as a
"Streamable HTTP" MCP server. The tools are `ask`, `search_library`,
`list_sources`, `add_note`, `find_limits`, `mesh_status`, `list_devices` and
`list_alerts`.

## Example: alerts to Telegram with n8n

[`n8n-alerts-to-telegram.json`](n8n-alerts-to-telegram.json) receives inferN
events and messages a Telegram chat. If nobody answers in 10 minutes it sends
a louder message. To use it:

1. In n8n, choose **Import from file** and pick the JSON.
2. Open the Telegram nodes, add your bot credentials, and set the chat ID.
3. Activate the workflow and copy the production URL from the **inferN** webhook node.
4. In inferN, go to **Integrations → Add a webhook**, paste the URL, keep the three alert events, and press **Send a test**.

It was written against n8n's current node formats but has not been run in n8n
yet, so check each node after importing.

## Security

The controls these settings live on have no login, so they answer only on the
device itself, and never to other websites open in a browser there. To let
tools on other machines in, run `aetherion-server` with
`AETHERION_ADDR=0.0.0.0:8080`. Anything on that network can then use every
control, so only do it on a network you trust.
