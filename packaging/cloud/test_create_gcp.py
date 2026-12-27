#!/usr/bin/env python3
"""Tests create-gcp.sh with a false gcloud, so it needs no account, no network and no money.

The false gcloud keeps the names of the things that it "made" in a file. It can fail at each change, before or after
the effect, as a lost connection does. setup-machine.sh needs a real machine, see packaging/README.md."""

import os
import subprocess
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
MARK = "lobsterdb-setup-shop"
ALL = {"networks", "firewall-rules", "service-accounts", "buckets", "disks", "instances"}
FALSE_GCLOUD = r"""#!/bin/bash
printf '%s\n' "$*" >>"$STATE/calls"
args=("$@") kind='' name='' mark=''
for ((i = 0; i < $#; i++)); do
    case ${args[i]} in
    list) grep "^${args[i - 1]} " "$STATE/things" | cut -d ' ' -f 2- | tr ' ' '\t'; exit 0 ;;
    create) kind=${args[i - 1]} name=${args[i + 1]} ;;
    --description=*) mark=${args[i]#*=} ;;
    --labels=setup=*) mark=${args[i]#*=*=} ;;
    esac
done
case "$*" in
*' storage ls '*) test -n "$NO_BACKUP" || echo gs://b/main-20260101T000000Z.lobster; exit 0 ;;
*--command=true)
    tries=$(($(cat "$STATE/tries") + 1))
    echo "$tries" >"$STATE/tries"
    if ((tries < READY_AT)); then echo "a long error, try $tries" >&2; exit 1; fi ;;
esac
number=$(($(cat "$STATE/number") + 1))
echo "$number" >"$STATE/number"
if [[ $number == "$BREAK_AT" && $BREAK == before ]]; then exit 1; fi
if [[ -n $kind ]]; then
    if grep -q "^$kind " "$STATE/things"; then echo "$kind exists" >&2; exit 1; fi
    zone=''
    if [[ $kind == instances ]]; then
        zone='us-central1-a '
        case "$*" in *--create-disk=*) echo "disks shop-data $zone$mark" >>"$STATE/things" ;; esac
    fi
    echo "$kind $name $zone$mark" >>"$STATE/things"
fi
if [[ $number == "$BREAK_AT" ]]; then exit 1; fi
exit 0
"""


class Cloud:
    """A project with nothing in it."""

    def __init__(self, folder):
        self.folder = Path(tempfile.mkdtemp(dir=folder))
        programs = self.folder / "bin"
        programs.mkdir()
        # The script refuses root, and a test in a container can be root.
        for name, text in {"gcloud": FALSE_GCLOUD, "id": "#!/bin/sh\necho 1000\n"}.items():
            (programs / name).write_text(text)
            (programs / name).chmod(0o755)
        self.package = self.folder / "lobsterdb_1.0.0_arm64.deb"
        self.package.touch()
        for name, text in {"things": "", "calls": "", "tries": "0", "number": "0"}.items():
            (self.folder / name).write_text(text)

    def run(self, *options, answer="shop", package=None, **settings):
        env = {"PATH": f"{self.folder}/bin:{os.environ['PATH']}", "HOME": str(self.folder), "TMPDIR": str(self.folder),
               "STATE": str(self.folder), "WAIT": "0", "BREAK_AT": "", "BREAK": "", "NO_BACKUP": "", "READY_AT": "1"}
        command = ["/bin/bash", str(HERE / "create-gcp.sh"), "shop", str(package or self.package), "--project", "my-project", *options]
        done = subprocess.run(command, input=answer + "\n", env={**env, **settings}, text=True, timeout=60,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        return done.returncode, done.stdout

    def things(self):
        return [line.split()[0] for line in (self.folder / "things").read_text().splitlines()]

    def number(self):
        return int((self.folder / "number").read_text())


class CreateGcp(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.cloud = lambda: Cloud(folder.name)

    def test_it_makes_each_thing_once(self):
        cloud = self.cloud()
        code, text = cloud.run()
        self.assertEqual(code, 0, text)
        self.assertEqual(sorted(cloud.things()), sorted(ALL))
        self.assertFalse(list(cloud.folder.glob("tmp*")), "a temporary folder is left")

    def test_the_machine_and_the_bucket_stay_closed(self):
        cloud = self.cloud()
        cloud.run()
        calls = (cloud.folder / "calls").read_text()
        self.assertIn("--source-ranges=35.235.240.0/20", calls)
        self.assertEqual(calls.count("firewall-rules create"), 1)
        self.assertIn("--rules=tcp:22 ", calls)
        self.assertIn("--public-access-prevention", calls)
        self.assertEqual(calls.count("--role="), 1)
        self.assertIn("--role=roles/storage.objectCreator", calls)
        self.assertNotIn(" delete ", calls)

    def test_without_a_yes_it_makes_nothing(self):
        for options, answer in [(["--plan"], "shop"), ([], ""), ([], "yes")]:
            cloud = self.cloud()
            cloud.run(*options, answer=answer)
            self.assertEqual((cloud.folder / "calls").read_text(), "")

    def test_wrong_input_calls_nothing(self):
        cloud = self.cloud()
        bad = cloud.folder / "x_$(id)_arm64.deb"
        bad.touch()
        intel = cloud.folder / "lobsterdb_1.0.0_amd64.deb"
        intel.touch()
        for package, options in [(bad, []), (intel, []), (cloud.folder / "none_arm64.deb", []), (None, ["--disk", "5"]),
                                 (None, ["--size", "huge"]), (None, ["--zone", "a;b"]), (None, ["--zone"]), (None, ["--other"])]:
            code, text = cloud.run(*options, package=package)
            self.assertEqual(code, 1, text)
            self.assertIn("error: ", text)
        self.assertEqual((cloud.folder / "calls").read_text(), "")

    def test_a_stop_at_each_change_can_go_on(self):
        whole = self.cloud()
        whole.run()

        def stop(number, when):
            cloud = self.cloud()
            code, text = cloud.run(BREAK_AT=str(number), BREAK=when)
            if code:
                made = cloud.things()
                # The first change only switches on the services of Google, and there the error of gcloud says enough.
                if number > 1:
                    self.assertIn("with --continue" if made else "Nothing was made", text)
                self.assertEqual(text.count("\n  gcloud "), len(made), text)
                if made:
                    before = cloud.number()
                    code, text = cloud.run()
                    self.assertEqual(code, 1, text)
                    self.assertIn("with --continue", text)
                    self.assertEqual(cloud.number(), before + 1, "only the services, which are safe to repeat")
                code, text = cloud.run(*(["--continue"] if made else []))
            self.assertEqual(code, 0, f"{when} {number}: {text}")
            self.assertEqual(sorted(cloud.things()), sorted(ALL), f"{when} {number}")

        with ThreadPoolExecutor(4) as pool:
            places = [(number, when) for number in range(1, whole.number() + 1) for when in ("before", "after")]
            self.assertGreater(len(places), 20)
            for result in [pool.submit(stop, *place) for place in places]:
                result.result()

    def test_it_never_uses_a_thing_of_somebody_else(self):
        for line in ["networks shop my own network", "disks shop-data us-central1-a mine", f"buckets shop-backups-my-project {MARK}2"]:
            for options in [[], ["--continue"]]:
                cloud = self.cloud()
                (cloud.folder / "things").write_text(line + "\n")
                code, text = cloud.run(*options)
                self.assertEqual(code, 1, text)
                self.assertIn("not made by this script", text)
                self.assertEqual(len(cloud.things()), 1)

    def test_another_zone_is_an_error(self):
        cloud = self.cloud()
        cloud.run()
        code, text = cloud.run("--zone", "us-central1-b", "--continue")
        self.assertEqual(code, 1, text)
        self.assertIn("is in another zone: us-central1-a", text)

    def test_the_errors_of_a_machine_that_starts_are_not_shown(self):
        code, text = self.cloud().run(READY_AT="4")
        self.assertEqual(code, 0, text)
        self.assertNotIn("a long error", text)
        code, text = self.cloud().run(READY_AT="99")
        self.assertEqual(code, 1, text)
        self.assertEqual(text.count("a long error"), 1)
        self.assertIn("a long error, try 12", text)

    def test_no_backup_is_an_error(self):
        code, text = self.cloud().run(NO_BACKUP="yes")
        self.assertEqual(code, 1, text)
        self.assertIn("there is no backup", text)


if __name__ == "__main__":
    unittest.main()
