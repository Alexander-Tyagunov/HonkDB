"""Attack tests of scripts/examples.py. They never start lobster or a real cloud tool.

Each program here is a stand-in: a short script in a temporary folder that writes down that it was called.
"""

import contextlib
import io
import json
import os
import socket
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
import examples

GOOD = "lobster check shop.lobster"
CALLED = '#!/bin/bash\nprintf "%s\\n" "$0 $*" >> "{log}"\n'
TOOLS = ("aws az gcloud terraform curl wget ssh brew apt npm pip cargo rustup sudo doas launchctl systemctl docker rm "
         "sh bash zsh env xargs eval python3 node open osascript lobster").split()

# {bin} is the folder with the stand-ins.
REFUSED = [
    # Cloud tools, installation, package managers, rights, services and deletion.
    "aws s3 ls", "az login", "gcloud auth list", "terraform apply", "curl https://example.com", "ssh db.example.com",
    "brew install lobster", "apt install lobster", "npm ci", "pip install lobster", "cargo install lobster",
    "sudo lobster check shop.lobster", "launchctl list", "systemctl start lobster", "docker run lobster",
    "rm shop.lobster",
    # Ways around the list.
    "sh -c 'aws s3 ls'", "bash -c 'aws s3 ls'", "zsh -c 'aws s3 ls'", "env aws s3 ls",
    "env lobster check shop.lobster", "xargs aws", "eval 'aws s3 ls'", "python3 -c 'print(1)'", "sh script.sh",
    "source script.sh", ". script.sh", "./lobster check shop.lobster", "{bin}/aws s3 ls",
    "{bin}/lobster check shop.lobster", "../lobster check shop.lobster", "alias lobster=aws", "exec aws", "command aws",
    "\\lobster check shop.lobster", "'aws' s3 ls", "LOBSTER_KEY_FILE=key lobster check shop.lobster",
    "PATH={bin} lobster check shop.lobster", "Lobster check shop.lobster", "lobster.sh check shop.lobster",
    # Characters of a shell.
    "lobster check shop.lobster; aws s3 ls", "lobster check shop.lobster && aws s3 ls",
    "lobster check shop.lobster || aws s3 ls", "lobster check shop.lobster | aws", "lobster check shop.lobster & aws",
    "lobster check $(aws s3 ls)", "lobster check `aws s3 ls`", "lobster check <(aws s3 ls)", "lobster check $HOME",
    "lobster check shop.lobster > a.txt", "lobster check < shop.lobster", 'lobster check "$(aws s3 ls)"',
    "lobster check *.lobster", "lobster check {a,b}.lobster", "lobster check shop.lobster # aws",
    "lobster check 'shop.lobster", "lobster check 'shop'.lobster", "lobster check  shop.lobster",
    " lobster check shop.lobster", "lobster check shop.lobster ", "lobster check\tshop.lobster",
    "lobster\u00a0check shop.lobster", "",
    # Files outside of the folder.
    "lobster check /etc/passwd", "lobster check ../shop.lobster", "lobster check ~/shop.lobster",
    "lobster check a/b.lobster", "lobster check '/etc/passwd'", "lobster check '~/shop.lobster'", "lobster check ..",
    "lobster check .", "lobster check -", "lobster export shop.lobster orders --output /tmp/a.csv",
    # Commands and options that are not in the list.
    "lobster", "lobster serve shop.lobster", "lobster mcp shop.lobster", "lobster token add shop.lobster claude",
    "lobster token remove shop.lobster claude", "lobster purge shop.lobster users 7", "lobster upgrade shop.lobster",
    "lobster restore a.lobster b.lobster --replace", "lobster repair shop.lobster --remove",
    "lobster key new lobster.key", "lobster history shop.lobster --keep none",
    "lobster check shop.lobster --key-file lobster.key", "lobster check shop.lobster --help",
    "lobster check --key-file=lobster.key shop.lobster", "lobster history shop.lobster --limit",
    "lobster history shop.lobster --limit 5 --limit 6", "lobster history shop.lobster --limit -1",
    "lobster check shop.lobster other.lobster", "lobster query shop.lobster", "lobster query shop.lobster '--role'",
    "lobster query shop.lobster ''", "lobster history shop.lobster customers x",
]


class TestRefusals(unittest.TestCase):
    """Each mark goes through the complete program. `start` only notes a call, and starts nothing."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        (self.root / "docs").mkdir()
        self.bin, self.log = self.root / "bin", self.root / "called"
        self.bin.mkdir()
        for name in TOOLS:
            (self.bin / name).write_text(CALLED.format(log=self.log), "utf-8")
            (self.bin / name).chmod(0o700)
        self.page, self.marks = self.root / "docs" / "page.md", self.root / "marks.json"
        self.start = mock.Mock(return_value=(0, ""))
        for change in (
            mock.patch.object(examples, "ROOT", self.root),
            mock.patch.object(examples, "MARKS", self.marks),
            mock.patch.object(examples, "start", self.start),
            mock.patch.object(examples, "can_block", lambda: None),
            mock.patch.object(examples, "program", lambda: self.bin / "lobster"),
            mock.patch.object(examples.docs, "documents", lambda: [self.page]),
            mock.patch.dict(os.environ, {"PATH": str(self.bin)}),
        ):
            change.start()
            self.addCleanup(change.stop)

    def run_marks(self, commands, marks):
        """The commands in the page, and the marks. It returns the message of an error, or None."""
        self.page.write_text("# A\n\n" + "\n\n".join(f"```bash\n{c}\n```" for c in commands) + "\n", "utf-8")
        self.marks.write_text(json.dumps(marks), "utf-8")
        with contextlib.redirect_stdout(io.StringIO()):
            try:
                examples.main(["run"])
            except SystemExit as end:
                return str(end.code)
        return None

    def assert_no_call(self):
        self.start.assert_not_called()
        self.assertFalse(self.log.exists())

    def mark(self, command):
        return {"page": "docs/page.md", "command": command}

    def test_the_grammar_refuses_each_way(self):
        for command in REFUSED:
            command = command.replace("{bin}", str(self.bin))
            with self.subTest(command=command):
                with self.assertRaises(examples.Refused):
                    examples.arguments(command)

    def test_a_marked_bad_example_stops_all(self):
        for command in REFUSED:
            command = command.replace("{bin}", str(self.bin))
            with self.subTest(command=command):
                # The good one is first, and does not run either.
                error = self.run_marks([GOOD, command], [self.mark(GOOD), self.mark(command)])
                self.assertIsNotNone(error)
                self.assert_no_call()

    def test_an_example_without_a_mark_does_not_run(self):
        self.assertIsNone(self.run_marks([GOOD, "aws s3 ls"], []))
        self.assert_no_call()
        self.assertIsNone(self.run_marks([GOOD, "lobster demo a.lobster"], [self.mark(GOOD)]))
        self.assertEqual([call.args[1] for call in self.start.call_args_list], [["check", "shop.lobster"]])

    def test_a_mark_must_fit_the_page(self):
        other = "lobster demo shop.lobster"
        for marks in (
            [self.mark(other)],
            [self.mark(GOOD), self.mark(GOOD)],
            [{"page": "docs/other.md", "command": GOOD}],
            [{"page": "../docs/page.md", "command": GOOD}],
            [self.mark(GOOD) | {"shell": True}],
            [{"page": "docs/page.md"}],
            [{"page": "docs/page.md", "command": ["lobster", "check", "shop.lobster"]}],
            [GOOD],
            {"all": True},
        ):
            with self.subTest(marks=marks):
                self.assertIsNotNone(self.run_marks([GOOD], marks))
                self.assert_no_call()

    def test_a_block_with_two_lines_is_not_an_example(self):
        self.assertIsNotNone(self.run_marks([GOOD + "\naws s3 ls"], [self.mark(GOOD)]))
        self.assert_no_call()

    def test_only_run_starts_programs(self):
        self.page.write_text(f"# A\n\n```bash\n{GOOD}\n```\n", "utf-8")
        self.marks.write_text(json.dumps([self.mark(GOOD)]), "utf-8")
        for command in ([], ["list"], ["run", "all"], ["check"]):
            with self.subTest(command=command), contextlib.redirect_stdout(io.StringIO()):
                with contextlib.suppress(SystemExit):
                    examples.main(command)
                self.assert_no_call()


class TestWithoutSandbox(unittest.TestCase):
    def test_no_sandbox_means_no_run(self):
        for change in (mock.patch.object(examples, "SANDBOX", "/does/not/exist"),
                       mock.patch.object(examples.sys, "platform", "linux")):
            with change, self.assertRaises(examples.Refused):
                examples.can_block()


STAND_IN = r"""#!/bin/bash
printf '%s\n' "$*" >> "$HOME/calls"
case "$1" in
environment) export -p ;;
connect) exec 3<>"/dev/tcp/127.0.0.1/$2" && echo connected ;;
program) /usr/bin/true && echo started ;;
write) echo text > "$2" && echo written ;;
read) read -r line < "$2" && echo "$line" ;;
slow) while ((SECONDS < 20)); do :; done ;;
child) while ((SECONDS < 20)); do :; done & echo "child $!" ;;
esac
"""
# The stand-in is a script, so the sandbox must also permit the program that reads it.
SCRIPT = '(allow process-exec* (literal "/bin/bash"))'


@unittest.skipUnless(sys.platform == "darwin", "the sandbox is a part of macOS")
class TestStart(unittest.TestCase):
    """`start` with a stand-in in the place of lobster."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.outside = Path(temporary.name).resolve()
        stand_in = self.outside / "stand-in"
        stand_in.write_text(STAND_IN, "utf-8")
        place = examples.folder(stand_in)
        self.root = place.__enter__()
        self.addCleanup(place.__exit__, None, None, None)

    def start(self, *given, rules="", **options):
        code, output = examples.start(self.root, list(given), more_rules=SCRIPT + rules, **options)
        # Without this line, a stand-in that never started would look like a refusal.
        self.assertIn(" ".join(given), (self.root / "home" / "calls").read_text("utf-8").splitlines())
        return code, output

    def test_the_environment_is_new(self):
        names = ("AWS_ACCESS_KEY_ID AWS_PROFILE AZURE_CONFIG_DIR GOOGLE_APPLICATION_CREDENTIALS GH_TOKEN HTTPS_PROXY "
                 "https_proxy SSH_AUTH_SOCK LOBSTER_KEY_FILE CLOUDSDK_CONFIG DYLD_INSERT_LIBRARIES BASH_ENV").split()
        with mock.patch.dict(os.environ, {name: "marker" for name in names}):
            code, output = self.start("environment")
        self.assertEqual(code, 0, output)
        self.assertNotIn("marker", output)
        found = {line.split()[2].split("=")[0] for line in output.splitlines() if line.startswith("declare -x ")}
        # The shell of the stand-in adds the last four itself.
        self.assertLessEqual(found, {"PATH", "HOME", "TMPDIR", "PWD", "OLDPWD", "SHLVL", "_"})
        self.assertIn(f'PATH="{self.root}/bin"', output)
        self.assertEqual([path.name for path in (self.root / "bin").iterdir()], ["lobster"])

    def test_the_network_is_blocked(self):
        with socket.create_server(("127.0.0.1", 0)) as server:
            server.settimeout(1)
            port = server.getsockname()[1]
            _, output = self.start("connect", str(port))
            self.assertNotIn("connected", output)
            with self.assertRaises(socket.timeout):
                server.accept()
            # The same stand-in gets through with the network, so the test above can fail.
            _, output = self.start("connect", str(port), rules="(allow network*)")
            self.assertIn("connected", output)

    def test_no_other_program_starts(self):
        _, output = self.start("program", rules="(allow process-fork)")
        self.assertNotIn("started", output)

    def test_files_outside_of_the_folder_are_closed(self):
        secret, new = self.outside / "secret", self.outside / "new"
        secret.write_text("marker\n", "utf-8")
        self.assertNotIn("marker", self.start("read", str(secret))[1])
        self.start("write", str(new))
        self.assertFalse(new.exists())
        self.start("write", str(self.root / "bin" / "aws"))
        self.assertFalse((self.root / "bin" / "aws").exists())
        self.assertIn("written", self.start("write", "a.txt")[1])

    def test_the_time_limit_stops_the_program(self):
        before = time.monotonic()
        code, _ = self.start("slow", seconds=2)
        self.assertIsNone(code)
        self.assertLess(time.monotonic() - before, 10)

    def test_no_child_can_start(self):
        self.assertNotRegex(self.start("child")[1], r"child \d")

    def test_a_child_does_not_stay(self):
        code, output = self.start("child", rules="(allow process-fork)")
        self.assertEqual(code, 0, output)
        child = int(output.split("child ")[1].split()[0])
        for _ in range(50):
            try:
                os.kill(child, 0)
            except ProcessLookupError:
                return
            time.sleep(0.1)
        self.fail("the child is still there")


if __name__ == "__main__":
    unittest.main()
