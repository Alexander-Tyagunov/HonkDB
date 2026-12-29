#!/bin/bash
# Tests the installer with Wine on Linux, as a normal user, with example data:
#
#   packaging/windows/test-installer.sh SETUP.exe OTHER_SETUP.exe FOLDER_WITH_THE_FILES
#
# It makes a new Windows folder for Wine, and removes it at the end. OTHER_SETUP.exe can be of another version.
set -uo pipefail
unset TMPDIR # Wine does not start with it
setup=$1 other=$2 files=$3
work=$(mktemp -d)
export WINEPREFIX=$work/wine WINEDEBUG=-all
cd "$work"
trap 'wineserver -k; rm -r "$work"' EXIT
failed=0
ok() { if "${@:2}"; then echo "PASS $1"; else echo "FAIL $1"; failed=1; fi; }
no() { ! "$@" 2>/dev/null; }
wineboot -i >/dev/null 2>&1
user=$(echo "$WINEPREFIX"/drive_c/users/"$(id -un)")
to=$user/AppData/Local/Programs/HonkDB
link=$(echo "$user/AppData/Roaming/Microsoft/Windows/Start Menu/Programs/HonkDB.lnk")
key='HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\HonkDB'
names="AGREEMENT.txt CHANGELOG.md HonkDB.exe HonkDB.ico LICENSE README.md SECURITY.md THIRD-PARTY.txt honk.exe uninstall.exe"
value() { wine reg query "$key" /v "$1" 2>/dev/null | tr -d '\r' | sed -n "s/.*REG_[A-Z]* *//p"; }
same() { for file in HonkDB.exe honk.exe AGREEMENT.txt LICENSE THIRD-PARTY.txt; do cmp "$files/$file" "$to/$file" || return 1; done; }
listed() { test "$(ls "$to" | LC_ALL=C sort | tr '\n' ' ')" = "$names "; }
wait_for() { for _ in $(seq 100); do "$@" 2>/dev/null && return; sleep 0.1; done; return 1; }

# Another program or person has the folder already.
mkdir -p "$to" && echo mine >"$to/mine.txt"
wine "$setup" /S; code=$?
ok "a folder with other files is refused, and stays" test "$code $(ls "$to")" = "2 mine.txt"
rm "$to/mine.txt"

wine "$setup" /S '/D=C:\other'; code=$?
ok "a new installation ends well" test "$code" = 0
ok "only the known files are there" listed
ok "no other folder, also with /D" no test -e "$WINEPREFIX/drive_c/other"
ok "the programs have the same bytes" same
ok "the start menu has the app" test -f "$link"
ok "the list of programs has the version" test "$(value DisplayVersion)" = "$(strings -el "$setup" | grep -A1 -m1 '^ProductVersion$' | tail -1)"
ok "the path of the removal has quotes" test "$(value UninstallString)" = "\"C:\\users\\$(id -un)\\AppData\\Local\\Programs\\HonkDB\\uninstall.exe\""
ok "nothing is there for all users" no wine reg query "${key/HKCU/HKLM}"

# The things of the person.
honk=$to/honk.exe
wine "$honk" demo "C:\\users\\$(id -un)\\shop.honk" >/dev/null 2>&1
mkdir -p "$user/AppData/Roaming/HonkDB" "$user/AppData/Local/HonkDB" "$user/.honk"
for folder in AppData/Roaming/HonkDB AppData/Local/HonkDB .honk; do echo keep >"$user/$folder/keep"; done
before=$(cd "$user" && sha256sum shop.honk AppData/*/HonkDB/keep .honk/keep)
kept() { test "$before" = "$(cd "$user" && sha256sum shop.honk AppData/*/HonkDB/keep .honk/keep)"; }

wine "$honk" serve "C:\\users\\$(id -un)\\shop.honk" --listen 127.0.0.1:7655 >log 2>&1 &
wait_for grep -q start log
sums=$(sha256sum "$to"/*)
wine "$other" /S; code=$?
ok "an update while honk runs is refused, and changes nothing" test "$code$sums" = "2$(sha256sum "$to"/*)"
wine "$to/uninstall.exe" /S; sleep 2
ok "a removal while honk runs changes nothing" test "$sums" = "$(sha256sum "$to"/*)"
wineserver -k; wait

wine "$other" /S; code=$?
ok "an update ends well" test "$code" = 0
ok "after the update, only the known files are there" listed
ok "the update keeps databases, settings and keys" kept

# A copy of the removal in a folder of the person removes nothing there.
mkdir "$user/other" && cp "$to/uninstall.exe" "$user/other"
echo mine >"$user/other/README.md"
wine "$user/other/uninstall.exe" /S "_?=C:\\users\\$(id -un)\\other"
wait_for no test -e "$to/honk.exe"; sleep 1
ok "a copied removal changes nothing in its folder" test "$(ls "$user/other" | tr '\n' ' ')" = "README.md uninstall.exe "
wine "$setup" /S
wine "$user/other/uninstall.exe" /S
wait_for no test -e "$to/honk.exe"; sleep 1
ok "also without the option" test "$(ls "$user/other" | tr '\n' ' ')" = "README.md uninstall.exe "
wine "$setup" /S

echo mine >"$to/mine.txt"
wine "$to/uninstall.exe" /S
wait_for no test -e "$to/uninstall.exe"; sleep 1
ok "the removal keeps a file that is not ours" test "$(ls "$to")" = mine.txt
ok "the start menu and the list are clean" no eval "test -e '$link' || wine reg query '$key'"
ok "the removal keeps databases, settings and keys" kept
rm "$to/mine.txt"
wine "$setup" /S && wine "$to/uninstall.exe" /S
ok "a second removal leaves no folder" wait_for no test -e "$to"
exit "$failed"
