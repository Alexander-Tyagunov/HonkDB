#!/bin/bash
# Makes one Google Cloud machine with LobsterDB, from your computer:
#
#   create-gcp.sh NAME PACKAGE.deb --project ID [--size small|medium|large] [--disk GB] [--zone ZONE] [--plan | --continue]
#
# --plan shows what it would make, and makes nothing. Without it, the script shows the same and asks first.
# --continue goes on with a setup that stopped in the middle. It uses only things with the mark of this script,
# and makes the rest. The script never deletes anything: it shows the commands for that.
# -E: a failure inside a function also shows how to go on.
set -Eeuo pipefail
fail() { echo "error: $1" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
# Debian lets nobody log in as root, and gcloud takes the name of the user from this computer.
[[ $(id -u) != 0 ]] || fail "run this as your normal user, and not as root"
name=${1:-} package=${2:-}
[[ $name =~ ^[a-z]([-a-z0-9]{0,18}[a-z0-9])?$ ]] || fail "NAME needs 1 to 20 small letters, digits and hyphens, and a letter first"
[[ -f $package ]] || fail "there is no package '$package'"
# The name goes into a command on the machine.
[[ $(basename "$package") =~ ^[A-Za-z0-9][A-Za-z0-9._+~-]*$ ]] || fail "the file name of the package has a character that is not permitted"
shift 2
project='' size=small disk_size=20 zone=us-central1-a plan='' more=''
while (($#)); do
    case $1 in
    --plan) plan=yes; shift; continue ;;
    --continue) more=yes; shift; continue ;;
    --project | --size | --disk | --zone) (($# > 1)) || fail "$1 needs a value" ;;
    *) fail "unknown option $1" ;;
    esac
    case $1 in --project) project=$2 ;; --size) size=$2 ;; --disk) disk_size=$2 ;; --zone) zone=$2 ;; esac
    shift 2
done
[[ $project =~ ^[a-z][-a-z0-9:.]{4,}$ ]] || fail "--project needs the id of a project"
[[ $zone =~ ^[a-z0-9]+-[a-z0-9]+-[a-z]$ ]] || fail "'$zone' is not a zone"
[[ $disk_size =~ ^[0-9]{1,5}$ ]] && ((10#$disk_size >= 10)) || fail "--disk needs a number of GB from 10"
# ARM machines of the series N4A, with Hyperdisk Balanced: 3000 IOPS and 140 MiB/s are in its price.
case $size in small) machine=n4a-standard-1 ;; medium) machine=n4a-standard-2 ;; large) machine=n4a-standard-4 ;;
*) fail "--size is small, medium or large" ;; esac
[[ $package == *_arm64.deb ]] || fail "$machine needs the package for arm64"

region=${zone%-*} account="$name-db@$project.iam.gserviceaccount.com" bucket="$name-backups-$project"
g() { gcloud --project="$project" --quiet "$@"; }
cat >&2 <<X
This makes in the project $project, and it costs money from the first hour:
  machine   $name ($machine, Debian 12, in $zone), with a public address that lets nobody in
  disks     10 GB for the system, and $name-data with $disk_size GB for the database (Hyperdisk Balanced)
  bucket    gs://$bucket for the backups: not public, 30 days, and 7 more days after a deletion
  account   $name-db, which can only add files to this bucket
  network   $name, which lets in only SSH through the Identity-Aware Proxy of Google
Whoever has a role for the whole project can normally read the backups, and so can other machines with an editor account.
Use a project only for LobsterDB.
X
[[ -e ~/.ssh/google_compute_engine ]] ||
    echo "You have no SSH key for Google Cloud, so gcloud makes ~/.ssh/google_compute_engine, without a passphrase." >&2
[[ -z $plan ]] || exit 0
read -rp "Make all of this? Write the name of the database: " answer
[[ $answer == "$name" ]] || fail "nothing was made"

mark="lobsterdb-setup-$name"
# What the project has now. Each line of a list is "NAME MARK", and for a disk and a machine "NAME ZONE MARK". An error of gcloud stops the script.
state() { # KIND: prints "no", "ours" or "other"
    local list
    case $1 in
    network) list=$(g compute networks list --filter="name=$name" --format='value(name,description)') ;;
    firewall) list=$(g compute firewall-rules list --filter="name=$name-ssh" --format='value(name,description)') ;;
    account) list=$(g iam service-accounts list --filter="email=$account" --format='value(email,description)') ;;
    bucket) list=$(g storage buckets list --filter="name=$bucket" --format='value(name,labels.setup)') ;;
    disk) list=$(g compute disks list --filter="name=$name-data" --format='value(name,zone.basename(),description)') ;;
    machine) list=$(g compute instances list --filter="name=$name" --format='value(name,zone.basename(),description)') ;;
    esac || return
    # The disk and the machine must be in one zone.
    if [[ $1 == disk || $1 == machine ]] && [[ -n $list && $list != *[[:space:]]"$zone"[[:space:]]* ]]; then
        echo "error: the $1 is in another zone: $(cut -f 2 <<<"$list"). Use --zone" >&2
        return 1
    fi
    if [[ -z $list ]]; then echo no; elif [[ $list == *[[:space:]]"$mark" ]]; then echo ours; else echo other; fi
}
kinds=(network firewall account bucket disk machine)
# The Bash of macOS is 3.2, which has no lists with names. So the state of each kind is in its own variable.
look() {
    for kind in "${kinds[@]}"; do
        printf -v "has_$kind" %s "$(state "$kind" || echo error)"
        if is "$kind" error; then fail "cannot use the things in $project"; fi
    done
}
is() { local v="has_$1"; [[ ${!v} == "$2" ]]; } # KIND STATE
label() {
    case $1 in
    firewall) echo "firewall rule $name-ssh" ;;
    account) echo "service account $name-db" ;;
    bucket) echo "bucket gs://$bucket" ;;
    disk) echo "disk $name-data" ;;
    *) echo "$1 $name" ;;
    esac
}
clean_up() {
    local p="--project=$project"
    echo "To remove what this setup made, run these lines yourself. They delete the data and the backups for good:"
    ! is machine ours || echo "  gcloud compute instances delete $name --zone=$zone $p"
    ! is disk ours || echo "  gcloud compute disks delete $name-data --zone=$zone $p"
    ! is firewall ours || echo "  gcloud compute firewall-rules delete $name-ssh $p"
    ! is network ours || echo "  gcloud compute networks delete $name $p"
    ! is bucket ours || echo "  gcloud storage rm --recursive gs://$bucket $p"
    ! is account ours || echo "  gcloud iam service-accounts delete $account $p"
}
stopped() {
    trap - ERR
    echo "error: the setup is not finished. The cause is above" >&2
    look
    if [[ $has_network$has_firewall$has_account$has_bucket$has_disk$has_machine == *ours* ]]; then
        echo "To go on, run the same command again with --continue." >&2
        clean_up >&2
    else
        echo "Nothing was made. Run the same command again." >&2
    fi
    exit 1
}

g services enable compute.googleapis.com iam.googleapis.com iap.googleapis.com storage.googleapis.com
look
ours='' other=''
for kind in "${kinds[@]}"; do
    if is "$kind" ours; then ours+=", $(label "$kind")"; fi
    if is "$kind" other; then other+=", $(label "$kind")"; fi
done
[[ -z $other ]] || fail "not made by this script, but with the same name: ${other#, }. Use another NAME. Nothing was made"
if [[ -n $ours && -z $more ]]; then
    echo "There is a setup with the name $name already: ${ours#, }." >&2
    echo "To go on with it, run the same command with --continue." >&2
    clean_up >&2
    exit 1
fi
[[ -n $ours || -z $more ]] || fail "there is no setup $name in $zone to go on with"

new() { is "$1" no; }
files=$(mktemp -d)
trap 'rm -r "$files"' EXIT
trap stopped ERR
if new network; then g compute networks create "$name" --description="$mark"; fi
if new firewall; then
    g compute firewall-rules create "$name-ssh" --network="$name" --direction=INGRESS --action=allow \
        --rules=tcp:22 --source-ranges=35.235.240.0/20 --description="$mark"
fi
if new account; then
    g iam service-accounts create "$name-db" --display-name="LobsterDB $name" --description="$mark"
fi
if new bucket; then
    g storage buckets create "gs://$bucket" --location="$region" --uniform-bucket-level-access \
        --public-access-prevention --soft-delete-duration=7d --labels="setup=$mark"
fi
# These two lines are safe to repeat.
echo '{"rule": [{"action": {"type": "Delete"}, "condition": {"age": 30}}]}' >"$files/life.json"
g storage buckets update "gs://$bucket" --lifecycle-file="$files/life.json"
# A new account can need some seconds until the bucket knows it.
for try in 1 2 3 4 5 6; do
    if g storage buckets add-iam-policy-binding "gs://$bucket" --member="serviceAccount:$account" \
        --role=roles/storage.objectCreator >/dev/null; then break; fi
    if ((try == 6)); then echo "error: the bucket does not accept the account $account" >&2; stopped; fi
    sleep "${WAIT:-10}"
done
if new machine; then
    # One command makes both, so that a zone without a free machine does not keep a disk.
    options="name=$name-data,device-name=lobster-data,auto-delete=no"
    if new disk; then
        disk=(--create-disk="$options,size=${disk_size}GB,type=hyperdisk-balanced,description=$mark")
    else
        disk=(--disk="$options")
    fi
    if ! g compute instances create "$name" --zone="$zone" --machine-type="$machine" --network="$name" \
        --image-family=debian-12-arm64 --image-project=debian-cloud \
        --boot-disk-type=hyperdisk-balanced --boot-disk-size=10GB "${disk[@]}" \
        --service-account="$account" --scopes=cloud-platform --metadata=block-project-ssh-keys=TRUE \
        --shielded-secure-boot --shielded-vtpm --shielded-integrity-monitoring --description="$mark"; then
        echo "When Google has no free machine in $zone, use another zone, for example --zone $region-b or $region-c." >&2
        stopped
    fi
fi
at=(--zone="$zone" --tunnel-through-iap)
# Until the machine is ready, gcloud prints a long error for each try. Only the last one can say something useful.
echo "Waiting until the machine answers. This can take two minutes." >&2
for try in $(seq 12); do
    if g compute ssh "$name" "${at[@]}" --command=true 2>"$files/ssh.log"; then break; fi
    if ((try == 12)); then cat "$files/ssh.log" >&2; echo "error: SSH does not answer. Look if the machine runs" >&2; stopped; fi
    sleep "${WAIT:-10}"
done
g compute ssh "$name" "${at[@]}" --command='mkdir -p lobster-setup'
# The machine cannot join the parts of a file in the bucket, because it can only add files.
cat >"$files/upload.conf" <<X
export CLOUDSDK_STORAGE_PARALLEL_COMPOSITE_UPLOAD_ENABLED=False
upload() { gcloud storage cp --quiet "\$1" gs://$bucket; }
X
g compute scp "$package" "$here/setup-machine.sh" "$files/upload.conf" "$name:lobster-setup/" "${at[@]}"
g compute ssh "$name" "${at[@]}" \
    --command="sudo bash lobster-setup/setup-machine.sh /dev/disk/by-id/google-lobster-data lobster-setup/$(basename "$package") lobster-setup/upload.conf"
# The machine cannot look into the bucket, so your own account looks.
list=$(g storage ls "gs://$bucket")
if [[ $list != *main-*.lobster* ]]; then echo "error: there is no backup in gs://$bucket" >&2; stopped; fi
cat <<X
The database $name runs, and its first backup is in gs://$bucket.
Log in:  gcloud compute ssh $name --zone=$zone --tunnel-through-iap --project=$project
X
