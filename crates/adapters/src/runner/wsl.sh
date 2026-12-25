# Runs a check inside Linux for Pr00fview, which starts this through wsl.exe.
#
# Standard input: the path of the toolchain in a line; for each file its path, its size and its
# bytes; an empty line. After it stays open, and its end is the order to stop.
# Standard output, once the check ends: `pr00fview-check <how> <code> <size> <size>` in a line,
# then what the check wrote in its output and in its errors. `how` is `done`, or `held`, without
# what it wrote, when a program it started kept its output open or the check was told to stop.
# Nothing the check writes comes out any other way.
set -eu
umask 077
work=$(mktemp -d "${TMPDIR:-/tmp}/pr00fview-verify-XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT PIPE TERM
stage=$work/stage
mkdir "$stage"

IFS= read -r toolchain
while IFS= read -r path && [ -n "$path" ]; do
    IFS= read -r size
    mkdir -p "$stage/$(dirname "$path")"
    head -c "$size" >"$stage/$path"
    [ "$(wc -c <"$stage/$path")" -eq "$size" ] || { echo "$path arrived incomplete" >&2; exit 1; }
    case $path in *.sh) chmod 755 "$stage/$path" ;; esac
done

# A path of Windows, such as C:/code/project/.aeneas.
case $toolchain in [A-Za-z]:/*) toolchain=$(wslpath -u "$toolchain") ;; esac
toolchain=$(cd -P -- "$toolchain" && pwd) || { echo "trusted .aeneas unavailable" >&2; exit 1; }
ln -s "$toolchain" "$stage/.aeneas"
cd "$stage"

exec 3<&0 </dev/null
mkfifo "$work/out" "$work/err"
# Each reader leads a group of its own, to stop it with what it runs.
# It says so only when it saved everything: a cut output is never a result.
readers=
for one in out err; do
    setsid sh -c 'cat "$1" >"$1.all" && : >"$1.read"' sh "$work/$one" 3<&- >/dev/null 2>&1 &
    readers="$readers $!"
done
# It leads a group of its own, so one signal reaches everything it starts. The `kill` of dash,
# the shell of Debian, takes no `--` before the group.
setsid ./verification/check.sh >"$work/out" 2>"$work/err" 3<&- &
check=$!
{
    cat <&3 >/dev/null
    # Killing never depends on this: the folder may be gone, or the disk full.
    (: >"$work/stopped") || :
    until kill -KILL "-$check" || ! kill -0 "$check"; do sleep 0.02; done
} >/dev/null 2>&1 &
watch=$!
exec 3<&-

code=0
wait "$check" || code=$?
how=done
waited=0
until [ -e "$work/out.read" ] && [ -e "$work/err.read" ]; do
    if [ "$waited" -ge 100 ] || [ -e "$work/stopped" ]; then
        how=held
        break
    fi
    waited=$((waited + 1))
    sleep 0.05
done
{
    kill "$watch" || :
    for group in $check $readers; do kill -KILL "-$group" || :; done
} 2>/dev/null
if [ "$how" = held ]; then
    echo "pr00fview-check held $code 0 0"
    exit
fi
printf 'pr00fview-check done %s %s %s\n' "$code" \
    "$(($(wc -c <"$work/out.all")))" "$(($(wc -c <"$work/err.all")))"
cat "$work/out.all" "$work/err.all"
