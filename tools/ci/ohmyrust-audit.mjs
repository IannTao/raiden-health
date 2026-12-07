#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const RULES = [
  { id: "PROD_UNWRAP", severity: "error", summary: "Avoid .unwrap()/.expect() in production code" },
  { id: "UNDOCUMENTED_UNSAFE", severity: "error", summary: "unsafe block/fn missing preceding // SAFETY: comment" },
  { id: "ALLOW_WITHOUT_REASON", severity: "warn", summary: "#[allow(...)] without reason = \"...\"" },
  { id: "DBG_OR_TODO", severity: "warn", summary: "dbg!() or todo!() in production code" },
  { id: "PROD_PANIC_MACRO", severity: "error", summary: "panic!()/unimplemented!()/unreachable!() in production code" },
  { id: "RAW_BOOL_PARAM", severity: "warn", summary: "Raw bool parameter in fn signature; prefer a two-variant enum" },
  { id: "BOX_DYN_ERROR_API", severity: "warn", summary: "Box<dyn Error> in public API; prefer typed thiserror enum" },
  { id: "BLOCKING_IN_ASYNC_FILE", severity: "warn", summary: "Blocking std::fs/std::thread::sleep in file with async fn" },
  { id: "SILENT_ERROR_DROP", severity: "error", summary: "let _ = ... drops fallible I/O or channel Result" },
  { id: "CLONE_DENSITY", severity: "warn", summary: "High .clone() count (>=8) in production file" },
  { id: "UNPINNED_GIT_DEP", severity: "warn", summary: "Git dependency in Cargo.toml without rev= or tag=" },
  { id: "TOKIO_FULL_IN_LIB", severity: "warn", summary: "Library crate enables tokio features=[\"full\"]" },
];

function parseArgs(argv) {
  const opts = { cwd: process.cwd(), json: false, strict: false, listRules: false, exclude: [] };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--json") opts.json = true;
    else if (arg === "--strict") opts.strict = true;
    else if (arg === "--list-rules") opts.listRules = true;
    else if (arg === "--cwd" && argv[i + 1]) {
      opts.cwd = path.resolve(argv[i + 1]);
      i += 1;
    } else if (arg.startsWith("--cwd=")) {
      opts.cwd = path.resolve(arg.slice("--cwd=".length));
    } else if (arg === "--exclude" && argv[i + 1]) {
      opts.exclude.push(...argv[i + 1].split(",").map((s) => s.trim()).filter(Boolean));
      i += 1;
    } else if (arg.startsWith("--exclude=")) {
      opts.exclude.push(...arg.slice("--exclude=".length).split(",").map((s) => s.trim()).filter(Boolean));
    }
  }
  return opts;
}

function isExcluded(relPath, prefixes) {
  if (!prefixes || prefixes.length === 0) return false;
  const norm = relPath.split(path.sep).join("/");
  return prefixes.some((raw) => {
    const p = raw.split(path.sep).join("/").replace(/^\/+|\/+$/g, "");
    return p && (norm === p || norm.startsWith(`${p}/`));
  });
}

function collectFiles(dir, predicate, results = [], rootDir = dir, exclude = []) {
  if (!fs.existsSync(dir)) return results;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === "target" || entry.name === ".git" || entry.name === "node_modules") continue;
    const full = path.join(dir, entry.name);
    const rel = path.relative(rootDir, full).split(path.sep).join("/");
    if (isExcluded(rel, exclude)) continue;
    if (entry.isDirectory()) {
      collectFiles(full, predicate, results, rootDir, exclude);
    } else if (predicate(entry.name)) {
      results.push(full);
    }
  }
  return results;
}

function isTestFile(relPath) {
  const normalized = relPath.split(path.sep).join("/");
  return (
    normalized.startsWith("tests/") ||
    normalized.includes("/tests/") ||
    normalized.endsWith("_test.rs")
  );
}

/**
 * Strip comments (// and nested /* ... * /) plus string/char literals per line
 * so regex rules do not false-positive on comments, char literals like '"', or quoted text.
 */
function stripCommentsAndStrings(lines) {
  const result = [];
  let blockDepth = 0;
  let inString = false;
  let stringEscape = false;
  let rawHashes = -1;

  for (const line of lines) {
    let out = "";
    for (let i = 0; i < line.length; i += 1) {
      const ch = line[i];
      const next = line[i + 1];

      if (blockDepth > 0) {
        if (ch === "/" && next === "*") {
          blockDepth += 1;
          i += 1;
        } else if (ch === "*" && next === "/") {
          blockDepth -= 1;
          i += 1;
        }
        continue;
      }

      if (rawHashes >= 0) {
        if (ch === '"') {
          let hashes = 0;
          while (hashes < rawHashes && line[i + 1 + hashes] === "#") hashes += 1;
          if (hashes === rawHashes) {
            rawHashes = -1;
            out += '"';
            i += hashes;
          }
        }
        continue;
      }

      if (inString) {
        if (stringEscape) {
          stringEscape = false;
        } else if (ch === "\\") {
          stringEscape = true;
        } else if (ch === '"') {
          inString = false;
          out += '"';
        }
        continue;
      }

      if (ch === "/" && next === "/") {
        break;
      }
      if (ch === "/" && next === "*") {
        blockDepth += 1;
        i += 1;
        continue;
      }

      // Raw string literal: r"...", r#"..."#, br#"..."#, cr#"..."#
      const prevChar = i > 0 ? line[i - 1] : "";
      const prev2Char = i > 1 ? line[i - 2] : "";
      const isRawPrefix =
        i === 0 ||
        !/[a-zA-Z0-9_]/.test(prevChar) ||
        ((prevChar === "b" || prevChar === "c") && (i === 1 || !/[a-zA-Z0-9_]/.test(prev2Char)));
      if (ch === "r" && isRawPrefix) {
        let j = i + 1;
        while (line[j] === "#") j += 1;
        if (line[j] === '"') {
          rawHashes = j - (i + 1);
          out += '"';
          i = j;
          continue;
        }
      }

      // Char literal: 'x' or '\...' (avoid matching lifetimes like 'a)
      if (ch === "'") {
        if (next === "\\") {
          const endIdx = line.indexOf("'", i + 2);
          if (endIdx !== -1 && endIdx - i <= 10) {
            out += "''";
            i = endIdx;
            continue;
          }
        } else if (next && next !== "'" && line[i + 2] === "'") {
          out += "''";
          i += 2;
          continue;
        }
      }

      if (ch === '"') {
        inString = true;
        out += '"';
        continue;
      }

      out += ch;
    }
    result.push(out);
  }
  return result;
}

export function auditFile(filePath, relPath) {
  const content = fs.readFileSync(filePath, "utf8");
  const lines = content.split(/\r?\n/);
  const strippedLines = stripCommentsAndStrings(lines);
  const findings = [];
  const fileIsTest = isTestFile(relPath);
  const hasAsyncFn = /\basync\s+fn\b/.test(content);

  let cfgTestPending = false;
  let cfgTestActive = false;
  let cfgTestDepth = 0;
  let prodCloneCount = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const rawLine = lines[i];
    const trimmed = rawLine.trim();
    const lineNum = i + 1;

    const code = strippedLines[i];
    const codeTrimmed = code.trim();
    if (!codeTrimmed) continue;

    if (/^#\[cfg\(test\)\]/.test(codeTrimmed)) {
      cfgTestPending = true;
    }

    const inTest = fileIsTest || cfgTestActive || cfgTestPending;

    // Update #[cfg(test)] scope tracking using brace depth on stripped code.
    if (cfgTestPending || cfgTestActive) {
      let sawBrace = false;
      for (const ch of code) {
        if (ch === "{") {
          cfgTestDepth += 1;
          cfgTestActive = true;
          cfgTestPending = false;
          sawBrace = true;
        } else if (ch === "}") {
          cfgTestDepth -= 1;
        }
      }
      if (cfgTestPending && !sawBrace && codeTrimmed.endsWith(";")) {
        // Single-statement #[cfg(test)] item like `#[cfg(test)] use foo;` or `#[cfg(test)] mod tests;`
        cfgTestPending = false;
      }
      if (cfgTestActive && cfgTestDepth <= 0) {
        cfgTestActive = false;
        cfgTestDepth = 0;
      }
    }

    if (!inTest) {
      const clones = code.match(/\.clone\s*\(\s*\)/g);
      if (clones) prodCloneCount += clones.length;
    }

    if (!inTest && /\.(unwrap|expect)\s*\(/.test(code)) {
      findings.push({
        rule: "PROD_UNWRAP",
        severity: "error",
        file: relPath,
        line: lineNum,
        message: "Avoid .unwrap()/.expect() in production code; propagate with ? or handle explicitly.",
      });
    }

    if (/\bunsafe\s*(\{|fn\b|impl\b|trait\b)/.test(code)) {
      const prev = (lines[i - 1] || "").trim();
      const prev2 = (lines[i - 2] || "").trim();
      if (!prev.includes("SAFETY:") && !prev2.includes("SAFETY:") && !rawLine.includes("SAFETY:")) {
        findings.push({
          rule: "UNDOCUMENTED_UNSAFE",
          severity: "error",
          file: relPath,
          line: lineNum,
          message: "unsafe block/fn missing preceding // SAFETY: comment.",
        });
      }
    }

    if (/^#\[allow\([^)]+\)\]/.test(trimmed) && !trimmed.includes("reason =")) {
      findings.push({
        rule: "ALLOW_WITHOUT_REASON",
        severity: "warn",
        file: relPath,
        line: lineNum,
        message: '#[allow(...)] should include reason = "..." (or use #[expect(..., reason = "...")]).',
      });
    }

    if (!inTest && /\b(dbg!|todo!)\s*\(/.test(code)) {
      findings.push({
        rule: "DBG_OR_TODO",
        severity: "warn",
        file: relPath,
        line: lineNum,
        message: "Remove dbg!()/todo!() macro from production code.",
      });
    }

    if (!inTest && /\b(panic!|unimplemented!|unreachable!)\s*\(/.test(code)) {
      findings.push({
        rule: "PROD_PANIC_MACRO",
        severity: "error",
        file: relPath,
        line: lineNum,
        message: "Avoid panic!()/unimplemented!()/unreachable!() in production code; return a typed Result.",
      });
    }

    if (!inTest && /\bfn\s+[a-zA-Z0-9_]+\s*\([^)]*:\s*bool\b/.test(code)) {
      findings.push({
        rule: "RAW_BOOL_PARAM",
        severity: "warn",
        file: relPath,
        line: lineNum,
        message: "Prefer a two-variant enum over a raw bool parameter for call-site clarity.",
      });
    }

    if (/\bpub\s+(?:async\s+)?fn\b/.test(code) && /Box<\s*dyn\s+(?:std::error::)?Error\b/.test(code)) {
      findings.push({
        rule: "BOX_DYN_ERROR_API",
        severity: "warn",
        file: relPath,
        line: lineNum,
        message: "Prefer a structured thiserror enum over Box<dyn Error> in public APIs.",
      });
    }

    if (!inTest && hasAsyncFn && /\b(std::thread::sleep|std::fs::)\b/.test(code)) {
      findings.push({
        rule: "BLOCKING_IN_ASYNC_FILE",
        severity: "warn",
        file: relPath,
        line: lineNum,
        message: "Blocking std::fs/std::thread::sleep in file containing async fn; use tokio::fs or spawn_blocking.",
      });
    }

    if (
      !inTest &&
      /^\s*let\s+_\s*=.*\b(send|write|write_all|flush|remove_file|remove_dir_all|create_dir_all|rename|copy|set_permissions)\s*\(/.test(
        code
      )
    ) {
      findings.push({
        rule: "SILENT_ERROR_DROP",
        severity: "error",
        file: relPath,
        line: lineNum,
        message: "Silent `let _ = ...` drops Result from fallible I/O or channel call; handle or log explicitly.",
      });
    }
  }

  if (!fileIsTest && prodCloneCount >= 8) {
    findings.push({
      rule: "CLONE_DENSITY",
      severity: "warn",
      file: relPath,
      line: 1,
      message: `High .clone() count (${prodCloneCount}) in production code; check if borrowing (&str, &[T]) removes copies.`,
    });
  }

  return findings;
}

function auditCargoTomls(cwd, exclude = []) {
  const cargoPaths = collectFiles(cwd, (name) => name === "Cargo.toml", [], cwd, exclude);
  const findings = [];

  for (const cargoPath of cargoPaths) {
    const rel = path.relative(cwd, cargoPath).split(path.sep).join("/");
    const crateDir = path.dirname(cargoPath);
    const lines = fs.readFileSync(cargoPath, "utf8").split(/\r?\n/);
    const content = lines.join("\n");
    const hasLib = /\[lib\]/m.test(content) || fs.existsSync(path.join(crateDir, "src", "lib.rs"));

    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i];
      if (line.trim().startsWith("#")) continue;
      if (/\bgit\s*=/.test(line) && !/\b(rev|tag)\s*=/.test(line)) {
        findings.push({
          rule: "UNPINNED_GIT_DEP",
          severity: "warn",
          file: rel,
          line: i + 1,
          message: "Git dependency without rev= or tag= (e.g. anomalyco/rune should pin a dev rev).",
        });
      }
      if (hasLib && /\btokio\s*=\s*\{[^}]*features\s*=\s*\[[^\]]*"full"[^\]]*\]/.test(line)) {
        findings.push({
          rule: "TOKIO_FULL_IN_LIB",
          severity: "warn",
          file: rel,
          line: i + 1,
          message: 'Library crate enables tokio features=["full"]; enable only needed features.',
        });
      }
    }
  }
  return findings;
}

function loadWaivers(cwd) {
  const projectJson = path.join(cwd, ".ohmyrust", "project.json");
  if (!fs.existsSync(projectJson)) return [];
  try {
    const data = JSON.parse(fs.readFileSync(projectJson, "utf8"));
    return Array.isArray(data.waivers) ? data.waivers : [];
  } catch {
    return [];
  }
}

function isWaived(finding, waivers) {
  const normalizedFile = finding.file.split(path.sep).join("/");
  return waivers.some(
    (w) =>
      w &&
      w.rule === finding.rule &&
      typeof w.reason === "string" &&
      w.reason.trim().length > 0 &&
      (!w.file || w.file.split(path.sep).join("/") === normalizedFile)
  );
}

export function runAudit(opts = { cwd: process.cwd(), strict: false, exclude: [] }) {
  const cwd = path.resolve(opts.cwd || process.cwd());
  const exclude = Array.isArray(opts.exclude) ? opts.exclude : [];
  const files = collectFiles(cwd, (name) => name.endsWith(".rs"), [], cwd, exclude);
  const rawFindings = [...auditCargoTomls(cwd, exclude)];

  for (const file of files) {
    const rel = path.relative(cwd, file).split(path.sep).join("/");
    rawFindings.push(...auditFile(file, rel));
  }

  const waivers = loadWaivers(cwd);
  const findings = [];
  const waived = [];
  for (const f of rawFindings) {
    if (isWaived(f, waivers)) waived.push(f);
    else findings.push(f);
  }

  const errors = findings.filter((f) => f.severity === "error").length;
  const warnings = findings.filter((f) => f.severity === "warn").length;
  const score = Math.max(0, 100 - errors * 15 - warnings * 5);
  const failed = errors > 0 || (Boolean(opts.strict) && warnings > 0);

  return {
    status: failed ? "fail" : warnings > 0 ? "warn" : "pass",
    exit_code: failed ? 2 : 0,
    score,
    cwd,
    files_scanned: files.length,
    errors,
    warnings,
    waived_count: waived.length,
    findings,
  };
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url));
if (isMain) {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.listRules) {
    if (opts.json) {
      console.log(JSON.stringify(RULES, null, 2));
    } else {
      for (const r of RULES) {
        console.log(`${r.id.padEnd(24)} ${r.severity.padEnd(6)} ${r.summary}`);
      }
    }
    process.exit(0);
  }
  const report = runAudit(opts);
  if (opts.json) {
    console.log(JSON.stringify(report, null, 2));
  } else {
    console.log(
      `ohmyrust audit — ${report.status.toUpperCase()} (score: ${report.score}/100, ${report.files_scanned} files, ${report.errors} errors, ${report.warnings} warnings)`
    );
    for (const f of report.findings) {
      console.log(`  [${f.severity.toUpperCase()}] ${f.file}:${f.line} (${f.rule}) ${f.message}`);
    }
  }
  process.exit(report.exit_code);
}
