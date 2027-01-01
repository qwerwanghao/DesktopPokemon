import { Fragment, useEffect, useMemo, useRef, useState, type ReactNode } from "react";

export type CodeTokenType =
  | "plain"
  | "keyword"
  | "string"
  | "comment"
  | "number"
  | "type"
  | "property"
  | "operator"
  | "tag"
  | "attr"
  | "punctuation";

export interface CodeToken {
  type: CodeTokenType;
  text: string;
}

export type MarkdownBlock =
  | { type: "heading"; level: 1 | 2 | 3 | 4 | 5 | 6; text: string }
  | { type: "paragraph"; lines: string[] }
  | { type: "code"; lang: string; code: string; closed: boolean }
  | { type: "blockquote"; blocks: MarkdownBlock[] }
  | { type: "hr" }
  | {
      type: "list";
      ordered: boolean;
      start: number;
      items: { text: string; checked?: boolean; children: MarkdownBlock[] }[];
    }
  | {
      type: "table";
      headers: string[];
      alignments: ("left" | "center" | "right" | null)[];
      rows: string[][];
    };

const SAFE_PROTOCOLS = new Set(["http:", "https:", "mailto:"]);
const MAX_PARSE_DEPTH = 6;

export function sanitizeMarkdownUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  for (let i = 0; i < trimmed.length; i++) {
    const code = trimmed.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return null;
  }
  if (trimmed.startsWith("//")) return null;
  try {
    const parsed = new URL(trimmed);
    if (!SAFE_PROTOCOLS.has(parsed.protocol)) return null;
    return parsed.href;
  } catch {
    return null;
  }
}

type LangFamily = "rust" | "js" | "python" | "shell" | "json" | "toml" | "sql" | "css" | "html" | "plain";

const LANG_ALIASES: Record<string, LangFamily> = {
  rust: "rust",
  rs: "rust",
  ts: "js",
  tsx: "js",
  js: "js",
  jsx: "js",
  typescript: "js",
  javascript: "js",
  mjs: "js",
  cjs: "js",
  py: "python",
  python: "python",
  sh: "shell",
  bash: "shell",
  zsh: "shell",
  shell: "shell",
  powershell: "shell",
  ps1: "shell",
  pwsh: "shell",
  json: "json",
  jsonc: "json",
  toml: "toml",
  sql: "sql",
  css: "css",
  scss: "css",
  html: "html",
  htm: "html",
  xml: "html",
  svg: "html",
};

const KEYWORDS: Partial<Record<LangFamily, Set<string>>> = {
  rust: new Set([
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe",
    "use", "where", "while",
  ]),
  js: new Set([
    "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger",
    "default", "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for",
    "from", "function", "get", "if", "implements", "import", "in", "instanceof", "interface", "let",
    "new", "null", "of", "package", "private", "protected", "public", "readonly", "return", "set",
    "static", "super", "switch", "this", "throw", "true", "try", "type", "typeof", "undefined",
    "var", "void", "while", "with", "yield",
  ]),
  python: new Set([
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "False", "finally", "for", "from", "global", "if", "import", "in", "is",
    "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True", "try", "while",
    "with", "yield",
  ]),
  shell: new Set([
    "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case", "esac",
    "function", "return", "exit", "export", "local", "readonly", "echo", "cd", "true", "false",
    "param", "foreach", "switch", "try", "catch", "finally",
  ]),
  json: new Set(["true", "false", "null"]),
  toml: new Set(["true", "false"]),
  sql: new Set([
    "select", "from", "where", "insert", "into", "values", "update", "set", "delete", "create",
    "table", "alter", "drop", "index", "primary", "key", "foreign", "references", "not", "null",
    "default", "unique", "join", "inner", "left", "right", "full", "outer", "on", "as", "and", "or",
    "order", "by", "group", "having", "limit", "offset", "asc", "desc", "distinct", "union", "all",
    "exists", "in", "is", "like", "between", "case", "when", "then", "else", "end", "begin",
    "commit", "rollback", "pragma", "if", "true", "false", "count", "sum", "avg", "min", "max",
    "coalesce", "integer", "text", "real", "blob",
  ]),
};

function isIdentStart(ch: string): boolean {
  return (ch >= "a" && ch <= "z") || (ch >= "A" && ch <= "Z") || ch === "_";
}

function isIdentPart(ch: string): boolean {
  return isIdentStart(ch) || (ch >= "0" && ch <= "9") || ch === "-";
}

function isWordPart(ch: string): boolean {
  return isIdentStart(ch) || (ch >= "0" && ch <= "9");
}

function isDigit(ch: string): boolean {
  return ch >= "0" && ch <= "9";
}

function pushToken(tokens: CodeToken[], type: CodeTokenType, text: string) {
  if (!text) return;
  const last = tokens[tokens.length - 1];
  if (last && last.type === type) {
    last.text += text;
  } else {
    tokens.push({ type, text });
  }
}

function readQuoted(code: string, start: number, quote: string): number {
  let i = start + 1;
  while (i < code.length) {
    if (code[i] === "\\" && i + 1 < code.length) {
      i += 2;
      continue;
    }
    if (code[i] === quote) return i + 1;
    i++;
  }
  return code.length;
}

function readTripleQuoted(code: string, start: number, quote: string): number {
  const delim = quote.repeat(3);
  let i = start + 3;
  while (i < code.length) {
    if (code[i] === "\\" && i + 1 < code.length) {
      i += 2;
      continue;
    }
    if (code.startsWith(delim, i)) return i + 3;
    i++;
  }
  return code.length;
}

function readLineComment(code: string, start: number): number {
  const nl = code.indexOf("\n", start);
  return nl === -1 ? code.length : nl;
}

function readBlockComment(code: string, start: number, endDelim: string): number {
  const end = code.indexOf(endDelim, start + 2);
  return end === -1 ? code.length : end + endDelim.length;
}

function readNumber(code: string, start: number): number {
  let i = start;
  if (code[i] === "0" && (code[i + 1] === "x" || code[i + 1] === "X" || code[i + 1] === "b" || code[i + 1] === "o")) {
    i += 2;
    while (i < code.length && /[0-9a-fA-F_]/.test(code[i])) i++;
    return i;
  }
  while (i < code.length && (isDigit(code[i]) || code[i] === "_")) i++;
  if (code[i] === "." && isDigit(code[i + 1] ?? "")) {
    i++;
    while (i < code.length && (isDigit(code[i]) || code[i] === "_")) i++;
  }
  if (code[i] === "e" || code[i] === "E") {
    let j = i + 1;
    if (code[j] === "+" || code[j] === "-") j++;
    if (isDigit(code[j] ?? "")) {
      i = j;
      while (i < code.length && isDigit(code[i])) i++;
    }
  }
  return i;
}

function skipWs(code: string, start: number): number {
  let i = start;
  while (i < code.length && (code[i] === " " || code[i] === "\t")) i++;
  return i;
}

function normalizeLanguage(language: string): string {
  const first = language.trim().toLowerCase().split(/\s+/)[0] ?? "";
  return first.replace(/[^a-z0-9+#-]/g, "");
}

function tokenizeHtml(code: string): CodeToken[] {
  const tokens: CodeToken[] = [];
  let i = 0;
  while (i < code.length) {
    if (code.startsWith("<!--", i)) {
      const end = code.indexOf("-->", i + 4);
      const next = end === -1 ? code.length : end + 3;
      pushToken(tokens, "comment", code.slice(i, next));
      i = next;
      continue;
    }
    if (code[i] === "<") {
      pushToken(tokens, "punctuation", "<");
      i++;
      if (code[i] === "/" || code[i] === "!" || code[i] === "?") {
        pushToken(tokens, "punctuation", code[i]);
        i++;
      }
      const nameStart = i;
      while (i < code.length && isIdentPart(code[i])) i++;
      if (i > nameStart) pushToken(tokens, "tag", code.slice(nameStart, i));
      while (i < code.length && code[i] !== ">") {
        const ch = code[i];
        if (ch === "/" && code[i + 1] === ">") {
          pushToken(tokens, "punctuation", "/>");
          i += 2;
          break;
        }
        if (ch === '"' || ch === "'") {
          const next = readQuoted(code, i, ch);
          pushToken(tokens, "string", code.slice(i, next));
          i = next;
        } else if (ch === "=") {
          pushToken(tokens, "punctuation", "=");
          i++;
        } else if (isIdentStart(ch)) {
          const attrStart = i;
          while (i < code.length && (isIdentPart(code[i]) || code[i] === ":")) i++;
          pushToken(tokens, "attr", code.slice(attrStart, i));
        } else {
          pushToken(tokens, "plain", ch);
          i++;
        }
      }
      if (code[i] === ">") {
        pushToken(tokens, "punctuation", ">");
        i++;
      }
      continue;
    }
    const nextTag = code.indexOf("<", i);
    const end = nextTag === -1 ? code.length : nextTag;
    pushToken(tokens, "plain", code.slice(i, end));
    i = end;
  }
  return tokens;
}

export function tokenizeCode(code: string, language: string): CodeToken[] {
  const family = LANG_ALIASES[normalizeLanguage(language)] ?? "plain";
  if (!code) return [];
  if (family === "plain") return [{ type: "plain", text: code }];
  if (family === "html") return tokenizeHtml(code);

  const tokens: CodeToken[] = [];
  const kw = KEYWORDS[family];
  let i = 0;

  while (i < code.length) {
    const ch = code[i];
    const next = code[i + 1] ?? "";

    // Comments
    if ((family === "rust" || family === "js" || family === "json") && ch === "/" && next === "/") {
      const end = readLineComment(code, i);
      pushToken(tokens, "comment", code.slice(i, end));
      i = end;
      continue;
    }
    if (
      (family === "rust" || family === "js" || family === "sql" || family === "css" || family === "json") &&
      ch === "/" &&
      next === "*"
    ) {
      const end = readBlockComment(code, i, "*/");
      pushToken(tokens, "comment", code.slice(i, end));
      i = end;
      continue;
    }
    if ((family === "python" || family === "shell" || family === "toml") && ch === "#") {
      const end = readLineComment(code, i);
      pushToken(tokens, "comment", code.slice(i, end));
      i = end;
      continue;
    }
    if (family === "sql" && ch === "-" && next === "-") {
      const end = readLineComment(code, i);
      pushToken(tokens, "comment", code.slice(i, end));
      i = end;
      continue;
    }

    // Rust raw strings r#"..."#
    if (family === "rust" && ch === "r" && (next === '"' || next === "#")) {
      let hashes = 0;
      let j = i + 1;
      while (code[j] === "#") {
        hashes++;
        j++;
      }
      if (code[j] === '"') {
        const closing = '"' + "#".repeat(hashes);
        const end = code.indexOf(closing, j + 1);
        const stop = end === -1 ? code.length : end + closing.length;
        pushToken(tokens, "string", code.slice(i, stop));
        i = stop;
        continue;
      }
    }

    // Triple-quoted strings for Python / TOML
    if ((family === "python" || family === "toml") && (ch === '"' || ch === "'") && code.startsWith(ch.repeat(3), i)) {
      const end = readTripleQuoted(code, i, ch);
      pushToken(tokens, "string", code.slice(i, end));
      i = end;
      continue;
    }

    // Rust lifetimes vs char literals
    if (family === "rust" && ch === "'") {
      if (isIdentStart(next) && code[i + 2] !== "'") {
        let j = i + 2;
        while (j < code.length && isWordPart(code[j])) j++;
        pushToken(tokens, "type", code.slice(i, j));
        i = j;
        continue;
      }
      const end = readQuoted(code, i, "'");
      pushToken(tokens, "string", code.slice(i, end));
      i = end;
      continue;
    }

    // Strings
    if (ch === '"' || ch === "'" || (family === "js" && ch === "`")) {
      const end = readQuoted(code, i, ch);
      const raw = code.slice(i, end);
      if (family === "json" && ch === '"' && code[skipWs(code, end)] === ":") {
        pushToken(tokens, "property", raw);
      } else {
        pushToken(tokens, "string", raw);
      }
      i = end;
      continue;
    }

    // TOML section headers & attributes
    if (family === "toml" && ch === "[" && (i === 0 || code[i - 1] === "\n")) {
      const close = code.indexOf("]", i + 1);
      const nl = code.indexOf("\n", i + 1);
      if (close !== -1 && (nl === -1 || close < nl)) {
        const stop = code[close + 1] === "]" ? close + 2 : close + 1;
        pushToken(tokens, "type", code.slice(i, stop));
        i = stop;
        continue;
      }
    }

    // Shell variables & CSS at-rules / Python decorators
    if (family === "shell" && ch === "$") {
      let j = i + 1;
      if (code[j] === "{") {
        const close = code.indexOf("}", j + 1);
        j = close === -1 ? code.length : close + 1;
      } else {
        while (j < code.length && (isWordPart(code[j]) || code[j] === ":")) j++;
      }
      if (j > i + 1) {
        pushToken(tokens, "property", code.slice(i, j));
        i = j;
        continue;
      }
    }
    if ((family === "python" || family === "css") && ch === "@") {
      let j = i + 1;
      while (j < code.length && (isIdentPart(code[j]) || code[j] === ".")) j++;
      if (j > i + 1) {
        pushToken(tokens, "attr", code.slice(i, j));
        i = j;
        continue;
      }
    }

    // CSS hex colors
    if (family === "css" && ch === "#") {
      let j = i + 1;
      while (j < code.length && /[0-9a-fA-F]/.test(code[j])) j++;
      if (j > i + 1) {
        pushToken(tokens, "number", code.slice(i, j));
        i = j;
        continue;
      }
    }

    // Numbers
    if (isDigit(ch)) {
      let end = readNumber(code, i);
      if (family === "css") {
        let j = end;
        while (j < code.length && /[a-zA-Z%]/.test(code[j])) j++;
        end = j;
      }
      pushToken(tokens, "number", code.slice(i, end));
      i = end;
      continue;
    }

    // Identifiers & keywords
    if (isIdentStart(ch)) {
      let j = i + 1;
      const allowHyphen = family === "css" || family === "toml";
      while (j < code.length && (allowHyphen ? isIdentPart(code[j]) : isWordPart(code[j]))) j++;
      const word = code.slice(i, j);
      if (family === "sql") {
        pushToken(tokens, kw?.has(word.toLowerCase()) ? "keyword" : "plain", word);
      } else if (family === "css" && code[skipWs(code, j)] === ":") {
        pushToken(tokens, "property", word);
      } else if (family === "toml" && code[skipWs(code, j)] === "=") {
        pushToken(tokens, "property", word);
      } else if (kw?.has(word)) {
        pushToken(tokens, "keyword", word);
      } else if (family === "rust" && code[j] === "!") {
        pushToken(tokens, "attr", word + "!");
        j++;
      } else if ((family === "rust" || family === "js" || family === "python") && /^[A-Z][a-zA-Z0-9_]*$/.test(word)) {
        pushToken(tokens, "type", word);
      } else {
        pushToken(tokens, "plain", word);
      }
      i = j;
      continue;
    }

    if ("{}[]().,;:".includes(ch)) {
      pushToken(tokens, "punctuation", ch);
      i++;
      continue;
    }
    if ("=+-*/%<>!&|?~^".includes(ch)) {
      pushToken(tokens, "operator", ch);
      i++;
      continue;
    }

    pushToken(tokens, "plain", ch);
    i++;
  }
  return tokens;
}

function splitTableRow(line: string): string[] {
  let trimmed = line.trim();
  if (trimmed.startsWith("|")) trimmed = trimmed.slice(1);
  if (trimmed.endsWith("|") && !trimmed.endsWith("\\|")) trimmed = trimmed.slice(0, -1);
  const cells: string[] = [];
  let current = "";
  for (let i = 0; i < trimmed.length; i++) {
    if (trimmed[i] === "\\" && trimmed[i + 1] === "|") {
      current += "|";
      i++;
    } else if (trimmed[i] === "|") {
      cells.push(current.trim());
      current = "";
    } else {
      current += trimmed[i];
    }
  }
  cells.push(current.trim());
  return cells;
}

function parseTableSeparator(line: string): ("left" | "center" | "right" | null)[] | null {
  if (!line.includes("|")) return null;
  const cells = splitTableRow(line);
  if (cells.length === 0) return null;
  const alignments: ("left" | "center" | "right" | null)[] = [];
  for (const cell of cells) {
    if (!/^:?-{3,}:?$/.test(cell)) return null;
    if (cell.startsWith(":") && cell.endsWith(":")) alignments.push("center");
    else if (cell.endsWith(":")) alignments.push("right");
    else if (cell.startsWith(":")) alignments.push("left");
    else alignments.push(null);
  }
  return alignments;
}

function matchFenceOpen(line: string): { char: string; length: number; lang: string } | null {
  const m = line.match(/^[ ]{0,3}(`{3,}|~{3,})(.*)$/);
  if (!m) return null;
  const char = m[1][0];
  const info = m[2].trim();
  if (char === "`" && info.includes("`")) return null;
  return { char, length: m[1].length, lang: info.split(/\s+/)[0] ?? "" };
}

function isFenceClose(line: string, char: string, minLength: number): boolean {
  const m = line.match(/^[ ]{0,3}(`{3,}|~{3,})[ \t]*$/);
  if (!m) return false;
  return m[1][0] === char && m[1].length >= minLength;
}

function isHr(line: string): boolean {
  return /^[ ]{0,3}(?:(?:\*[ \t]*){3,}|(?:-[ \t]*){3,}|(?:_[ \t]*){3,})$/.test(line);
}

function matchListMarker(line: string): { ordered: boolean; start: number; indent: number; text: string } | null {
  const ul = line.match(/^([ ]{0,3})[-*+][ \t]+(.*)$/);
  if (ul) return { ordered: false, start: 1, indent: ul[1].length, text: ul[2] };
  const ol = line.match(/^([ ]{0,3})(\d{1,9})[.)][ \t]+(.*)$/);
  if (ol) return { ordered: true, start: Number(ol[2]), indent: ol[1].length, text: ol[3] };
  return null;
}

export function parseMarkdownBlocks(markdown: string, depth = 0): MarkdownBlock[] {
  const lines = markdown.replace(/\r\n?/g, "\n").split("\n");
  const blocks: MarkdownBlock[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    if (!line.trim()) {
      i++;
      continue;
    }

    // Fenced code block (handles unclosed fences cleanly during streaming)
    const fence = matchFenceOpen(line);
    if (fence) {
      const body: string[] = [];
      i++;
      let closed = false;
      while (i < lines.length) {
        if (isFenceClose(lines[i], fence.char, fence.length)) {
          closed = true;
          i++;
          break;
        }
        body.push(lines[i]);
        i++;
      }
      blocks.push({ type: "code", lang: fence.lang, code: body.join("\n"), closed });
      continue;
    }

    // ATX heading (CommonMark: closing hashes require preceding whitespace)
    const heading = line.match(/^[ ]{0,3}(#{1,6})(?:[ \t]+(.*))?[ \t]*$/);
    if (heading) {
      const level = heading[1].length as 1 | 2 | 3 | 4 | 5 | 6;
      const raw = (heading[2] ?? "").replace(/[ \t]+$/, "");
      const text = /^#+$/.test(raw) ? "" : raw.replace(/[ \t]+#+$/, "").trim();
      blocks.push({ type: "heading", level, text });
      i++;
      continue;
    }

    // Horizontal rule
    if (isHr(line)) {
      blocks.push({ type: "hr" });
      i++;
      continue;
    }

    // GFM table
    if (line.includes("|") && i + 1 < lines.length) {
      const alignments = parseTableSeparator(lines[i + 1]);
      if (alignments) {
        const headers = splitTableRow(line);
        const rows: string[][] = [];
        i += 2;
        while (i < lines.length && lines[i].trim() && lines[i].includes("|")) {
          const row = splitTableRow(lines[i]);
          while (row.length < headers.length) row.push("");
          rows.push(row.slice(0, headers.length));
          i++;
        }
        blocks.push({ type: "table", headers, alignments, rows });
        continue;
      }
    }

    // Blockquote
    if (/^[ ]{0,3}>/.test(line)) {
      const quoteLines: string[] = [];
      while (i < lines.length && /^[ ]{0,3}>/.test(lines[i])) {
        quoteLines.push(lines[i].replace(/^[ ]{0,3}>[ ]?/, ""));
        i++;
      }
      const inner =
        depth < MAX_PARSE_DEPTH
          ? parseMarkdownBlocks(quoteLines.join("\n"), depth + 1)
          : [{ type: "paragraph" as const, lines: quoteLines }];
      blocks.push({ type: "blockquote", blocks: inner });
      continue;
    }

    // List
    const marker = matchListMarker(line);
    if (marker) {
      const ordered = marker.ordered;
      const start = marker.start;
      const items: { text: string; checked?: boolean; children: MarkdownBlock[] }[] = [];
      while (i < lines.length) {
        const m = matchListMarker(lines[i]);
        if (!m || m.ordered !== ordered) break;
        let itemText = m.text;
        let checked: boolean | undefined;
        const task = itemText.match(/^\[([ xX])\][ \t]+(.*)$/);
        if (task) {
          checked = task[1].toLowerCase() === "x";
          itemText = task[2];
        }
        i++;
        const nestedLines: string[] = [];
        while (i < lines.length) {
          const nextLine = lines[i];
          if (!nextLine.trim()) break;
          const nextMarker = matchListMarker(nextLine);
          if (nextMarker && nextMarker.indent <= m.indent) break;
          const indentMatch = nextLine.match(/^([ ]{2,}|\t)(.*)$/);
          if (indentMatch) {
            nestedLines.push(indentMatch[2]);
            i++;
            continue;
          }
          if (nextMarker || matchFenceOpen(nextLine) || isHr(nextLine) || /^[ ]{0,3}>/.test(nextLine)) {
            break;
          }
          itemText += "\n" + nextLine.trim();
          i++;
        }
        const children =
          nestedLines.length > 0 && depth < MAX_PARSE_DEPTH
            ? parseMarkdownBlocks(nestedLines.join("\n"), depth + 1)
            : [];
        items.push({ text: itemText, checked, children });
      }
      blocks.push({ type: "list", ordered, start, items });
      continue;
    }

    // Paragraph
    const paraLines: string[] = [line];
    i++;
    while (i < lines.length) {
      const nextLine = lines[i];
      if (!nextLine.trim()) break;
      if (
        matchFenceOpen(nextLine) ||
        /^[ ]{0,3}#{1,6}[ \t]/.test(nextLine) ||
        isHr(nextLine) ||
        /^[ ]{0,3}>/.test(nextLine) ||
        matchListMarker(nextLine) ||
        (nextLine.includes("|") && i + 1 < lines.length && parseTableSeparator(lines[i + 1]) !== null)
      ) {
        break;
      }
      paraLines.push(nextLine);
      i++;
    }
    blocks.push({ type: "paragraph", lines: paraLines });
  }

  return blocks;
}

function findLinkEnd(text: string, start: number): { label: string; url: string; nextIndex: number } | null {
  if (text[start] !== "[") return null;
  let bracketDepth = 0;
  let labelEnd = -1;
  for (let i = start; i < text.length; i++) {
    if (text[i] === "\\" && i + 1 < text.length) {
      i++;
      continue;
    }
    if (text[i] === "[") bracketDepth++;
    else if (text[i] === "]") {
      bracketDepth--;
      if (bracketDepth === 0) {
        labelEnd = i;
        break;
      }
    }
  }
  if (labelEnd === -1 || text[labelEnd + 1] !== "(") return null;
  let parenDepth = 0;
  for (let i = labelEnd + 1; i < text.length; i++) {
    if (text[i] === "\\" && i + 1 < text.length) {
      i++;
      continue;
    }
    if (text[i] === "(") parenDepth++;
    else if (text[i] === ")") {
      parenDepth--;
      if (parenDepth === 0) {
        return {
          label: text.slice(start + 1, labelEnd),
          url: text.slice(labelEnd + 2, i),
          nextIndex: i + 1,
        };
      }
    }
  }
  return null;
}

function renderInline(text: string, keyPrefix: string, depth = 0): ReactNode[] {
  if (!text) return [];
  if (depth > MAX_PARSE_DEPTH) return [text];

  const out: ReactNode[] = [];
  let buffer = "";
  let i = 0;
  let nodeIdx = 0;

  const flush = () => {
    if (buffer) {
      out.push(buffer);
      buffer = "";
    }
  };

  while (i < text.length) {
    const ch = text[i];

    // Hard line break inserted by paragraph / list item continuation
    if (ch === "\n") {
      flush();
      out.push(<br key={`${keyPrefix}-br-${nodeIdx++}`} />);
      i++;
      continue;
    }

    // Backslash escape
    if (ch === "\\" && i + 1 < text.length && /[\\`*_{}[\]()#+\-.!|~>]/.test(text[i + 1])) {
      buffer += text[i + 1];
      i += 2;
      continue;
    }

    // Inline code span (supports multi-backtick fences)
    if (ch === "`") {
      let tickLen = 1;
      while (text[i + tickLen] === "`") tickLen++;
      const fence = "`".repeat(tickLen);
      const close = text.indexOf(fence, i + tickLen);
      if (close !== -1) {
        flush();
        let code = text.slice(i + tickLen, close);
        if (code.length >= 2 && code.startsWith(" ") && code.endsWith(" ") && code.trim().length > 0) {
          code = code.slice(1, -1);
        }
        out.push(
          <code key={`${keyPrefix}-code-${nodeIdx++}`} className="md-inline-code">
            {code}
          </code>,
        );
        i = close + tickLen;
        continue;
      }
      buffer += fence;
      i += tickLen;
      continue;
    }

    // Link [label](url)
    if (ch === "[") {
      const link = findLinkEnd(text, i);
      if (link) {
        flush();
        const safeUrl = sanitizeMarkdownUrl(link.url);
        const labelNodes = renderInline(link.label, `${keyPrefix}-l-${nodeIdx}`, depth + 1);
        if (safeUrl) {
          out.push(
            <a
              key={`${keyPrefix}-a-${nodeIdx++}`}
              className="md-link"
              href={safeUrl}
              target="_blank"
              rel="noopener noreferrer"
            >
              {labelNodes}
            </a>,
          );
        } else {
          out.push(<Fragment key={`${keyPrefix}-t-${nodeIdx++}`}>{labelNodes}</Fragment>);
        }
        i = link.nextIndex;
        continue;
      }
    }

    // Bold + italic ***...***
    if (text.startsWith("***", i)) {
      const close = text.indexOf("***", i + 3);
      if (close > i + 3) {
        flush();
        out.push(
          <strong key={`${keyPrefix}-bi-${nodeIdx++}`}>
            <em>{renderInline(text.slice(i + 3, close), `${keyPrefix}-bi-${nodeIdx}`, depth + 1)}</em>
          </strong>,
        );
        i = close + 3;
        continue;
      }
    }

    // Bold **...** or __...__
    if (text.startsWith("**", i) || text.startsWith("__", i)) {
      const delim = text.slice(i, i + 2);
      const close = text.indexOf(delim, i + 2);
      if (close > i + 2) {
        flush();
        out.push(
          <strong key={`${keyPrefix}-b-${nodeIdx++}`}>
            {renderInline(text.slice(i + 2, close), `${keyPrefix}-b-${nodeIdx}`, depth + 1)}
          </strong>,
        );
        i = close + 2;
        continue;
      }
    }

    // Strikethrough ~~...~~
    if (text.startsWith("~~", i)) {
      const close = text.indexOf("~~", i + 2);
      if (close > i + 2) {
        flush();
        out.push(
          <del key={`${keyPrefix}-s-${nodeIdx++}`}>
            {renderInline(text.slice(i + 2, close), `${keyPrefix}-s-${nodeIdx}`, depth + 1)}
          </del>,
        );
        i = close + 2;
        continue;
      }
    }

    // Italic *...* or _..._
    if ((ch === "*" || ch === "_") && text[i + 1] && text[i + 1] !== " " && text[i + 1] !== ch) {
      const prev = i > 0 ? text[i - 1] : " ";
      const validStart = ch === "*" || /[\s([{"'“‘—-]/.test(prev);
      if (validStart) {
        const close = text.indexOf(ch, i + 1);
        if (close > i + 1 && text[close - 1] !== " ") {
          const after = close + 1 < text.length ? text[close + 1] : " ";
          const validEnd = ch === "*" || /[\s)\]}.,!?;:"'”’—-]/.test(after);
          if (validEnd) {
            flush();
            out.push(
              <em key={`${keyPrefix}-i-${nodeIdx++}`}>
                {renderInline(text.slice(i + 1, close), `${keyPrefix}-i-${nodeIdx}`, depth + 1)}
              </em>,
            );
            i = close + 1;
            continue;
          }
        }
      }
    }

    buffer += ch;
    i++;
  }

  flush();
  return out;
}

export function CopyButton({
  text,
  label = "复制",
  copiedLabel = "已复制",
  className = "",
  ariaLabel,
}: {
  text: string;
  label?: string;
  copiedLabel?: string;
  className?: string;
  ariaLabel?: string;
}) {
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle");
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    return () => {
      if (timer.current !== null) clearTimeout(timer.current);
    };
  }, []);

  async function handleCopy() {
    let ok = false;
    try {
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
        ok = true;
      } else if (typeof document !== "undefined") {
        const el = document.createElement("textarea");
        el.value = text;
        el.setAttribute("readonly", "");
        el.style.position = "fixed";
        el.style.opacity = "0";
        document.body.appendChild(el);
        el.select();
        ok = document.execCommand("copy");
        document.body.removeChild(el);
      }
    } catch {
      ok = false;
    }
    setState(ok ? "copied" : "failed");
    if (timer.current !== null) clearTimeout(timer.current);
    timer.current = setTimeout(() => setState("idle"), 1800);
  }

  const displayText = state === "copied" ? copiedLabel : state === "failed" ? "复制失败" : label;

  return (
    <button
      type="button"
      className={className ? `md-copy-btn ${className}` : "md-copy-btn"}
      data-copied={state === "copied" ? "true" : undefined}
      aria-label={ariaLabel ?? label}
      onClick={() => void handleCopy()}
    >
      {displayText}
    </button>
  );
}

export function CodeBlock({
  code,
  lang,
  streaming = false,
}: {
  code: string;
  lang: string;
  streaming?: boolean;
}) {
  const normalized = normalizeLanguage(lang);
  const tokens = useMemo(() => tokenizeCode(code, normalized), [code, normalized]);

  return (
    <div className="md-code-block">
      <div className="md-code-bar">
        <span className="md-code-lang">
          {normalized || "text"}
          {streaming && <span className="md-code-streaming"> · 生成中</span>}
        </span>
        <CopyButton text={code} label="复制代码" copiedLabel="已复制" />
      </div>
      <pre className="md-pre">
        <code>
          {tokens.map((tok, idx) =>
            tok.type === "plain" ? (
              <Fragment key={idx}>{tok.text}</Fragment>
            ) : (
              <span key={idx} className={`md-tok md-tok-${tok.type}`}>
                {tok.text}
              </span>
            ),
          )}
        </code>
      </pre>
    </div>
  );
}

function renderBlocks(blocks: readonly MarkdownBlock[], streaming: boolean, keyPrefix: string): ReactNode[] {
  return blocks.map((block, index) => {
    const key = `${keyPrefix}-${index}`;
    switch (block.type) {
      case "heading": {
        const children = renderInline(block.text, key);
        const cls = `md-heading md-h${block.level}`;
        if (block.level === 1) return <h1 key={key} className={cls}>{children}</h1>;
        if (block.level === 2) return <h2 key={key} className={cls}>{children}</h2>;
        if (block.level === 3) return <h3 key={key} className={cls}>{children}</h3>;
        if (block.level === 4) return <h4 key={key} className={cls}>{children}</h4>;
        if (block.level === 5) return <h5 key={key} className={cls}>{children}</h5>;
        return <h6 key={key} className={cls}>{children}</h6>;
      }
      case "paragraph":
        return (
          <p key={key} className="md-p">
            {renderInline(block.lines.join("\n"), key)}
          </p>
        );
      case "code":
        return (
          <CodeBlock
            key={key}
            code={block.code}
            lang={block.lang}
            streaming={!block.closed && streaming}
          />
        );
      case "blockquote":
        return (
          <blockquote key={key} className="md-quote">
            {renderBlocks(block.blocks, streaming, `${key}-q`)}
          </blockquote>
        );
      case "hr":
        return <hr key={key} className="md-hr" />;
      case "list": {
        const items = block.items.map((item, idx) => (
          <li key={`${key}-li-${idx}`} className={item.checked !== undefined ? "md-task-item" : undefined}>
            {item.checked !== undefined && (
              <span
                className="md-task-mark"
                role="img"
                aria-label={item.checked ? "已完成" : "未完成"}
              >
                {item.checked ? "☑" : "☐"}
              </span>
            )}
            <span>{renderInline(item.text, `${key}-li-${idx}`)}</span>
            {item.children.length > 0 && renderBlocks(item.children, streaming, `${key}-sub-${idx}`)}
          </li>
        ));
        return block.ordered ? (
          <ol key={key} start={block.start !== 1 ? block.start : undefined} className="md-list md-ol">
            {items}
          </ol>
        ) : (
          <ul key={key} className="md-list md-ul">
            {items}
          </ul>
        );
      }
      case "table":
        return (
          <div key={key} className="md-table-wrap">
            <table className="md-table">
              <thead>
                <tr>
                  {block.headers.map((head, col) => (
                    <th
                      key={col}
                      style={block.alignments[col] ? { textAlign: block.alignments[col] ?? undefined } : undefined}
                    >
                      {renderInline(head, `${key}-th-${col}`)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {block.rows.map((row, rIdx) => (
                  <tr key={rIdx}>
                    {row.map((cell, cIdx) => (
                      <td
                        key={cIdx}
                        style={
                          block.alignments[cIdx] ? { textAlign: block.alignments[cIdx] ?? undefined } : undefined
                        }
                      >
                        {renderInline(cell, `${key}-td-${rIdx}-${cIdx}`)}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        );
    }
  });
}

export function MarkdownView({
  content,
  streaming = false,
  className = "",
}: {
  content: string;
  streaming?: boolean;
  className?: string;
}) {
  const blocks = useMemo(() => parseMarkdownBlocks(content), [content]);
  return (
    <div className={className ? `md-view ${className}` : "md-view"} data-streaming={streaming ? "true" : undefined}>
      {renderBlocks(blocks, streaming, "md")}
    </div>
  );
}
