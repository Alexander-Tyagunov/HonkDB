#!/usr/bin/env python3
"""Tests create-aws.sh with false programs aws, ssh and scp, so it needs no account, no network and no money.

The false aws keeps one stack in a file. It cannot find an option or a template that the real AWS refuses, see
packaging/README.md. setup-machine.sh needs a real machine."""

import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
TEMPLATE = (HERE / "aws.yaml").read_text()
FALSE_AWS = r"""#!/bin/bash
if [[ $1 == --version ]]; then echo "aws-cli/${VERSION:-2.31.0} Python/3.13"; exit; fi
printf '%s\n' "aws $*" >>"$STATE/calls"
if [[ -n $BREAK && "$*" == *"$BREAK"* ]]; then echo "a false error" >&2; exit 1; fi
stack=$(cat "$STATE/stack")
case "$*" in
*' get-caller-identity '*) echo 111122223333 ;;
*' ssm get-parameter '*) echo ami-0123456789 ;;
*' describe-images '*) echo "${ROOT:-/dev/xvda}" ;;
*' describe-instance-type-offerings '*) echo us-east-1b ;;
*' describe-stacks '*)
    if [[ -z $stack ]]; then echo "Stack with id shop does not exist" >&2; exit 255; fi
    case "$*" in
    *StackStatus*) printf '%s\n' "$stack" ;;
    *Machine*) echo "${ID:-i-0aaa}" ;;
    *Data*) echo "${DATA:-vol-0bbb}" ;;
    *Backups*) echo shop-backups-xyz ;;
    esac ;;
*' create-stack '*)
    printf 'CREATE_IN_PROGRESS\tshop\n' >"$STATE/stack"
    echo arn:aws:cloudformation:us-east-1:111122223333:stack/shop/1
    if [[ -n $LOST ]]; then exit 1; fi ;;
*' wait stack-create-complete '*)
    if [[ -n $NO_MACHINE ]]; then : >"$STATE/stack"; exit 255; fi
    if [[ -n $NO_ANSWER ]]; then exit 255; fi
    printf 'CREATE_COMPLETE\tshop\n' >"$STATE/stack" ;;
*' describe-stack-events '*) printf 'Machine\tInsufficient capacity\n' ;;
*' list-objects-v2 '*) if [[ -n $NO_BACKUP ]]; then echo None; else echo backups/main-20260101T000000Z.lobster; fi ;;
*' update-termination-protection '*) ;;
*) echo "the test does not know: $*" >&2; exit 1 ;;
esac
"""
FALSE_SSH = r"""#!/bin/bash
printf '%s\n' "${0##*/} $*" >>"$STATE/calls"
if [[ -n $BREAK && "$*" == *"$BREAK"* ]]; then echo "a false error" >&2; exit 1; fi
if [[ ${0##*/} == ssh && "$*" == *' true' ]]; then
    echo x >>"$STATE/tries"
    if (($(grep -c x "$STATE/tries") < ${READY_AT:-1})); then echo "a long error" >&2; exit 255; fi
fi
exit 0
"""


class CreateAws(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        programs = self.folder / "bin"
        programs.mkdir()
        for name, text in {"aws": FALSE_AWS, "ssh": FALSE_SSH, "scp": FALSE_SSH}.items():
            (programs / name).write_text(text)
            (programs / name).chmod(0o755)
        self.package = self.folder / "lobsterdb_1.0.0_arm64.deb"
        self.key = self.folder / "my key"
        for file in [self.package, self.key]:
            file.touch()
        Path(f"{self.key}.pub").write_text("ssh-ed25519 AAAAC3Nza+/= somebody@example.com\n")
        self.new()

    def new(self, stack=""):
        for name in ["calls", "tries"]:
            (self.folder / name).write_text("")
        (self.folder / "stack").write_text(stack)

    def run_it(self, *options, answer="shop", package=None, **settings):
        env = {"PATH": f"{self.folder}/bin:{os.environ['PATH']}", "HOME": str(self.folder), "TMPDIR": str(self.folder),
               "STATE": str(self.folder), "WAIT": "0"}
        command = ["/bin/bash", str(HERE / "create-aws.sh"), "shop", str(package or self.package), "--region", "us-east-1",
                   "--key", str(self.key), *options]
        done = subprocess.run(command, input=answer + "\n", env={**env, **settings}, text=True, timeout=60,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.assertFalse(list(self.folder.glob("tmp*")), "a temporary folder is left")
        return done.returncode, done.stdout

    def calls(self, text=""):
        return [line for line in (self.folder / "calls").read_text().splitlines() if text in line]

    def test_it_makes_one_stack_and_sets_up_the_machine(self):
        code, text = self.run_it("--size", "medium", "--disk", "050")
        self.assertEqual(code, 0, text)
        (create,) = self.calls(" create-stack ")
        for part in ["Key=lobsterdb-setup,Value=shop", "--on-failure DELETE", "ParameterValue=m7g.large", "ParameterValue=us-east-1b",
                     "ParameterKey=DiskSize,ParameterValue=50 ", "ParameterValue=ssh-ed25519 AAAAC3Nza+/= "]:
            self.assertIn(part, create)
        self.assertNotIn("somebody", create, "the comment of the key can have the name of a person")
        self.assertEqual(len(self.calls(" --enable-termination-protection ")), 1)
        text = (self.folder / "calls").read_text()
        self.assertIn("nvme-Amazon_Elastic_Block_Store_vol0bbb lobster-setup/lobsterdb_1.0.0_arm64.deb lobster-setup/upload.conf", text)
        self.assertFalse(re.search("delete-|terminate-", text))

    def test_without_a_yes_it_makes_nothing(self):
        code, text = self.run_it("--plan")
        self.assertEqual((code, self.calls()), (0, []), text)
        for answer in ["", "yes"]:
            code, text = self.run_it(answer=answer)
            self.assertEqual(code, 1, text)
            self.assertIn("111122223333", text)
            self.assertEqual(self.calls(" create-stack "), [])

    def test_wrong_input_calls_nothing(self):
        bad, intel = self.folder / "x_$(id)_arm64.deb", self.folder / "lobsterdb_1.0.0_amd64.deb"
        bad.touch()
        intel.touch()
        for package, options in [(bad, []), (intel, []), (self.folder / "none_arm64.deb", []), (None, ["--disk", "5"]),
                                 (None, ["--disk", "99999"]), (None, ["--size", "huge"]), (None, ["--zone", "eu-west-1a"]),
                                 (None, ["--region", "a;b"]), (None, ["--region"]), (None, ["--other"]), (None, ["--key", "/none"])]:
            code, text = self.run_it(*options, package=package)
            self.assertEqual(code, 1, text)
            self.assertIn("error: ", text)
        code, text = self.run_it(VERSION="1.46.3")
        self.assertIn("2.12 or later", text)
        Path(f"{self.key}.pub").write_text("ecdsa-sha2-nistp256 AAAA\n")
        code, text = self.run_it()
        self.assertIn("ed25519 or rsa", text)
        self.assertEqual(self.calls(), [])

    def test_a_stop_can_go_on(self):
        for at in ["update-termination", "OutputKey=='Data'", "mkdir -p", "upload.conf", "setup-machine.sh /dev", "list-objects"]:
            self.new()
            code, text = self.run_it(BREAK=at)
            self.assertEqual(code, 1, f"{at}: {text}")
            self.assertEqual(text.count("error: the setup is not finished"), 1, text)
            self.assertIn("with --continue", text)
            self.assertIn("aws ec2 stop-instances", text)
            code, text = self.run_it()
            self.assertEqual(code, 1, text)
            self.assertIn("with --continue", text)
            code, text = self.run_it("--continue")
            self.assertEqual(code, 0, f"{at}: {text}")
            self.assertEqual(len(self.calls(" create-stack ")), 1, at)

    def test_a_lost_answer_of_aws_can_go_on(self):
        for lost in ["LOST", "NO_ANSWER"]:
            self.new()
            code, text = self.run_it(**{lost: "yes"})
            self.assertEqual(code, 1, text)
            self.assertIn("with --continue", text)
            code, text = self.run_it("--continue")
            self.assertEqual(code, 0, text)
            self.assertEqual(len(self.calls(" create-stack ")), 1)

    def test_a_zone_without_a_machine_leaves_nothing(self):
        code, text = self.run_it(NO_MACHINE="yes")
        self.assertEqual(code, 1, text)
        self.assertIn("Insufficient capacity", text)
        self.assertIn("removed the others", text)
        code, text = self.run_it("--continue")
        self.assertIn("there is no setup shop", text)
        code, text = self.run_it("--zone", "us-east-1c")
        self.assertEqual(code, 0, text)

    def test_an_error_before_the_stack_makes_nothing(self):
        for settings in [{"BREAK": "describe-stacks"}, {"BREAK": "get-parameter"}, {"BREAK": "offerings"}, {"ROOT": "None"}]:
            code, text = self.run_it(**settings)
            self.assertEqual(code, 1, text)
            self.assertIn("error: ", text)
            self.assertEqual(self.calls(" create-stack "), [])

    def test_a_strange_id_never_goes_into_a_command(self):
        for settings in [{"ID": "i-0a; touch x"}, {"DATA": "vol-0b$(id)"}, {"DATA": "None"}]:
            self.new()
            code, text = self.run_it(**settings)
            self.assertEqual(code, 1, text)
            self.assertIn("does not name its parts", text)
            self.assertEqual(self.calls("ssh ") + self.calls("scp "), [])

    def test_it_never_uses_a_stack_of_somebody_else(self):
        for stack in ["CREATE_COMPLETE\tNone\n", "CREATE_COMPLETE\tshop2\n", "DELETE_FAILED\tshop\n", "UPDATE_COMPLETE\tshop\n"]:
            for options in [[], ["--continue"]]:
                self.new(stack)
                code, text = self.run_it(*options)
                self.assertEqual(code, 1, text)
                self.assertFalse(self.calls(" create-stack ") + self.calls("ssh ") + self.calls("protection"))

    def test_the_errors_of_a_machine_that_starts_are_not_shown(self):
        code, text = self.run_it(READY_AT="4")
        self.assertEqual(code, 0, text)
        self.assertNotIn("a long error", text)
        self.new()
        code, text = self.run_it(READY_AT="99")
        self.assertEqual((code, text.count("a long error")), (1, 1), text)

    def test_no_backup_is_an_error(self):
        code, text = self.run_it(NO_BACKUP="yes")
        self.assertEqual(code, 1, text)
        self.assertIn("there is no backup", text)

    def test_the_template_keeps_all_closed(self):
        inbound = re.findall(r"SecurityGroupIngress: (.*)", TEMPLATE)
        self.assertEqual(inbound, ["[{ IpProtocol: tcp, FromPort: 22, ToPort: 22, SourceSecurityGroupId: !Ref EndpointRules }]"])
        self.assertNotIn("AWS::EC2::SecurityGroupIngress", TEMPLATE)
        self.assertEqual(re.findall(r"Action: (.*?), Resource", TEMPLATE), ["[s3:PutObject, s3:AbortMultipartUpload]"])
        self.assertNotIn("ManagedPolicyArns", TEMPLATE)
        self.assertEqual(TEMPLATE.count("DeletionPolicy: RetainExceptOnCreate"), 2, "the data disk and the backups")
        self.assertEqual(TEMPLATE.count("Encrypted: true"), 2, "both disks")
        self.assertEqual(TEMPLATE.count("HttpTokens: required"), 1)
        self.assertIn("VersioningConfiguration: { Status: Enabled }", TEMPLATE)
        for rule in ["BlockPublicAcls", "BlockPublicPolicy", "IgnorePublicAcls", "RestrictPublicBuckets"]:
            self.assertIn(f"{rule}: true", TEMPLATE)


if __name__ == "__main__":
    unittest.main()
