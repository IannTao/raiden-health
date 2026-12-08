# Vendored ohmyrust audit

`ohmyrust-audit.mjs` is a **verbatim copy** of the `skills/ohmyrust/scripts/audit.mjs`
script from [ohmyrust](https://github.com/IannTao/ohmyrust), pinned at commit
[`cef2cfad6eb46ae067082b5cf0d89f9810903cf9`](https://github.com/IannTao/ohmyrust/blob/cef2cfad6eb46ae067082b5cf0d89f9810903cf9/skills/ohmyrust/scripts/audit.mjs)
(2026-12-06).

- Upstream file: `skills/ohmyrust/scripts/audit.mjs` (477 lines)
- Local file: `tools/ci/ohmyrust-audit.mjs` (SHA-256 `f193191faec341adc37fce258b6af4a10d951d2a47258002ad5ced1234780ad5`)
- Rules, regexes and the scoring formula were **not** modified. Do not edit the vendored
  copy to silence a finding; use `.ohmyrust/project.json` waivers instead (see below).
- Dependencies: none. The script uses only Node built-ins and never touches the network.

Upstream license: MIT, Copyright (c) 2026 ohmyrust contributors. Full text is in
[`ohmyrust-audit.LICENSE`](./ohmyrust-audit.LICENSE), as required by the MIT terms.

## How raiden-health uses it

CI runs the audit as an **advisory** step (`.github/workflows/ci.yml`, Windows job):

```sh
node tools/ci/ohmyrust-audit.mjs --cwd . --json \
  --exclude crates/raiden-app/examples,crates/raiden-avatar/examples \
  > ohmyrust-audit.json
```

The step uses `continue-on-error: true` and uploads `ohmyrust-audit.json` as an
artifact. Known false positives are waived in `.ohmyrust/project.json`; each waiver
needs `rule`, an optional `file`, and a non-empty `reason`. A waiver only matches the
rule plus that exact file, so new files are still reported.

The upstream scoring is linear (`100 - 15 * errors - 5 * warnings`), so seven errors
flatten it to 0/100. That is why the audit must not gate merges yet: treat the JSON
findings, not the score, as the signal, and re-evaluate turning it into a blocking
check once the current findings are burned down.

## Not vendored

`doctor.mjs`, `clean.mjs`, `gate.mjs`, `init.mjs`, `scaffold.mjs` and `bin/install.js`
from the same upstream were evaluated and deliberately **not** adopted: they either
install globally, rewrite project files, or assume an Ubuntu/`--all-features` setup
that does not match this Windows-only Bevy app.
