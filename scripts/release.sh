#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/release.sh [--dry-run] <version>

Cut the trlctl release <version>: set it in Cargo.toml and Cargo.lock, add its
row to the compatibility matrix of the documentation site, with the
SPEC_VERSION of src/lib.rs, commit, create the annotated tag v<version>, then ask before pushing
both. When no file changes, skip the commit and tag HEAD. Pushing the tag starts
the release workflow, which publishes the release.

<version> is semver, without the leading v. A pre-release version (with a
`-`) is published to crates.io only and gets no row in the matrix.

Options:
  --dry-run   Print what would change, then stop. Changes nothing.
  -h, --help  Show this help.

Examples:
  scripts/release.sh 0.2.0
  scripts/release.sh --dry-run 0.2.0
  scripts/release.sh 0.3.0-rc.1
EOF
}

die() {
  echo "release: $*" >&2
  exit 1
}

dry_run=false
version=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h | --help)
      usage
      exit 0
      ;;
    --dry-run) dry_run=true ;;
    -*) die "unknown option $1 (see --help)" ;;
    *)
      [ -z "$version" ] || die "one version only (see --help)"
      version="$1"
      ;;
  esac
  shift
done

[ -n "$version" ] || die "missing the version (see --help)"
[[ "$version" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$ ]] \
  || die "${version} is not a semver version such as 1.2.3 or 1.2.3-rc.1"

cd "$(git rev-parse --show-toplevel)"

command -v cargo-set-version > /dev/null \
  || die "cargo set-version is missing: cargo install cargo-edit --locked"

tag="v${version}"
branch="main"

[ -z "$(git status --porcelain)" ] || die "the working tree is not clean: commit or stash first"
[ "$(git rev-parse --abbrev-ref HEAD)" = "$branch" ] || die "releases are cut from ${branch}: git switch ${branch}"
git fetch --quiet --tags origin "$branch"
[ "$(git rev-list --count "HEAD..origin/${branch}")" -eq 0 ] \
  || die "${branch} is behind origin/${branch}: git pull --rebase"
! git rev-parse --quiet --verify "refs/tags/${tag}" > /dev/null || die "tag ${tag} already exists"

current="$(cargo pkgid | sed 's/.*[#@]//')"

spec="$(sed -n 's/^pub const SPEC_VERSION: &str = "\([^"]*\)";$/\1/p' src/lib.rs)"
[[ "$spec" =~ ^[0-9]+\.[0-9]+$ ]] || die "cannot read SPEC_VERSION in src/lib.rs"

matrix_file="docs/src/content/docs/reference/compatibility.md"
matrix_header="| trlctl | THEREALM GitOps layout |"
grep -qxF "$matrix_header" "$matrix_file" \
  || die "${matrix_file} has no compatibility matrix headed '${matrix_header}'"
row="| ${version} | ${spec} |"
existing="$(awk -v header="$matrix_header" -v prefix="| ${version} |" '
  $0 == header { table = 1 }
  !/^\|/ { table = 0 }
  table && index($0, prefix) == 1
' "$matrix_file")"
add_row=false
if [[ "$version" == *-* ]]; then
  matrix="no row for a pre-release"
elif [ -z "$existing" ]; then
  add_row=true
  matrix="add ${row}"
elif [ "$existing" = "$row" ]; then
  matrix="already has ${row}"
else
  die "${matrix_file} says '${existing}' but SPEC_VERSION is ${spec}: fix the matrix or src/lib.rs"
fi

commit=false
if [ "$current" != "$version" ] || [ "$add_row" = true ]; then
  commit=true
fi

subject="release ${version}"
if [ "$current" = "$version" ]; then
  echo "version: ${version} (already in Cargo.toml)"
else
  echo "version: ${current} -> ${version}"
fi
echo "spec:    ${spec}"
echo "matrix:  ${matrix}"
if [ "$commit" = true ]; then
  echo "commit:  ${subject}"
else
  echo "commit:  none, tagging HEAD"
fi
echo "tag:     ${tag}"

if [ "$dry_run" = true ]; then
  exit 0
fi

if [ "$commit" = true ]; then
  if [ "$current" != "$version" ]; then
    cargo set-version "$version"
    git add Cargo.toml Cargo.lock
  fi
  if [ "$add_row" = true ]; then
    # The new row goes right under the separator line: newest release first.
    updated="$(awk -v header="$matrix_header" -v row="$row" '
      { print }
      after_header { print row; after_header = 0 }
      $0 == header { after_header = 1 }
    ' "$matrix_file")"
    printf '%s\n' "$updated" > "$matrix_file"
    git add "$matrix_file"
  fi
  git commit --quiet --message "$subject"
fi
git tag --annotate "$tag" --message "trlctl ${version}"

push=(git push --atomic origin "$branch" "$tag")
if [ ! -t 0 ]; then
  echo "No terminal: not pushing. Publish with: ${push[*]}"
  exit 0
fi
printf 'push %s and %s to origin? this publishes the release. [y/N] ' "$branch" "$tag"
read -r reply
case "$reply" in
  y | Y | yes) "${push[@]}" ;;
  *) echo "Not pushed. Publish with: ${push[*]}" ;;
esac
