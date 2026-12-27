# Google Cloud: the machine, the disk and the backups

This guide makes one Compute Engine machine with a Persistent Disk, and a Cloud Storage bucket for
backups. Then [deploy.md](deploy.md) installs the server directly on it, as a service. These commands cost money from the first
hour, see [Cost](#cost). They were compared with the official documents on 2026-12-23.

On 26 December 2026 we ran LobsterDB on Google Cloud, on a machine with the image and the size of step 4: the package, the backup to a bucket and
the connection from a Mac all worked. That trial had no separate data disk, so step 5 did not run there. Nor did the commands of this page
run word for word, one after the other.

Why not Cloud Run: its files are in memory and go away with the instance
([contract](https://docs.cloud.google.com/run/docs/container-contract)). A mounted bucket has no file
locks ([buckets](https://docs.cloud.google.com/run/docs/configuring/services/cloud-storage-volume-mounts)),
and NFS there has none either
([NFS](https://docs.cloud.google.com/run/docs/configuring/services/nfs-volume-mounts)).

You need the [gcloud CLI](https://docs.cloud.google.com/sdk/docs/install-sdk), signed in, and a project
with billing. Do all steps in one terminal, because they use these names. Bucket names are unique in all
of Google Cloud, so choose your own:

```bash
export ZONE=us-central1-a REGION=us-central1 BUCKET=my-lobster-backups-4711 PROJECT=$(gcloud config get-value project)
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
gcloud iam service-accounts create lobster --display-name="LobsterDB"
```

```bash
gcloud storage buckets add-iam-policy-binding gs://$BUCKET --member=serviceAccount:lobster@$PROJECT.iam.gserviceaccount.com --role=roles/storage.objectCreator
```

If the answer is that the account does not exist, wait half a minute and try again.

## 3. The network and the firewall

The `default` network allows SSH from all addresses
([rules](https://docs.cloud.google.com/vpc/docs/firewalls)). A new network allows nothing, so make one. This
rule lets in only the addresses of the Identity-Aware Proxy (IAP), which checks your Google account
before SSH starts ([IAP](https://docs.cloud.google.com/iap/docs/using-tcp-forwarding)):

```bash
gcloud compute networks create lobster
```

```bash
gcloud compute firewall-rules create lobster-ssh --network=lobster --direction=INGRESS --action=allow --rules=tcp:22 --source-ranges=35.235.240.0/20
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
gcloud compute instances create lobster --zone=$ZONE --machine-type=e2-small --network=lobster --image-family=debian-12 --image-project=debian-cloud --service-account=lobster@$PROJECT.iam.gserviceaccount.com --scopes=cloud-platform --shielded-secure-boot --shielded-vtpm --shielded-integrity-monitoring --create-disk=name=lobster-data,device-name=lobster-data,size=20GB,type=pd-balanced,auto-delete=no
```

([instances create](https://docs.cloud.google.com/sdk/gcloud/reference/compute/instances/create))

**A limit of this guide:** each program on the machine can use the service account of the machine. So someone who takes over such a program can do
what the account can: add backups, and read the key of step 8. The settings of the server in
[Back up each hour](install.md#back-up-each-hour) close the address of the
[metadata server](https://docs.cloud.google.com/compute/docs/metadata/overview) for LobsterDB. Run no other programs on this machine.

```bash
gcloud compute ssh lobster --zone=$ZONE --tunnel-through-iap
```

## 5. The data disk

On the machine. The name of the disk is stable
([source](https://docs.cloud.google.com/compute/docs/disks/format-mount-disk-linux)). It must have no
`FSTYPE`:

```bash
lsblk -f /dev/disk/by-id/google-lobster-data
```

**`mkfs` deletes all data on a disk:**

```bash
sudo mkfs.ext4 -m 0 -E lazy_itable_init=0,lazy_journal_init=0,discard /dev/disk/by-id/google-lobster-data && sudo mkdir -p /srv/lobster
```

```bash
echo "UUID=$(sudo blkid -s UUID -o value /dev/disk/by-id/google-lobster-data) /srv/lobster ext4 discard,defaults,nofail 0 2" | sudo tee -a /etc/fstab && sudo systemctl daemon-reload && sudo mount -a
```

## 6. Copy the package and connect

Do steps 1 to 3 of [deploy.md](deploy.md), with two changes. Build with `ONLY="linux-amd64"`, and copy the package and the folder `deploy` with this
command:

```bash
gcloud compute scp --recurse target/release-*/lobsterdb_*_amd64.deb deploy lobster:~ --zone=$ZONE --tunnel-through-iap
```

The tunnel for step 3 is ([ssh](https://docs.cloud.google.com/sdk/gcloud/reference/compute/ssh)):

```bash
gcloud compute ssh lobster --zone=$ZONE --tunnel-through-iap -- -N -L 7600:127.0.0.1:7600
```

For the web app and the shell on your computer, `lobster panel ssh://lobster` and `lobster shell ssh://lobster`
[make their own tunnel](server.md#use-it-from-your-computer-over-ssh). They use `ssh` and not `gcloud`, so the machine needs an entry in
`~/.ssh/config`. This shows the command that `gcloud` runs, and connects to nothing:

```bash
gcloud compute ssh lobster --zone=$ZONE --tunnel-through-iap --dry-run
```

Copy the values of its options into the entry. `User` is the part before the `@` at the end, and `HostKeyAlias` has the number
of your machine:

```text
Host lobster
  HostName lobster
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

We tested this entry on 26 December 2026 from a Mac with OpenSSH 10.6, with `query`, `describe`, `shell` and `panel`. Each command
took 3 to 4 seconds. `gcloud` prints a hint about NumPy at each connection, and you can ignore it.

Where [deploy.md](deploy.md) has `ssh HOST '...'`, use
`gcloud compute ssh lobster --zone=$ZONE --tunnel-through-iap --command='...'` with the same text between the quotes.

## 7. The upload

The images of Debian have the gcloud CLI
([images](https://docs.cloud.google.com/compute/docs/images/os-details)), and it is not from a snap. The images of Ubuntu can have it from a snap, and
a snap can refuse the user of the backup.

From 150 MiB, gcloud can upload a file in parts and then delete them, which this role does not allow
([source](https://docs.cloud.google.com/storage/docs/parallel-composite-uploads)). So switch that off with the
[variable of this property](https://docs.cloud.google.com/sdk/docs/properties).

Make the folder for the settings, which only root can open:

```bash
sudo install -d -o root -g root -m 700 /etc/lobster
```

Write `/etc/lobster/backup.conf` as root, for example with `sudo nano`, and with the name of your bucket:

```sh
BACKUP_DIR=/srv/lobster/backups
export CLOUDSDK_CONFIG=/tmp/gcloud
export CLOUDSDK_STORAGE_PARALLEL_COMPOSITE_UPLOAD_ENABLED=False
upload() { gcloud storage cp --quiet "$1" gs://my-lobster-backups-4711; }
```

`gcloud` writes its settings into the home folder, which the backup cannot open. `CLOUDSDK_CONFIG` gives it another folder, and `/tmp` belongs to
this service alone.

Do not add a directory to the address of the bucket: then gcloud must list objects, which the role
does not allow ([permissions](https://docs.cloud.google.com/storage/docs/access-control/iam-gcloud)).

Continue with step 4 of [deploy.md](deploy.md). To restore, copy a backup with your own account, not with
the machine: `gcloud storage cp gs://$BUCKET/NAME .`

## Open it to other computers

Only for step 6 of [deploy.md](deploy.md). Make the address of the machine
[static](https://docs.cloud.google.com/compute/docs/ip-addresses/configure-static-external-ip-address). Port 80
is open to all addresses, but only for the certificate. Port 7600 is open only for your own address. For more computers,
write their addresses after it, with a comma between them. Do not open port 7600 with `0.0.0.0/0`:

```bash
gcloud compute firewall-rules create lobster-certificate --network=lobster --direction=INGRESS --action=allow --rules=tcp:80 --source-ranges=0.0.0.0/0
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
gcloud compute firewall-rules create lobster-tls --network=lobster --direction=INGRESS --action=allow --rules=tcp:7600 --source-ranges="${MY_IP:?}/32"
```

## Encrypt the database

Only for step 8 of [deploy.md](deploy.md#8-encrypt-the-database). On your computer, put the key in
[Secret Manager](https://docs.cloud.google.com/secret-manager/docs/create-secret-quickstart). Look at its
[price](https://cloud.google.com/secret-manager/pricing):

```bash
gcloud services enable secretmanager.googleapis.com
```

```bash
gcloud secrets create lobster-key --replication-policy=automatic --data-file=lobster.key
```

The machine can read only this secret
([access](https://docs.cloud.google.com/secret-manager/docs/manage-access-to-secrets)):

```bash
gcloud secrets add-iam-policy-binding lobster-key --member=serviceAccount:lobster@$PROJECT.iam.gserviceaccount.com --role=roles/secretmanager.secretAccessor
```

On the machine, write `/etc/lobster/key.conf` as root
([read a version](https://docs.cloud.google.com/secret-manager/docs/access-secret-version)):

```sh
export CLOUDSDK_CONFIG=/tmp/gcloud
load() { gcloud secrets versions access latest --secret=lobster-key --quiet; }
```

## A larger disk

A disk can grow while the server runs, but it cannot become smaller
([resize](https://docs.cloud.google.com/compute/docs/disks/resize-persistent-disk)):

```bash
gcloud compute disks resize lobster-data --size=40GB --zone=$ZONE
```

On the machine:

```bash
sudo resize2fs /dev/disk/by-id/google-lobster-data
```

## Cost

Prices for `us-central1`, read on 2026-12-23. Look at the pages before you start:

| Part | Price |
| --- | --- |
| `e2-small` | [Machine prices](https://cloud.google.com/compute/vm-instance-pricing) |
| Public IPv4 address | $0.005 each hour, about $3.65 each month ([network](https://cloud.google.com/vpc/network-pricing)) |
| Balanced disk of 20 GiB | about $0.10 for each GiB and month, thus $2 ([disks](https://cloud.google.com/compute/disks-image-pricing)), and the system disk |
| Backups | about $0.02 for each GiB and month ([storage](https://cloud.google.com/storage/pricing)). With one copy each hour for 30 days, and 7 more days for deleted ones, the bucket holds about 890 copies |

For a large database, these copies are the main cost: 1 GiB of data is about $18 each month. Set
`OnCalendar=daily` in the timer, or a lower `age`.

## Delete everything

**This deletes the database and all backups.** Keep a copy first.

```bash
gcloud compute instances delete lobster --zone=$ZONE
```

```bash
gcloud compute disks delete lobster-data --zone=$ZONE
```

The network goes last, after all its firewall rules
([delete](https://docs.cloud.google.com/vpc/docs/create-modify-vpc-networks)). If you opened the server, also
delete `lobster-certificate` and `lobster-tls`:

```bash
gcloud compute firewall-rules delete lobster-ssh && gcloud compute networks delete lobster
```

```bash
gcloud iam service-accounts delete lobster@$PROJECT.iam.gserviceaccount.com
```

If you encrypted the database, also `gcloud secrets delete lobster-key`.

This deletes all objects and the bucket ([rm](https://docs.cloud.google.com/sdk/gcloud/reference/storage/rm)):

```bash
gcloud storage rm --recursive gs://$BUCKET
```
