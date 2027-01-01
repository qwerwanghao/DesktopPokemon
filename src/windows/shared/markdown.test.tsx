import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import {
  CodeBlock,
  CopyButton,
  MarkdownView,
  sanitizeMarkdownUrl,
  tokenizeCode,
} from "./markdown";

describe("sanitizeMarkdownUrl", () => {
  it("allows only http, https, and mailto URLs", () => {
    expect(sanitizeMarkdownUrl("https://example.com/a?b=1")).toBe("https://example.com/a?b=1");
    expect(sanitizeMarkdownUrl("http://localhost:8080/test")).toBe("http://localhost:8080/test");
    expect(sanitizeMarkdownUrl("mailto:user@example.com")).toBe("mailto:user@example.com");
  });

  it("blocks dangerous and non-allowlisted protocols", () => {
    for (const bad of [
      "javascript:alert(1)",
      "JAVASCRIPT:alert(1)",
      "vbscript:msgbox(1)",
      "data:text/html,<script>alert(1)</script>",
      "file:///etc/passwd",
      "ftp://example.com/file",
      "//evil.example/path",
      "/relative/path",
      "https://example.com/\nheader",
      "",
    ]) {
      expect(sanitizeMarkdownUrl(bad)).toBeNull();
    }
  });
});

describe("tokenizeCode", () => {
  it("highlights supported languages without dropping characters", () => {
    const samples: [string, string, string][] = [
      ["rust", 'pub fn greet(name: &\'static str) -> usize { // hi\n  println!("{} {}", r#"a"#, 42); }', "keyword"],
      ["tsx", 'const count: number = 12; // comment\nexport function App() { return "ok"; }', "keyword"],
      ["py", "@cache\ndef fib(n): # fast\n  return True if n < 2 else 1", "attr"],
      ["bash", 'export FOO="bar" # note\necho $FOO', "property"],
      ["ps1", '$env:PATH = "C:\\\\bin"\nif ($true) { echo 1 }', "property"],
      ["json", '{ "enabled": true, "count": 3 }', "property"],
      ["toml", '[gateway]\n# local\nport = 8080\nenabled = false', "type"],
      ["sql", "SELECT id FROM reminders WHERE enabled = 1 -- active", "keyword"],
      ["css", ".box { color: #1c222d; padding: 8px; /* pad */ }", "number"],
      ["html", '<!-- note --><div class="card">hi</div>', "tag"],
    ];

    for (const [lang, code, expectedType] of samples) {
      const tokens = tokenizeCode(code, lang);
      expect(tokens.map((t) => t.text).join("")).toBe(code);
      expect(tokens.some((t) => t.type === expectedType)).toBe(true);
    }

    expect(tokenizeCode("plain text", "unknown-lang")).toEqual([{ type: "plain", text: "plain text" }]);
  });
});

describe("MarkdownView", () => {
  it("renders rich markdown blocks safely without raw HTML injection", () => {
    const md = [
      "# 主标题",
      "",
      "普通段落 **粗体** *斜体* ~~删除~~ `行内代码` 与 ``含 ` 反引号``。",
      "",
      "安全链接：[文档](https://example.com) 与 [邮件](mailto:a@b.com)",
      "危险链接：[点我](javascript:alert(1)) 与 [数据](data:text/html,boom)",
      "原始标签：<script>alert(1)</script> <img src=x onerror=alert(2)>",
      "",
      "> 引用行",
      "> - 引用列表",
      "",
      "- [x] 已完成",
      "- [ ] 待完成",
      "",
      "1. 第一项",
      "2. 第二项",
      "",
      "---",
      "",
      "| 列 A | 列 B |",
      "| :--- | ---: |",
      "| **值** | a\\|b |",
      "",
      "```rs",
      'fn main() { println!("hi"); }',
      "```",
    ].join("\n");

    const html = renderToStaticMarkup(<MarkdownView content={md} />);
    expect(html).toContain('<h1 class="md-heading md-h1">主标题</h1>');
    expect(html).toContain("<strong>粗体</strong>");
    expect(html).toContain("<em>斜体</em>");
    expect(html).toContain("<del>删除</del>");
    expect(html).toContain("行内代码");
    expect(html).toContain("含 ` 反引号");
    expect(html).toContain('href="https://example.com/"');
    expect(html).toContain('rel="noopener noreferrer"');
    expect(html).toContain('href="mailto:a@b.com"');
    expect(html).not.toContain("javascript:");
    expect(html).not.toContain("data:text/html");
    expect(html).toContain("点我");
    expect(html).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    expect(html).not.toContain("<script>");
    expect(html).not.toContain("<img");
    expect(html).toContain("<blockquote");
    expect(html).toContain("已完成");
    expect(html).toContain("待完成");
    expect(html).toContain("<ol");
    expect(html).toContain("<hr");
    expect(html).toContain("md-table-wrap");
    expect(html).toContain("text-align:right");
    expect(html).toContain("a|b");
    expect(html).toContain("复制代码");
    expect(html).toContain("md-tok-keyword");
  });

  it("handles unclosed fenced code blocks and partial inline tokens mid-stream", () => {
    const partial = "正在生成 **未闭合粗体\n```rust\npub fn hello() {\n  let x = 1;";
    const html = renderToStaticMarkup(<MarkdownView content={partial} streaming />);
    expect(html).toContain("未闭合粗体");
    expect(html).toContain("rust");
    expect(html).toContain("生成中");
    expect(html).toContain("md-tok-keyword");
    expect(html).not.toContain("```");
  });

  it("does not turn plain pipe text followed by a rule into a 1-column table", () => {
    const html = renderToStaticMarkup(<MarkdownView content={"a | b\n------"} />);
    expect(html).not.toContain("<table");
  });

  it("preserves trailing # in ATX headings unless preceded by whitespace", () => {
    expect(renderToStaticMarkup(<MarkdownView content="## C#" />)).toContain(">C#</h2>");
    expect(renderToStaticMarkup(<MarkdownView content="## C# ##" />)).toContain(">C#</h2>");
    expect(renderToStaticMarkup(<MarkdownView content="## ###" />)).toContain("></h2>");
    expect(renderToStaticMarkup(<MarkdownView content="###hashtag" />)).toContain("<p");
  });

  it("exports CopyButton and CodeBlock with crisp labels", () => {
    const copyHtml = renderToStaticMarkup(<CopyButton text="hello" label="复制答案" />);
    expect(copyHtml).toContain("复制答案");
    expect(copyHtml).toContain('type="button"');

    const blockHtml = renderToStaticMarkup(<CodeBlock code="const a = 1;" lang="ts" />);
    expect(blockHtml).toContain("ts");
    expect(blockHtml).toContain("复制代码");
    expect(blockHtml).toContain("md-tok-keyword");
  });
});
