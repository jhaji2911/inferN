// A small, in-app retrieval store. Phase 1 uses a naive term-frequency embedder
// so it runs anywhere (browser, Tauri desktop, mobile) with no model download.
// The `Embedder` interface is the seam for a real model (e.g. Ollama embeddings
// on the desktop).

export interface Document {
  id: string;
  title: string;
  body: string;
}

export interface ScoredDocument {
  document: Document;
  score: number;
}

export interface Embedder {
  embed(text: string): Promise<number[]>;
}

const STOP = new Set(["the", "a", "an", "and", "or", "of", "to", "in", "on", "is", "for", "with"]);

function tokenize(text: string): string[] {
  return text
    .toLowerCase()
    .replace(/[^a-z0-9\s]/g, " ")
    .split(/\s+/)
    .filter((t) => t.length > 1 && !STOP.has(t));
}

function cosine(a: number[], b: number[]): number {
  let dot = 0;
  let na = 0;
  let nb = 0;
  for (let i = 0; i < a.length; i++) {
    dot += (a[i] ?? 0) * (b[i] ?? 0);
    na += (a[i] ?? 0) ** 2;
    nb += (b[i] ?? 0) ** 2;
  }
  if (!na || !nb) return 0;
  return dot / (Math.sqrt(na) * Math.sqrt(nb));
}

/** Bag-of-words embedder — good enough to demo retrieval, no model needed. */
export class BagOfWordsEmbedder implements Embedder {
  private vocab = new Map<string, number>();

  private index(tokens: string[]): number[] {
    const vec = new Array(this.vocab.size).fill(0);
    for (const t of tokens) {
      const i = this.vocab.get(t);
      if (i !== undefined) vec[i] += 1;
    }
    return vec;
  }

  async embed(text: string): Promise<number[]> {
    for (const t of tokenize(text)) {
      if (!this.vocab.has(t)) this.vocab.set(t, this.vocab.size);
    }
    return this.index(tokenize(text));
  }
}

export class RetrievalStore {
  private documents: Document[] = [];

  constructor(private embedder: Embedder) {}

  list(): Document[] {
    return this.documents;
  }

  async add(title: string, body: string): Promise<Document> {
    const doc = { id: crypto.randomUUID(), title, body };
    this.documents.push(doc);
    return doc;
  }

  async remove(id: string): Promise<void> {
    this.documents = this.documents.filter((d) => d.id !== id);
  }

  async query(query: string, k = 3): Promise<ScoredDocument[]> {
    if (this.documents.length === 0) return [];
    const qv = await this.embedder.embed(query);
    const scored = await Promise.all(
      this.documents.map(async (document) => {
        const dv = await this.embedder.embed(document.body);
        return { document, score: cosine(qv, dv) };
      }),
    );
    return scored.sort((a, b) => b.score - a.score).slice(0, k);
  }
}
