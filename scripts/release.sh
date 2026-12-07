#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/release.sh app (<version> | --major | --minor | --patch) [--dry-run]

Cut a trlctl release: set its version in Cargo.toml and Cargo.lock, add its
row to the compatibility matrix of the documentation site, with the
SPEC_VERSION of src/lib.rs, commit, create the annotated tag v<version>, then
ask before pushing both. When no file changes, skip the commit and tag HEAD.
Pushing the tag starts the release workflow, which publishes the release.

The first argument names the artefact: app, the trlctl crate and binary. This
repository has no chart.

Then exactly one of:
  <version>   semver, without the leading v. A pre-release version (with a
              `-`) is published to crates.io only and gets no row in the
              matrix.
  --major     Bump the major version of Cargo.toml: 1.3.2 -> 2.0.0.
  --minor     Bump the minor version of Cargo.toml: 1.3.2 -> 1.4.0.
  --patch     Bump the patch version of Cargo.toml: 1.3.2 -> 1.3.3.
A bump flag needs a stable version in Cargo.toml: from a pre-release, give the
version.

Options:
  --dry-run   Print what would change, then stop. Changes nothing.
  -h, --help  Show this help.

Examples:
  scripts/release.sh app --minor
  scripts/release.sh app --patch --dry-run
  scripts/release.sh app 0.3.0-rc.1
EOF
}

die() {
  echo "release: $*" >&2
  exit 1
}

usage_error() {
  usage >&2
  echo >&2
  die "$@"
}

case "${1:-}" in
  -h | --help)
    usage
    exit 0
    ;;
  app) shift ;;
  chart) usage_error "this repository has no chart: release the app with scripts/release.sh app" ;;
  "") usage_error "missing the artefact: scripts/release.sh app" ;;
  *) usage_error "unknown artefact $1: scripts/release.sh app" ;;
esac

dry_run=false
version=""
bump=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h | --help)
      usage
      exit 0
      ;;
    --dry-run) dry_run=true ;;
    --major | --minor | --patch)
      [ -z "$bump" ] || usage_error "one bump flag only"
      bump="${1#--}"
      ;;
    -*) usage_error "unknown option $1" ;;
    *)
      [ -z "$version" ] || usage_error "one version only"
      version="$1"
      ;;
  esac
  shift
done

if [ -n "$version" ] && [ -n "$bump" ]; then
  usage_error "give a version or a bump flag, not both"
fi
[ -n "$version" ] || [ -n "$bump" ] \
  || usage_error "missing the version or a bump flag: --major, --minor or --patch"
semver='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$'
[ -z "$version" ] || [[ "$version" =~ $semver ]] \
  || usage_error "${version} is not a semver version such as 1.2.3 or 1.2.3-rc.1"

cd "$(git rev-parse --show-toplevel)"

command -v cargo-set-version > /dev/null \
  || die "cargo set-version is missing: cargo install cargo-edit --locked"

current="$(cargo pkgid | sed 's/.*[#@]//')"
if [ -n "$bump" ]; then
  [[ "$current" =~ $semver ]] || die "Cargo.toml says ${current}, which is not semver"
  [ -z "${BASH_REMATCH[4]}" ] \
    || die "Cargo.toml is at the pre-release ${current}: give the version to release instead of --${bump}"
  major="${BASH_REMATCH[1]}" minor="${BASH_REMATCH[2]}" patch="${BASH_REMATCH[3]}"
  case "$bump" in
    major) version="$((major + 1)).0.0" ;;
    minor) version="${major}.$((minor + 1)).0" ;;
    patch) version="${major}.${minor}.$((patch + 1))" ;;
  esac
fi

tag="v${version}"
branch="main"

[ -z "$(git status --porcelain)" ] || die "the working tree is not clean: commit or stash first"
[ "$(git rev-parse --abbrev-ref HEAD)" = "$branch" ] || die "releases are cut from ${branch}: git switch ${branch}"
git fetch --quiet --tags origin "$branch"
[ "$(git rev-list --count "HEAD..origin/${branch}")" -eq 0 ] \
  || die "${branch} is behind origin/${branch}: git pull --rebase"
! git rev-parse --quiet --verify "refs/tags/${tag}" > /dev/null || die "tag ${tag} already exists"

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
