#!/bin/bash
# Sends the latest MarkCraft changes to your GitHub repository.
#
# It copies the source code from here into your Git folder (~/Git/markcraft),
# records the changes as a commit, and pushes them to GitHub.
#
#   bash tools/update-github.sh                        # copy, commit, push
#   bash tools/update-github.sh "What I changed"       # with your own description
#   bash tools/update-github.sh --release              # also publish the installers
#
# --release tags the commit "v<version>" (the version in Cargo.toml). GitHub then
# builds the Mac, Windows and Linux installers and puts them on a Release page.
# Use another folder with:  MARKCRAFT_REPO=/path/to/repo bash tools/update-github.sh
set -euo pipefail

SRC="$(cd "$(dirname "$0")/.." && pwd)"
REPO="${MARKCRAFT_REPO:-$HOME/Git/markcraft}"
RELEASE=0
MESSAGE=""
for arg in "$@"; do
    case "$arg" in
        --release) RELEASE=1 ;;
        -h|--help) sed -n '2,13p' "$0"; exit 0 ;;
        *) MESSAGE="$arg" ;;
    esac
done
VERSION=$(grep -m1 '^version' "$SRC/Cargo.toml" | cut -d'"' -f2)

if ! command -v git >/dev/null 2>&1; then
    echo "Git isn't installed. Install it with:  xcode-select --install"
    exit 1
fi

echo "==> Copying MarkCraft $VERSION into $REPO"
bash "$SRC/tools/copy-source.sh" "$REPO" >/dev/null
cd "$REPO"

if [ ! -d .git ]; then
    git init -q -b main
    echo "    (made $REPO a new Git repository)"
fi

if [ -z "$(git config user.name || true)" ] || [ -z "$(git config user.email || true)" ]; then
    echo
    echo "Git needs your name and e-mail for the history. Run these once, then try again:"
    echo "  git config --global user.name \"Your Name\""
    echo "  git config --global user.email \"you@example.com\""
    exit 1
fi

echo "==> Recording the changes"
git add -A
if git diff --cached --quiet; then
    echo "    Nothing new since the last update."
else
    git diff --cached --stat | tail -1 | sed 's/^/    /'
    git commit -q -m "${MESSAGE:-MarkCraft $VERSION: updates from $(date +%Y-%m-%d)}"
    echo "    Saved: $(git log -1 --pretty=%s)"
fi

if ! git remote get-url origin >/dev/null 2>&1; then
    echo
    echo "This folder isn't connected to GitHub yet, so the changes are saved here only."
    echo "To connect it: open GitHub Desktop, choose File > Add Local Repository, pick"
    echo "$REPO, and click Publish repository. Then run this script again."
    exit 1
fi

BRANCH=$(git rev-parse --abbrev-ref HEAD)
echo "==> Sending to GitHub ($BRANCH)"
if ! git push -q -u origin "$BRANCH"; then
    echo
    echo "GitHub didn't accept the update. If it says the branch is behind, someone (or"
    echo "GitHub Desktop) changed it on GitHub: open the repository in GitHub Desktop,"
    echo "click Fetch origin, then Pull, and run this script again."
    exit 1
fi

if [ "$RELEASE" = 1 ]; then
    TAG="v$VERSION"
    if git rev-parse -q --verify "refs/tags/$TAG" >/dev/null || git ls-remote --exit-code --tags origin "$TAG" >/dev/null 2>&1; then
        echo
        echo "Version $VERSION has already been released ($TAG)."
        echo "Change the version in Cargo.toml (e.g. 1.0.1) and run with --release again."
        exit 1
    fi
    echo "==> Publishing release $TAG"
    git tag -a "$TAG" -m "MarkCraft $VERSION"
    git push -q origin "$TAG"
    echo "    GitHub now runs the tests on Mac, Windows and Linux. If they all pass, it"
    echo "    builds the installers; they appear on the repository's Releases page about"
    echo "    half an hour after the tests finish. If a test fails, nothing is published:"
    echo "    the repository's Actions tab shows which one."
fi

URL=$(git remote get-url origin | sed -E 's#^git@github.com:#https://github.com/#; s#\.git$##')
echo
echo "Done. Your repository: $URL"
