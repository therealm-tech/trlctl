#!/usr/bin/env bash
# Builds and serves the site `trlctl docs site` creates for the worked
# example, with the trlctl built in target/debug: `task site:test`.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
serve=""
cleanup() {
  if [[ -n "$serve" ]] && kill -0 "$serve" 2>/dev/null; then
    kill -TERM "$serve"
    wait "$serve" || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT

fail() {
  echo "site-test: $1" >&2
  [[ -f "$work/example/site/serve.log" ]] && cat "$work/example/site/serve.log" >&2
  exit 1
}

export PATH="$root/target/debug:$PATH"
cp -R "$root/tests/fixtures/example" "$work/example"
trlctl docs site --catalog "$work/example" --platform "$work/example" "$work/example/site"
cd "$work/example/site"
npm ci --no-audit --no-fund
npm run build
grep -q '>Clusters</span>' dist/layout/index.html || fail "the sidebar has no Clusters group"
[[ ! -e dist/llms.txt ]] || fail "a site with no public URL has an llms.txt"

port=4499
url="http://127.0.0.1:$port/layout/"
trlctl docs serve . -- --port "$port" --host 127.0.0.1 > serve.log 2>&1 &
serve=$!
for _ in $(seq 60); do
  curl -fs "$url" > /dev/null && break
  kill -0 "$serve" 2>/dev/null || fail "docs serve exited before the site answered"
  sleep 1
done
curl -fs "$url" > /dev/null || fail "the site never answered"

# Not `curl | grep -q`: grep quits on the match, curl dies of SIGPIPE writing
# the rest of the page, and pipefail fails the check on a page that matched.
serves_edit() { [[ "$(curl -fs "$url")" == *'Edited while serving'* ]]; }

printf '# Edited\n\nEdited while serving.\n' > ../README.md
for _ in $(seq 60); do
  serves_edit && break
  sleep 1
done
serves_edit || fail "an edit to the layout never reached the site"

kill -TERM "$serve"
status=0
wait "$serve" || status=$?
serve=""
[[ "$status" -eq 0 ]] || fail "docs serve exited with $status on SIGTERM"
if curl -fs "$url" > /dev/null; then
  fail "astro dev kept serving after docs serve stopped"
fi

node -e '
const fs = require("node:fs");
const settings = JSON.parse(fs.readFileSync("trlctl-site.json", "utf8"));
fs.writeFileSync("trlctl-site.json", JSON.stringify({ ...settings, site: "https://gitops.example.com", base: "/gitops/" }));
'
npm run build
[[ "$(cat dist/llms.txt)" == *'https://gitops.example.com/gitops/llms-full.txt'* ]] ||
  fail "llms.txt does not link llms-full.txt at the public URL"
echo "site-test: built, served, re-rendered on an edit, stopped on SIGTERM, built llms.txt at the public URL"
