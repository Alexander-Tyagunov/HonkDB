#!/bin/bash
# Makes one machine with LobsterDB in AWS, from your computer:
#
#   create-aws.sh NAME PACKAGE.deb --region REGION [--size small|medium|large] [--disk GB] [--zone ZONE] [--key FILE]
#                 [--plan | --continue]
#
# --plan shows what it would make, and makes nothing. Without it, the script shows the same and asks first.
# --continue goes on with a setup that stopped in the middle. --key is your SSH key, with its public part in FILE.pub.
# AWS makes all parts from aws.yaml together, as one stack. When one part fails, AWS removes the others again.
# The script itself never deletes anything: it shows the commands for that.
# It has not run on AWS yet, only in tests without an account: see packaging/README.md.
set -Eeuo pipefail
fail() { echo "error: $1" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
name=${1:-} package=${2:-}
[[ $name =~ ^[a-z]([-a-z0-9]{0,18}[a-z0-9])?$ ]] || fail "NAME needs 1 to 20 small letters, digits and hyphens, and a letter first"
[[ -f $package ]] || fail "there is no package '$package'"
# The name goes into a command on the machine.
[[ $(basename "$package") =~ ^[A-Za-z0-9][A-Za-z0-9._+~-]*$ ]] || fail "the file name of the package has a character that is not permitted"
shift 2
region='' size=small disk_size=20 zone='' key=~/.ssh/id_ed25519 plan='' more=''
while (($#)); do
    case $1 in
    --plan) plan=yes; shift; continue ;;
    --continue) more=yes; shift; continue ;;
    --region | --size | --disk | --zone | --key) (($# > 1)) || fail "$1 needs a value" ;;
    *) fail "unknown option $1" ;;
    esac
    case $1 in --region) region=$2 ;; --size) size=$2 ;; --disk) disk_size=$2 ;; --zone) zone=$2 ;; --key) key=$2 ;; esac
    shift 2
done
[[ $region =~ ^[a-z]{2}(-[a-z]+)+-[0-9]+$ ]] || fail "--region needs a region, for example us-east-1"
[[ -z $zone || $zone =~ ^"$region"[a-z]$ ]] || fail "'$zone' is not a zone of $region"
[[ $disk_size =~ ^[0-9]{1,5}$ ]] && ((10#$disk_size >= 10 && 10#$disk_size <= 16384)) || fail "--disk needs a number of GB from 10 to 16384"
# ARM machines. The disk gp3 has 3000 IOPS and 125 MiB/s in its price.
case $size in small) machine=t4g.medium ;; medium) machine=m7g.large ;; large) machine=m7g.xlarge ;;
*) fail "--size is small, medium or large" ;; esac
[[ $package == *_arm64.deb ]] || fail "$machine needs the package for arm64"
[[ -f $key && -f $key.pub ]] || fail "there is no SSH key $key with $key.pub. Make one with ssh-keygen -t ed25519, or name yours with --key"
public=$(cat "$key.pub")
[[ $public =~ ^ssh-(ed25519|rsa)\ [A-Za-z0-9+/=]+ ]] || fail "AWS takes only a public key of the kind ed25519 or rsa, in one line, and not $key.pub"
public=${BASH_REMATCH[0]} # without the comment, which can have the name of a person

cat >&2 <<X
This makes in the region $region of your AWS account, and it costs money from the first hour:
  machine   $name ($machine, Debian 12), with a public address that lets nobody in
  disks     10 GB for the system, and $name-data with $disk_size GB for the database (gp3, encrypted)
  bucket    for the backups, with a name from AWS: not public, 30 days, and 7 more days for old versions
  role      which can only add files to this bucket
  network   of its own, which lets in only SSH through an endpoint of AWS, and your public key from $key.pub
Whoever can read all buckets of the account can read the backups. Use an account only for LobsterDB, if you can.
X
[[ -z $plan ]] || exit 0

a() { AWS_PAGER='' aws --region "$region" --output text "$@"; }
version=$(aws --version 2>&1) || fail "the AWS CLI does not start"
[[ $version =~ aws-cli/2\.([0-9]+)\. ]] && ((BASH_REMATCH[1] >= 12)) || fail "this needs the AWS CLI 2.12 or later"
account=$(a sts get-caller-identity --query Account) || fail "you are not signed in to AWS"
echo "  account   $account" >&2
read -rp "Make all of this? Write the name of the database: " answer
[[ $answer == "$name" ]] || fail "nothing was made"

files=$(mktemp -d)
trap 'rm -r "$files"' EXIT
# Prints "none", or the status of the stack and "ours" or "other".
state() {
    local tag="Stacks[0].[StackStatus, Tags[?Key=='lobsterdb-setup'] | [0].Value]" list
    if list=$(a cloudformation describe-stacks --stack-name "$name" --query "$tag" 2>"$files/state.log"); then
        if [[ $list == *[[:space:]]"$name" ]]; then echo "${list%%[[:space:]]*} ours"; else echo "${list%%[[:space:]]*} other"; fi
    elif grep -q "does not exist" "$files/state.log"; then
        echo none
    else
        cat "$files/state.log" >&2
        return 1
    fi
}
part() { a cloudformation describe-stacks --stack-name "$name" --query "Stacks[0].Outputs[?OutputKey=='$1'].OutputValue | [0]"; }
clean_up() {
    local to="--region $region" machine data bucket
    machine=$(part Machine) data=$(part Data) bucket=$(part Backups)
    echo "To remove what this setup made, run these lines yourself, one after the other. They stop the database first:"
    echo "  aws ec2 stop-instances $to --instance-ids $machine"
    echo "  aws ec2 wait instance-stopped $to --instance-ids $machine"
    echo "  aws cloudformation update-termination-protection $to --no-enable-termination-protection --stack-name $name"
    echo "  aws cloudformation delete-stack $to --stack-name $name"
    echo "  aws cloudformation wait stack-delete-complete $to --stack-name $name"
    echo "The disk with the database and the bucket with the backups are still there, and cost money. This deletes the disk for good:"
    echo "  aws ec2 delete-volume $to --volume-id $data"
    echo "Delete the bucket $bucket in the S3 console: first \"Empty\", and then \"Delete\"."
}
stopped() {
    trap - ERR
    # An error inside $(...) comes here two times, and only the second time counts.
    ((BASH_SUBSHELL == 0)) || exit 1
    echo "error: the setup is not finished. The cause is above" >&2
    echo "To go on, run the same command again with --continue." >&2
    clean_up >&2 || true
    exit 1
}
# A stack that is there: wait until it is ready, or say why it failed. With its id, AWS also answers after it removed the stack.
ready() { # STACK
    echo "AWS makes the parts now. This can take ten minutes." >&2
    if a cloudformation wait stack-create-complete --stack-name "$1"; then return; fi
    a cloudformation describe-stack-events --stack-name "$1" \
        --query "StackEvents[?ResourceStatus=='CREATE_FAILED'].[LogicalResourceId, ResourceStatusReason]" >&2 || true
    now=$(state) || now=unknown
    case $now in
    none) fail "AWS could not make all parts, and removed the others. The cause is above. For a zone without a free machine, use --zone" ;;
    CREATE_IN_PROGRESS* | CREATE_COMPLETE* | unknown) fail "the answer of AWS did not come. Run the same command again with --continue" ;;
    *) fail "the stack $name has the state ${now% *}. Look at it in the CloudFormation console of $region" ;;
    esac
}

now=$(state) || fail "cannot look at the stacks in $region"
[[ $now != *other ]] || fail "there is a stack $name that this script did not make. Use another NAME. Nothing was made"
case $now in
none)
    [[ -z $more ]] || fail "there is no setup $name in $region to go on with"
    # A fixed image: with "the newest one" in the stack, a later change of the stack could replace the machine.
    image=$(a ssm get-parameter --name /aws/service/debian/release/12/latest/arm64 --query Parameter.Value) || fail "cannot find the image of Debian"
    root=$(a ec2 describe-images --image-ids "$image" --query 'Images[0].RootDeviceName') || fail "cannot read the image $image"
    # With a wrong name, AWS adds one more disk, and the system disk stays without encryption.
    [[ $root == /dev/* ]] || fail "the image $image has no name for its disk"
    if [[ -z $zone ]]; then
        zone=$(a ec2 describe-instance-type-offerings --location-type availability-zone \
            --filters "Name=instance-type,Values=$machine" --query 'sort(InstanceTypeOfferings[].Location) | [0]') || fail "cannot read the zones"
        [[ $zone =~ ^"$region"[a-z]$ ]] || fail "$region has no machines of the type $machine"
    fi
    stack=$(a cloudformation create-stack --stack-name "$name" --template-body "file://$here/aws.yaml" \
        --capabilities CAPABILITY_IAM --on-failure DELETE --tags "Key=lobsterdb-setup,Value=$name" \
        --parameters "ParameterKey=Image,ParameterValue=$image" "ParameterKey=RootDevice,ParameterValue=$root" \
        "ParameterKey=MachineType,ParameterValue=$machine" "ParameterKey=Zone,ParameterValue=$zone" \
        "ParameterKey=DiskSize,ParameterValue=$((10#$disk_size))" "ParameterKey=PublicKey,ParameterValue=$public" \
        --query StackId) || fail "the answer of AWS is above. If the stack $name exists now, run the same command again with --continue"
    ready "$stack"
    ;;
"CREATE_IN_PROGRESS ours" | "CREATE_COMPLETE ours")
    if [[ -z $more ]]; then
        echo "There is a setup with the name $name already. To go on with it, run the same command with --continue." >&2
        [[ $now != CREATE_COMPLETE* ]] || clean_up >&2
        exit 1
    fi
    [[ $now == CREATE_COMPLETE* ]] || ready "$name"
    ;;
*) fail "the stack $name has the state ${now% *}. Look at it in the CloudFormation console of $region" ;;
esac

trap stopped ERR
# Without this, one wrong command can take away the machine. It comes now, because AWS must be able to remove a stack that failed.
a cloudformation update-termination-protection --enable-termination-protection --stack-name "$name" >/dev/null
{ id=$(part Machine) && data=$(part Data) && bucket=$(part Backups); } || stopped
[[ $id =~ ^i-[0-9a-f]+$ && $data =~ ^vol-[0-9a-f]+$ && $bucket =~ ^[a-z0-9.-]+$ && $bucket != None ]] ||
    { echo "error: the stack $name does not name its parts" >&2; stopped; }
# The endpoint finds the machine by its id, so the first key of the machine is the right one.
at=(-i "$key" -o IdentitiesOnly=yes -o "ProxyCommand=aws ec2-instance-connect open-tunnel --region $region --instance-id $id" -o StrictHostKeyChecking=accept-new
    -o ForwardAgent=no)
echo "Waiting until the machine answers. This can take two minutes." >&2
for try in $(seq 12); do
    if ssh "${at[@]}" "admin@$id" true 2>"$files/ssh.log"; then break; fi
    if ((try == 12)); then cat "$files/ssh.log" >&2; echo "error: SSH does not answer. Look if the machine runs" >&2; stopped; fi
    sleep "${WAIT:-10}"
done
ssh "${at[@]}" "admin@$id" 'mkdir -p lobster-setup'
cat >"$files/upload.conf" <<X
export AWS_DEFAULT_REGION=$region
upload() { aws s3 cp --only-show-errors "\$1" s3://$bucket/backups/; }
X
# A new machine can load its own updates at the same time, so apt must wait for them.
echo 'DPkg::Lock::Timeout "300";' >"$files/apt.conf"
scp "${at[@]}" "$package" "$here/setup-machine.sh" "$files/upload.conf" "$files/apt.conf" "admin@$id:lobster-setup/"
# The AWS CLI of Debian gets the security updates of Debian.
ssh "${at[@]}" "admin@$id" "set -e
cloud-init status --wait >/dev/null || true
wait='env APT_CONFIG=lobster-setup/apt.conf DEBIAN_FRONTEND=noninteractive'
sudo \$wait apt-get update -q
sudo \$wait apt-get install -y -q awscli unattended-upgrades
sudo env APT_CONFIG=\$PWD/lobster-setup/apt.conf bash lobster-setup/setup-machine.sh /dev/disk/by-id/nvme-Amazon_Elastic_Block_Store_${data/-/} lobster-setup/$(basename "$package") lobster-setup/upload.conf"
# The machine cannot look into the bucket, so your own account looks.
list=$(a s3api list-objects-v2 --bucket "$bucket" --prefix backups/main- --max-items 1 --query 'Contents[].Key') || stopped
if [[ $list != *main-*.lobster* ]]; then echo "error: there is no backup in the bucket $bucket" >&2; stopped; fi
cat <<X
The database $name runs, and its first backup is in the bucket $bucket.
Log in:  ssh -i $(printf %q "$key") -o ProxyCommand='aws ec2-instance-connect open-tunnel --region $region --instance-id $id' admin@$id
X
