import { useState } from "react";
import { ChevronDown, Terminal } from "lucide-react";
import { isErrorLine, LOG_LABEL, type LogBlock as Block } from "../lib/logdetect";
import { CopyButton } from "./CopyButton";

const COLLAPSED_LINES = 8;
export function LogBlock({ block }: { block: Block }) {
  const [expanded, setExpanded] = useState(false);
  const lines = block.text.split("\n");
  const long = lines.length > COLLAPSED_LINES;
  return <section className="sf-log" aria-label={LOG_LABEL[block.kind]}>
    <header><Terminal size={14} /><strong>{block.language || LOG_LABEL[block.kind]}</strong><span>{block.lines} {block.lines === 1 ? "line" : "lines"}</span><CopyButton value={block.text} label="Copy log block" /></header>
    <pre tabIndex={0}><code>{(long && !expanded ? lines.slice(0, COLLAPSED_LINES) : lines).map((line, i) => <span key={i} className={isErrorLine(line) ? "sf-log-error" : ""}><i aria-hidden>{i + 1}</i>{line || " "}</span>)}</code></pre>
    {long && <button className="sf-log-toggle" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}><ChevronDown size={14} />{expanded ? "Collapse" : `Show all ${block.lines} lines`}</button>}
  </section>;
}
