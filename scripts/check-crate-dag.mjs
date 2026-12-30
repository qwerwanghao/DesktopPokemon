// [V1-Must] docs/00 §4.1. Runs before npm ci, using only Node and Cargo.
import { execFileSync } from "node:child_process";
import { globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

process.chdir(fileURLToPath(new URL("../", import.meta.url)));

function cargo(...args) {
  return execFileSync("cargo", args, {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    stdio: ["ignore", "pipe", "inherit"],
  });
}

const allowed = {
  "pet-core": [],
  "pet-platform": ["pet-core"],
  "pet-security": ["pet-core", "pet-platform"],
  "pet-memory": ["pet-core", "pet-security"],
  "pet-presence": ["pet-core", "pet-platform"],
  "pet-behavior": ["pet-core"],
  "pet-providers": ["pet-core", "pet-security", "pet-platform"],
  "pet-mcp": ["pet-core", "pet-security", "pet-platform"],
  "pet-skills": ["pet-core", "pet-security"],
  "pet-voice": ["pet-core", "pet-security", "pet-platform"],
};
allowed["pet-agent"] = Object.keys(allowed);

const httpCrates = new Set([
  "http", "reqwest", "hyper", "hyper-util", "ureq", "surf", "isahc", "attohttpc", "awc",
  "curl", "curl-sys", "minreq", "http-client", "ehttp", "ureq-proto", "rquest",
  "wreq", "reqwest-middleware", "hreq", "tinyget", "yawc",
]);

function check(condition, message) {
  if (!condition) throw new Error(message);
}

function checkBoundary(from, to, categories = []) {
  check(to !== "tauri", from + " cannot depend on tauri");
  if (from === "pet-core") {
    check(to !== "rusqlite", "pet-core cannot depend on rusqlite");
  }
  if (from === "pet-behavior") {
    const http = httpCrates.has(to) || categories.includes("web-programming::http-client");
    check(to !== "pet-providers" && !http, from + " cannot depend on " + to);
  }
}

// Manifest edges include dev, build, renamed, optional and target-specific dependencies.
const workspace = JSON.parse(cargo("metadata", "--no-deps", "--format-version", "1"));
const packages = new Map(workspace.packages.map(pkg => [pkg.name, pkg]));
const domains = Object.keys(allowed);
const host = workspace.packages.find(pkg => /[/\\]src-tauri[/\\]Cargo\.toml$/.test(pkg.manifest_path));
check(host && packages.size === domains.length + 1, "unexpected workspace membership");
check(workspace.workspace_default_members.length === domains.length, "wrong default member count");

for (const name of domains) {
  const pkg = packages.get(name);
  check(pkg && workspace.workspace_default_members.includes(pkg.id), "missing default member " + name);
  for (const dep of pkg.dependencies) {
    checkBoundary(name, dep.name);
    if (packages.has(dep.name)) {
      check(allowed[name].includes(dep.name), "forbidden edge: " + name + " -> " + dep.name);
    }
  }
}

// --no-deps has no resolution graph. Traverse actual package IDs across all targets,
// including optional features. Check the default resolution separately for feature leaks.
function resolve(...flags) {
  const { packages, resolve } = JSON.parse(cargo("metadata", "--format-version", "1", ...flags));
  const byId = new Map(packages.map(p => [p.id, p]));
  return new Map(resolve.nodes.map(n => [n.id, { ...n, pkg: byId.get(n.id) }]));
}

const core = packages.get("pet-core").id;
check(!resolve().get(core).features.includes("sidecar-ext"), "sidecar-ext active by default");
const graph = resolve("--all-features");
check(graph.get(core).features.includes("sidecar-ext"), "missing sidecar-ext feature");
for (const name of domains) {
  const reachable = new Set([packages.get(name).id]);
  for (const id of reachable) {
    for (const dep of graph.get(id).dependencies) {
      const pkg = graph.get(dep).pkg;
      checkBoundary(name, pkg.name, pkg.categories);
      reachable.add(dep);
    }
  }
}

// Lex source, not expanded macros. Skip nested comments and literal contents,
// retaining token boundaries, raw identifiers, qualified paths and all delimiters.
function scan(path) {
  const source = readFileSync(path, "utf8");
  const tokens = /\/\/[^\n]*|\/\*|[bc]?r(#*)"|[bc]?"(?:\\[\s\S]|[^"\\])*"|b?'(?:\\.|[^'\\])'|(?:r#)?[_\p{ID_Start}][_\p{ID_Continue}]*|\S/gu;
  let candidate = null;
  let bang = false;
  let match;
  while ((match = tokens.exec(source))) {
    const [token, hashes] = match;
    if (token.startsWith("//")) continue;
    if (token === "/*") {
      const markers = /\/\*|\*\//g;
      markers.lastIndex = tokens.lastIndex;
      let depth = 1;
      while (depth > 0) {
        const marker = markers.exec(source);
        check(marker, path + ": unterminated block comment");
        depth += marker[0] === "/*" ? 1 : -1;
      }
      tokens.lastIndex = markers.lastIndex;
      continue;
    }
    if (hashes !== undefined) {
      const end = source.indexOf('"' + hashes, tokens.lastIndex);
      check(end >= 0, path + ": unterminated raw string");
      tokens.lastIndex = end + 1 + hashes.length;
    }
    if (candidate && !bang && token === "!") {
      bang = true;
      continue;
    }
    if (bang && ["(", "[", "{"].includes(token)) {
      const line = source.slice(0, candidate.index).split("\n").length;
      throw new Error(path + ":" + line + ": forbidden macro " + candidate[0] + "!");
    }
    candidate = /^(?:r#)?(?:todo|unimplemented)$/.test(token) ? match : null;
    bang = false;
  }
}

const sources = globSync(["crates/**/*.rs", "src-tauri/src/**/*.rs"]);
for (const path of sources) scan(path);

cargo("check", "-p", "pet-core", "--features", "sidecar-ext");
console.log("DAG OK:", domains.length, "domain crates,", sources.length, "Rust files, sidecar-ext opt-in only.");
