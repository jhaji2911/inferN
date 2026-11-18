// A small, safe renderer for model answers: paragraphs, lists, headings, code
// fences, bold and inline code. It builds React nodes and never injects HTML.
import type { ReactNode } from "react";

function inline(text: string, key: string): ReactNode[] {
  const out: ReactNode[] = [];
  const pattern = /(\*\*[^*]+\*\*|`[^`]+`)/g;
  let last = 0;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(text))) {
    if (match.index > last) out.push(text.slice(last, match.index));
    const token = match[0];
    out.push(token.startsWith("`")
      ? <code key={`${key}-${match.index}`}>{token.slice(1, -1)}</code>
      : <strong key={`${key}-${match.index}`}>{token.slice(2, -2)}</strong>);
    last = match.index + token.length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

export function Markdown({ text }: { text: string }) {
  const blocks: ReactNode[] = [];
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  let paragraph: string[] = [];
  let list: { ordered: boolean; items: string[] } | null = null;
  let code: string[] | null = null;

  const flush = () => {
    const key = `b${blocks.length}`;
    if (paragraph.length) {
      blocks.push(<p key={key}>{inline(paragraph.join(" "), key)}</p>);
      paragraph = [];
    }
    if (list) {
      const items = list.items.map((item, index) => <li key={index}>{inline(item, `${key}-${index}`)}</li>);
      blocks.push(list.ordered ? <ol key={key}>{items}</ol> : <ul key={key}>{items}</ul>);
      list = null;
    }
  };

  for (const line of lines) {
    if (line.trimStart().startsWith("```")) {
      if (code) {
        blocks.push(<pre key={`b${blocks.length}`}><code>{code.join("\n")}</code></pre>);
        code = null;
      } else {
        flush();
        code = [];
      }
      continue;
    }
    if (code) {
      code.push(line);
      continue;
    }
    const bullet = /^\s*[-*•]\s+(.*)$/.exec(line);
    const numbered = /^\s*\d+[.)]\s+(.*)$/.exec(line);
    const heading = /^\s*#{1,6}\s+(.*)$/.exec(line);
    if (bullet || numbered) {
      const ordered = !bullet;
      if (paragraph.length || (list && list.ordered !== ordered)) flush();
      list ??= { ordered, items: [] };
      list.items.push((bullet ?? numbered)![1]);
    } else if (heading) {
      flush();
      blocks.push(<h3 key={`b${blocks.length}`}>{inline(heading[1], `h${blocks.length}`)}</h3>);
    } else if (!line.trim()) {
      flush();
    } else {
      if (list) flush();
      paragraph.push(line.trim());
    }
  }
  // An answer that is still streaming may end inside a code fence.
  if (code) blocks.push(<pre key={`b${blocks.length}`}><code>{code.join("\n")}</code></pre>);
  flush();
  return <div className="md">{blocks}</div>;
}
