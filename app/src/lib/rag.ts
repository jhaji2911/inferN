// Local procedure retrieval. This MVP uses TF-IDF + cosine similarity (no network,
// no fabricated embedding model). The document store persists in localStorage on
// desktop and mobile WebViews. The interface can later be replaced by a compact
// on-device embedding model without changing the screen contract.

export interface Document {
  id: string;
  title: string;
  body: string;
  updatedAt: number;
}

export interface ScoredDocument {
  document: Document;
  score: number;
}

const STOP = new Set([
  "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "in", "is", "it",
  "of", "on", "or", "that", "the", "this", "to", "was", "were", "what", "when", "with",
]);

function tokens(text: string): string[] {
  return text
    .toLocaleLowerCase()
    .normalize("NFKD")
    .replace(/[^\p{L}\p{N}\s]/gu, " ")
    .split(/\s+/)
    .filter((word) => word.length > 1 && !STOP.has(word));
}

function cosine(a: Map<string, number>, b: Map<string, number>): number {
  let dot = 0;
  let normA = 0;
  let normB = 0;
  for (const value of a.values()) normA += value * value;
  for (const value of b.values()) normB += value * value;
  for (const [term, value] of a) dot += value * (b.get(term) ?? 0);
  return normA && normB ? dot / (Math.sqrt(normA) * Math.sqrt(normB)) : 0;
}

function tfidf(allTokens: string[][]): Map<string, number>[] {
  const documentFrequency = new Map<string, number>();
  for (const words of allTokens) {
    for (const term of new Set(words)) {
      documentFrequency.set(term, (documentFrequency.get(term) ?? 0) + 1);
    }
  }
  const count = Math.max(1, allTokens.length);
  return allTokens.map((words) => {
    const frequencies = new Map<string, number>();
    for (const term of words) frequencies.set(term, (frequencies.get(term) ?? 0) + 1);
    const vector = new Map<string, number>();
    for (const [term, frequency] of frequencies) {
      const idf = Math.log(1 + count / (1 + (documentFrequency.get(term) ?? 0)));
      vector.set(term, (1 + Math.log(frequency)) * idf);
    }
    return vector;
  });
}

export class RetrievalStore {
  private documents: Document[] = [];

  constructor(private readonly storageKey = "aetherion-procedures-v1") {
    try {
      const parsed = JSON.parse(localStorage.getItem(storageKey) ?? "[]");
      if (Array.isArray(parsed)) this.documents = parsed;
    } catch {
      this.documents = [];
    }
  }

  list(): Document[] {
    return [...this.documents];
  }

  private persist(): void {
    localStorage.setItem(this.storageKey, JSON.stringify(this.documents));
  }

  add(title: string, body: string): Document {
    const document = { id: crypto.randomUUID(), title, body, updatedAt: Date.now() };
    this.documents = [...this.documents, document];
    this.persist();
    return document;
  }

  remove(id: string): void {
    this.documents = this.documents.filter((document) => document.id !== id);
    this.persist();
  }

  search(query: string, limit = 4): ScoredDocument[] {
    if (!query.trim() || this.documents.length === 0) return [];
    const queryTokens = tokens(query);
    const documentTokens = this.documents.map((document) => tokens(`${document.title} ${document.body}`));
    const vectors = tfidf([...documentTokens, queryTokens]);
    const queryVector = vectors[vectors.length - 1];
    return this.documents
      .map((document, index) => ({ document, score: cosine(queryVector, vectors[index]) }))
      .filter((item) => item.score > 0)
      .sort((left, right) => right.score - left.score)
      .slice(0, limit);
  }
}

const DEFAULT_PROCEDURES: Array<Pick<Document, "title" | "body">> = [
  {
    title: "Cold-chain high temperature",
    body: "If a refrigerated zone exceeds 4.0 °C, notify the operator and schedule an inspection of the compressor and door seals.",
  },
  {
    title: "Irrigation pressure drop",
    body: "A sustained pressure drop below 30 kPa across an irrigation line indicates a leak or blocked filter; close the zone valve and inspect.",
  },
];

let sharedStore: RetrievalStore | undefined;

/** The app-wide local procedure store; seed safe demo procedures on first launch. */
export function getProcedureStore(): RetrievalStore {
  if (!sharedStore) {
    sharedStore = new RetrievalStore();
    if (sharedStore.list().length === 0) {
      for (const procedure of DEFAULT_PROCEDURES) {
        sharedStore.add(procedure.title, procedure.body);
      }
    }
  }
  return sharedStore;
}
