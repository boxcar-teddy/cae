#!/usr/bin/env bash
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/package/bin"
cp "$repo/scripts/install.sh" "$tmp/package/install.sh"
printf '#!/usr/bin/env bash\necho "cae test"\n' > "$tmp/package/bin/cae"
chmod +x "$tmp/package/bin/cae"

home="$tmp/home"
mkdir -p "$home"
dir="$home/a path with ' quotes \$dollar"
export HOME="$home" SHELL=/bin/bash
export PATH="$dir:$PATH"

bash "$tmp/package/install.sh" --skip-plugin --install-dir "$dir" > "$tmp/output"
grep -Fq 'Restart your shell' "$tmp/output"
bash "$tmp/package/install.sh" --skip-plugin --install-dir "$dir" --add-to-path > /dev/null
test "$(grep -c '^# Added by the CAE installer$' "$home/.bashrc")" -eq 1
test "$(grep -c '^# Added by the CAE installer$' "$home/.profile")" -eq 1

for startup in "$home/.bashrc" "$home/.profile"; do
    result="$(PATH=/usr/bin:/bin bash --noprofile --norc -c '. "$1"; command -v cae' _ "$startup")"
    test "$result" = "$dir/cae"
done

touch "$home/.bash_profile"
bash "$tmp/package/install.sh" --skip-plugin --install-dir "$dir" > /dev/null
result="$(PATH=/usr/bin:/bin bash --noprofile --norc -c '. "$1"; command -v cae' _ "$home/.bash_profile")"
test "$result" = "$dir/cae"

export SHELL=/bin/zsh ZDOTDIR="$home/zsh"
bash "$tmp/package/install.sh" --skip-plugin --install-dir "$dir" > /dev/null
grep -Fq 'export PATH=' "$ZDOTDIR/.zshrc"

export SHELL=/usr/bin/fish XDG_CONFIG_HOME="$home/config"
bash "$tmp/package/install.sh" --skip-plugin --install-dir "$dir" > /dev/null
grep -Fq 'set -gx PATH ' "$XDG_CONFIG_HOME/fish/config.fish"

export SHELL=/bin/unsupported
if bash "$tmp/package/install.sh" --skip-plugin --install-dir "$dir" > "$tmp/output" 2>&1; then
    echo "unsupported shell unexpectedly succeeded" >&2
    exit 1
fi
grep -Fq 'unsupported shell' "$tmp/output"
echo "Installer PATH tests passed"
