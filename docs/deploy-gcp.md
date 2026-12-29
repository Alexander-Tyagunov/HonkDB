# Google Cloud: the machine, the disk and the backups

One command makes a machine for HonkDB with its disk, network and backups: [One command](#one-command). You can also do
[the same steps by hand](#the-same-steps-by-hand). In both cases, the server runs directly on the machine, as a service. All of this costs money from
the first hour, see [Cost](#cost).

Why not Cloud Run: its files are in memory and go away with the instance
([contract](https://docs.cloud.google.com/run/docs/container-contract)). A mounted bucket has no file
locks ([buckets](https://docs.cloud.google.com/run/docs/configuring/services/cloud-storage-volume-mounts)),
and NFS there has none either
([NFS](https://docs.cloud.google.com/run/docs/configuring/services/nfs-volume-mounts)).

You need the [gcloud CLI](https://docs.cloud.google.com/sdk/docs/install-sdk), signed in, and a project with billing. **Use a project only for
HonkDB.** Whoever has a role for the complete project, such as viewer or editor, can normally read the backups in its bucket. So can other machines
that run as an editor. Without [a key](#encrypt-the-database), the backups are not encrypted by HonkDB.

## One command

It runs on your computer, with Linux or macOS. First [build the package](deploy.md#1-build-the-package-and-copy-it) with `ONLY="linux-arm64"`, but
do not copy it: the script does that. Then look at what it would make. With more than one build in
`target`, write the full path of the package. This makes nothing:

```bash
packaging/cloud/create-gcp.sh shop target/release-*/honkdb_*_arm64.deb --project MY-PROJECT --size medium --plan
```

`shop` is the name of the database, and all names in the project start with it. Run the command again without `--plan`. It shows the same, and starts
only after you write the name of the database:

```bash
packaging/cloud/create-gcp.sh shop target/release-*/honkdb_*_arm64.deb --project MY-PROJECT --size medium
```

| Option | Without it | Values |
| --- | --- | --- |
| `--size` | `small` | `small`: 1 processor, 4 GB. `medium`: 2 processors, 8 GB. `large`: 4 processors, 16 GB |
| `--disk` | 20 | GB for the data, from 10. Take at least five times the size of the database, because the machine keeps three backups |
| `--zone` | `us-central1-a` | a [zone](https://docs.cloud.google.com/compute/docs/regions-zones) that has machines of the series N4A |

At the end, the server runs, the first checked backup is in the bucket, and the next ones follow each hour. The script prints the command to log in.
Nobody can connect to the database from the internet, and SSH goes only through a proxy of Google, which checks the Google account first. It is good to
know:

- **When you have no SSH key for Google Cloud, `gcloud` makes one without a passphrase** on your computer, in `~/.ssh/google_compute_engine`.
- **Did it stop in the middle?** Correct the cause, and run the same command with `--continue`. The script never deletes anything. It shows the
  commands for that.
- The server gets half of the memory of the machine. It can connect only to programs on the same machine, so somebody who takes it over cannot send data out
  directly.

Now make a token and connect, with [step 3 of deploy.md](deploy.md#3-make-a-token-and-connect). For `ssh HOST '...'` and for the tunnel, use the commands of
[step 6](#6-copy-the-package-and-connect) here, with `shop` in place of `honk` and with your zone. Add `--project=MY-PROJECT` when it is not the project
that `gcloud` uses. Steps 1, 2 and 4 of deploy.md are done. The other steps there are for you too.
The names of this setup are different from the steps by hand. Write them in each later command of this page:

| Part | By hand | With `shop` |
| --- | --- | --- |
| Machine and network | `honk` | `shop` |
| Data disk | `honk-data` | `shop-data`. On the machine, it is `google-honk-data` in both cases |
| Rule for SSH | `honk-ssh` | `shop-ssh` |
| Service account | `honk` | `shop-db` |
| Bucket | your own name | `shop-backups-MY-PROJECT` |

**This removes all of it, with the database and all backups.** The machine and its disks are gone at once, so keep a copy first.
Google keeps the deleted backups and their bucket for 7 more days
([soft delete](https://docs.cloud.google.com/storage/docs/soft-delete)). Until then, they cost money, nobody can delete them for good, and somebody with enough rights in
the project can bring them back.

```bash
gcloud compute instances delete shop --zone=us-central1-a --project=MY-PROJECT
```

```bash
gcloud compute disks delete shop-data --zone=us-central1-a --project=MY-PROJECT
```

```bash
gcloud compute firewall-rules delete shop-ssh --project=MY-PROJECT && gcloud compute networks delete shop --project=MY-PROJECT
```

```bash
gcloud storage rm --recursive gs://shop-backups-MY-PROJECT --project=MY-PROJECT
```

```bash
gcloud iam service-accounts delete shop-db@MY-PROJECT.iam.gserviceaccount.com --project=MY-PROJECT
```

If you opened the server or encrypted the database later, first delete those firewall rules and the secret too, see [Delete everything](#delete-everything).

**What was tested:** on 27 December 2026, the script made one machine of the size `medium` with sample data, in about 2.5 minutes.

## The same steps by hand

These steps use a smaller Intel machine, `e2-small`, with a Persistent Disk. The commands were compared with the official documents on
2026-12-23. On 26 December 2026 we ran HonkDB on such a machine: the package, the backup to a bucket and the connection from a Mac all worked.

Do all steps in one terminal, because they use these names. Bucket names are unique in all of Google Cloud, so choose your own:

```bash
export ZONE=us-central1-a REGION=us-central1 BUCKET=my-honk-backups-4711 PROJECT=$(gcloud config get-value project)
```

```bash
gcloud services enable compute.googleapis.com
```

## 1. The bucket

Someone who takes over the machine cannot delete backups: it has no permission, and Cloud Storage keeps
deleted objects for 7 days
([create](https://docs.cloud.google.com/sdk/gcloud/reference/storage/buckets/create)):

```bash
gcloud storage buckets create gs://$BUCKET --location=$REGION --uniform-bucket-level-access --public-access-prevention --soft-delete-duration=7d
```

Delete backups after 30 days
([lifecycle](https://docs.cloud.google.com/storage/docs/managing-lifecycles)). Save this as `lifecycle.json`:

```json
{"rule": [{"action": {"type": "Delete"}, "condition": {"age": 30}}]}
```

```bash
gcloud storage buckets update gs://$BUCKET --lifecycle-file=lifecycle.json
```

## 2. The identity of the machine

The machine gets its own service account, so there is no key to steal or to change. The role
`storage.objectCreator` can add objects, but it cannot read, list or delete them
([roles](https://docs.cloud.google.com/storage/docs/access-control/iam-roles)):

```bash
gcloud iam service-accounts create honk --display-name="HonkDB"
```

```bash
gcloud storage buckets add-iam-policy-binding gs://$BUCKET --member=serviceAccount:honk@$PROJECT.iam.gserviceaccount.com --role=roles/storage.objectCreator
```

If the answer is that the account does not exist, wait half a minute and try again.

## 3. The network and the firewall

The `default` network allows SSH from all addresses
([rules](https://docs.cloud.google.com/vpc/docs/firewalls)). A new network allows nothing, so make one. This
rule lets in only the addresses of the Identity-Aware Proxy (IAP), which checks your Google account
before SSH starts ([IAP](https://docs.cloud.google.com/iap/docs/using-tcp-forwarding)):

```bash
gcloud compute networks create honk
```

```bash
gcloud compute firewall-rules create honk-ssh --network=honk --direction=INGRESS --action=allow --rules=tcp:22 --source-ranges=35.235.240.0/20
```

If you do not own the project, you need the roles `iap.tunnelResourceAccessor`,
`compute.instanceAdmin.v1` and `iam.serviceAccountUser`.

## 4. The machine

`e2-small` has 2 shared processors and 2 GB. Google encrypts each disk. `auto-delete=no` keeps the data
disk when the machine goes away. The machine has a public address, because it loads packages, but the
firewall lets nobody in through it. The scope `cloud-platform` is what Google recommends: the role above
decides what the machine can do
([scopes](https://docs.cloud.google.com/compute/docs/access/service-accounts)).

```bash
gcloud compute instances create honk --zone=$ZONE --machine-type=e2-small --network=honk --image-family=debian-12 --image-project=debian-cloud --service-account=honk@$PROJECT.iam.gserviceaccount.com --scopes=cloud-platform --shielded-secure-boot --shielded-vtpm --shielded-integrity-monitoring --labels=honkdb=server --create-disk=name=honk-data,device-name=honk-data,size=20GB,type=pd-balanced,auto-delete=no
```

([instances create](https://docs.cloud.google.com/sdk/gcloud/reference/compute/instances/create))

The label `honkdb` puts this machine at the top of [the list in the app](server.md#log-in-via-cloud-provider). The app also knows a machine by a disk with the
device name `honk-data`, so a server from an earlier version of this guide needs no label. For another machine with HonkDB, you can add it:

```bash
gcloud compute instances add-labels MY-MACHINE --zone=$ZONE --labels=honkdb=server
```

**A limit of this guide:** each program on the machine can use the service account of the machine. So someone who takes over such a program can do
what the account can: add backups, and read the key of step 8. The package closes the address of the
[metadata server](https://docs.cloud.google.com/compute/docs/metadata/overview) for the server of HonkDB. Run no other programs on this machine.

```bash
gcloud compute ssh honk --zone=$ZONE --tunnel-through-iap
```

## 5. The data disk

On the machine. The name of the disk is stable
([source](https://docs.cloud.google.com/compute/docs/disks/format-mount-disk-linux)). It must have no
`FSTYPE`:

```bash
lsblk -f /dev/disk/by-id/google-honk-data
```

**`mkfs` deletes all data on a disk:**

```bash
sudo mkfs.ext4 -m 0 -E lazy_itable_init=0,lazy_journal_init=0,discard /dev/disk/by-id/google-honk-data && sudo mkdir -p /srv/honk
```

```bash
echo "UUID=$(sudo blkid -s UUID -o value /dev/disk/by-id/google-honk-data) /srv/honk ext4 discard,defaults,nofail 0 2" | sudo tee -a /etc/fstab && sudo systemctl daemon-reload && sudo mount -a
```

## 6. Copy the package and connect

Do steps 1 to 3 of [deploy.md](deploy.md), with two changes. Build with `ONLY="linux-amd64"`, and copy the package with this
command:

```bash
gcloud compute scp target/release-*/honkdb_*_amd64.deb honk:~ --zone=$ZONE --tunnel-through-iap
```

The tunnel for step 3 is ([ssh](https://docs.cloud.google.com/sdk/gcloud/reference/compute/ssh)):

```bash
gcloud compute ssh honk --zone=$ZONE --tunnel-through-iap -- -N -L 7600:127.0.0.1:7600
```

**In the desktop app and in the web interface, you need no tunnel and no settings file:** select **Log in via cloud provider** in
[the form](server.md#log-in-via-cloud-provider), then your project and your server. In a terminal, save the same connection with:

```bash
honk connection add shop --ssh honk --google-project $PROJECT --google-zone $ZONE --new-token
```

To use the name `ssh://honk` in place of a saved connection, `honk web-view ssh://honk` and `honk shell ssh://honk`
[make their own tunnel](server.md#use-it-from-your-computer-over-ssh). They use `ssh` and not `gcloud`, so the machine needs an entry in
`~/.ssh/config`. This shows the command that `gcloud` runs, and connects to nothing:

```bash
gcloud compute ssh honk --zone=$ZONE --tunnel-through-iap --dry-run
```

Copy the values of its options into the entry. `User` is the part before the `@` at the end, and `HostKeyAlias` has the number
of your machine:

```text
Host honk
  HostName honk
  User YOUR_USER
  IdentityFile ~/.ssh/google_compute_engine
  UserKnownHostsFile ~/.ssh/google_compute_known_hosts
  HostKeyAlias compute.NUMBER
  ProxyCommand THE_PROXY_COMMAND
  ProxyUseFdpass no
  CheckHostIP no
  HashKnownHosts no
  StrictHostKeyChecking yes
```

We tested this entry on 26 December 2026 from a Mac with OpenSSH 10.6, with `query`, `describe`, `shell` and `panel`, which is `web-view` now. Each command
took 3 to 4 seconds. `gcloud` prints a hint about NumPy at each connection, and you can ignore it.

Where [deploy.md](deploy.md) has `ssh HOST '...'`, use
`gcloud compute ssh honk --zone=$ZONE --tunnel-through-iap --command='...'` with the same text between the quotes.

## 7. The upload

The images of Debian have the gcloud CLI
([images](https://docs.cloud.google.com/compute/docs/images/os-details)), and it is not from a snap. The images of Ubuntu can have it from a snap, and
that does not start with the limits of the backup.

From 150 MiB, gcloud can upload a file in parts and then delete them, which this role does not allow
([source](https://docs.cloud.google.com/storage/docs/parallel-composite-uploads)). So switch that off with the
[variable of this property](https://docs.cloud.google.com/sdk/docs/properties).

Write `/etc/honkdb/backup.conf` as root, for example with `sudo nano`, and with the name of your bucket:

```sh
export CLOUDSDK_STORAGE_PARALLEL_COMPOSITE_UPLOAD_ENABLED=False
upload() { gcloud storage cp --quiet "$1" gs://my-honk-backups-4711; }
```

Do not add a directory to the address of the bucket: then gcloud must list objects, which the role
does not allow ([permissions](https://docs.cloud.google.com/storage/docs/access-control/iam-gcloud)).

Continue with step 4 of [deploy.md](deploy.md). To restore, copy a backup with your own account, not with
the machine: `gcloud storage cp gs://$BUCKET/NAME .`

## Open it to other computers

For charts that people read without an account, do not open port 7600. Use the port for live views, see
[Show live views to other people](deploy.md#show-live-views-to-other-people).

Only for step 6 of [deploy.md](deploy.md). Make the address of the machine
[static](https://docs.cloud.google.com/compute/docs/ip-addresses/configure-static-external-ip-address). Port 80
is open to all addresses, but only for the certificate. Port 7600 is open only for your own address. For more computers,
write their addresses after it, with a comma between them. Do not open port 7600 with `0.0.0.0/0`:

```bash
gcloud compute firewall-rules create honk-certificate --network=honk --direction=INGRESS --action=allow --rules=tcp:80 --source-ranges=0.0.0.0/0
```

This asks for the IPv4 address of your internet connection, and accepts only one IPv4 address:

```bash
unset MY_IP
IP=$(curl -4fsS https://checkip.amazonaws.com) || IP=
case "$IP" in 0.0.0.0 | *[^0-9.]*) IP= ;; esac
if printf '%s\n' "$IP" | grep -Eq '^((25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])\.){3}(25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])$'; then MY_IP=$IP; echo "Your address is $MY_IP"; else echo "This is not an IPv4 address. Stop here."; fi
```

Look at the address before you go on. Without a correct one, this command stops with an error, because of `:?`:

```bash
gcloud compute firewall-rules create honk-tls --network=honk --direction=INGRESS --action=allow --rules=tcp:7600 --source-ranges="${MY_IP:?}/32"
```

## Encrypt the database

Only for step 8 of [deploy.md](deploy.md#8-encrypt-the-database). On your computer, put the key in
[Secret Manager](https://docs.cloud.google.com/secret-manager/docs/create-secret-quickstart). Look at its
[price](https://cloud.google.com/secret-manager/pricing):

```bash
gcloud services enable secretmanager.googleapis.com
```

```bash
gcloud secrets create honk-key --replication-policy=automatic --data-file=honk.key
```

The machine can read only this secret
([access](https://docs.cloud.google.com/secret-manager/docs/manage-access-to-secrets)):

```bash
gcloud secrets add-iam-policy-binding honk-key --member=serviceAccount:honk@$PROJECT.iam.gserviceaccount.com --role=roles/secretmanager.secretAccessor
```

On the machine, write `/etc/honkdb/key.conf` as root
([read a version](https://docs.cloud.google.com/secret-manager/docs/access-secret-version)):

```sh
load() { gcloud secrets versions access latest --secret=honk-key --quiet; }
```

## A larger disk

A disk can grow while the server runs, but it cannot become smaller
([resize](https://docs.cloud.google.com/compute/docs/disks/resize-persistent-disk)):

```bash
gcloud compute disks resize honk-data --size=40GB --zone=$ZONE
```

On the machine:

```bash
sudo resize2fs /dev/disk/by-id/google-honk-data
```

## Cost

Prices for `us-central1`, read on 2026-12-23. Look at the pages before you start:

| Part | Price |
| --- | --- |
| `e2-small` | [Machine prices](https://cloud.google.com/compute/vm-instance-pricing) |
| One command: `small`, `medium`, `large` | $0.0385, $0.077 and $0.154 each hour, thus about $28, $56 and $112 each month ([N4A](https://cloud.google.com/products/compute/pricing/general-purpose), in a copy of the page from 2026-10-26) |
| Public IPv4 address | $0.005 each hour, about $3.65 each month ([network](https://cloud.google.com/vpc/network-pricing)) |
| Balanced disk of 20 GiB | about $0.10 for each GiB and month, thus $2 ([disks](https://cloud.google.com/compute/disks-image-pricing)), and the system disk. One command makes a Hyperdisk Balanced, which has its own price there |
| Backups | about $0.02 for each GiB and month ([storage](https://cloud.google.com/storage/pricing)). With one copy each hour for 30 days, and 7 more days for deleted ones, the bucket holds about 890 copies |

For a large database, these copies are the main cost: 1 GiB of data is about $18 each month. Set
[another time](install.md#back-up-each-hour) in the timer, or a lower `age`.

## Delete everything

For a machine from [one command](#one-command), use the commands there. **This deletes the database and all backups.** Keep a copy first. Also here,
Google [keeps the deleted backups for 7 more days](#one-command).

```bash
gcloud compute instances delete honk --zone=$ZONE
```

```bash
gcloud compute disks delete honk-data --zone=$ZONE
```

The network goes last, after all its firewall rules
([delete](https://docs.cloud.google.com/vpc/docs/create-modify-vpc-networks)). If you opened the server, also
delete `honk-certificate` and `honk-tls`:

```bash
gcloud compute firewall-rules delete honk-ssh && gcloud compute networks delete honk
```

```bash
gcloud iam service-accounts delete honk@$PROJECT.iam.gserviceaccount.com
```

**A copy of an encrypted database opens only with its key.** So before you delete the secret, look for the key in your password manager. If you encrypted
the database, also delete the secret. Nobody can undo this ([delete](https://docs.cloud.google.com/secret-manager/docs/delete-secrets)):

```bash
gcloud secrets delete honk-key
```

This deletes all objects and the bucket ([rm](https://docs.cloud.google.com/sdk/gcloud/reference/storage/rm)):

```bash
gcloud storage rm --recursive gs://$BUCKET
```
