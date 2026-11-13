import { useEffect, useState } from "react";
import {
  getProcedureStore,
  type Document,
  type ScoredDocument,
} from "../lib/rag";
import { Badge, Button, Card, Input, Stack, Text, TextArea, Title } from "../design/components";

const store = getProcedureStore();

export function KnowledgePanel() {
  const [documents, setDocuments] = useState<Document[]>([]);
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<ScoredDocument[]>([]);

  useEffect(() => {
    setDocuments(store.list());
  }, []);

  async function ingest() {
    if (!title.trim() || !body.trim()) return;
    store.add(title.trim(), body.trim());
    setTitle("");
    setBody("");
    setDocuments(store.list());
  }

  async function search() {
    if (!query.trim()) return;
    setResults(store.search(query.trim(), 3));
  }

  return (
    <Stack gap="var(--space-5)">
      <Stack gap="var(--space-2)">
        <h1 style={{ fontSize: 22 }}>Knowledge</h1>
        <Text muted>
          Add local procedures; Aetherion retrieves relevant excerpts before sending a question to OpenCode. The procedure library stays on this device.
        </Text>
      </Stack>

      <Card>
        <Stack gap="var(--space-3)">
          <Title>Query</Title>
          <div className="chat-input-row">
            <Input
              placeholder="e.g. the cold room is getting warm"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && search()}
            />
            <Button variant="primary" onClick={search}>
              Retrieve
            </Button>
          </div>
          {results.map((r) => (
            <div key={r.document.id} className="panel-item" style={{ border: "1px solid var(--border)", borderRadius: "var(--radius)" }}>
              <Stack gap="var(--space-1)" className="grow">
                <Text>{r.document.title}</Text>
                <Text size="small" muted>{r.document.body}</Text>
              </Stack>
              <Badge tone="info">{Math.round(r.score * 100)}%</Badge>
            </div>
          ))}
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-3)">
          <Title>Add a procedure</Title>
          <Input placeholder="Title" value={title} onChange={(e) => setTitle(e.target.value)} />
          <TextArea placeholder="Procedure body…" value={body} onChange={(e) => setBody(e.target.value)} />
          <Button variant="primary" onClick={ingest} disabled={!title.trim() || !body.trim()}>
            Ingest
          </Button>
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-3)">
          <Title>Documents ({documents.length})</Title>
          {documents.map((d) => (
            <div key={d.id} className="panel-item">
              <Stack gap="0" className="grow">
                <Text>{d.title}</Text>
                <Text size="small" muted>
                  {d.body.slice(0, 90)}
                  {d.body.length > 90 ? "…" : ""}
                </Text>
              </Stack>
              <Button
                variant="ghost"
                onClick={async () => {
                  store.remove(d.id);
                  setDocuments(store.list());
                }}
              >
                Remove
              </Button>
            </div>
          ))}
        </Stack>
      </Card>
    </Stack>
  );
}
