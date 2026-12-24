#!/bin/sh
# Counts how often a release program asks the disk of a Mac to write all its data (F_FULLFSYNC, the
# number 51 in sys/fcntl.h). A debugger looks at each call, so an optimization cannot hide a missing one.
#
#   scripts/check-sync.sh target/release/lobster
set -eu

program=${1:?give the program}
folder=$(mktemp -d "${TMPDIR:-/tmp}/lobster-sync.XXXXXX")
trap 'rm -r "$folder"' EXIT
cat >"$folder/commands" <<'END'
breakpoint set -s libsystem_kernel.dylib -n fcntl -c "(int)$arg2 == 51"
breakpoint command add 1 -o "continue"
run
quit
END
echo 'id,name' >"$folder/a.csv"
echo '1,Ada' >>"$folder/a.csv"

# syncs ARGUMENT... prints the number of full syncs of one command.
syncs() {
    lldb -b -s "$folder/commands" -- "$program" "$@" >"$folder/log" 2>&1
    grep -q "exited with status = 0" "$folder/log" || {
        cat "$folder/log" >&2
        exit 1
    }
    grep -c "^Process .* resuming" "$folder/log" || true
}

new=$(syncs new "$folder/a.lobster")
import=$(syncs import "$folder/a.lobster" "$folder/a.csv" --into people)
query=$(syncs query "$folder/a.lobster" people)
echo "full syncs: new $new, import $import, query $query"
# Each commit has two: the data, and then the page that makes it valid.
test "$new" -ge 2 && test "$import" -ge 2 && test "$query" = 0
