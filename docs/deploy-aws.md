# AWS: the machine, the disk and the backups

This guide makes one EC2 machine with an EBS disk, and an S3 bucket for backups. Then
[deploy.md](deploy.md) installs the server directly on it, as a service. These commands cost money from the first hour, see
[Cost](#cost).

**Nobody has tried this guide on AWS yet.** The commands were compared with the official documents on 2026-12-23, and those for the AWS CLI on the
machine on 2026-12-27. The steps of [deploy.md](deploy.md) ran on Ubuntu 24.04, but not on AWS and not on an ARM machine. For step 6, we installed
the AWS CLI on Ubuntu 24.04 for Intel, and copied a file to a program that takes the place of S3. The check of the signature ran there too.

Why not ECS or Fargate: a task cannot attach an existing EBS disk, and the disk of a service goes away
with its task ([ECS](https://docs.aws.amazon.com/AmazonECS/latest/developerguide/ebs-volumes.html)). EFS
is a network disk, which the server refuses.

You need the [AWS CLI](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html),
signed in, and an SSH key. Do all steps in one terminal, because they use these names. Bucket names are
unique in all of AWS, so choose your own:

```bash
export AWS_REGION=us-east-1 BUCKET=my-lobster-backups-4711
```

The firewall needs the IPv4 address of your internet connection. This asks for it, and accepts only one IPv4 address:

```bash
unset MY_IP
IP=$(curl -4fsS https://checkip.amazonaws.com) || IP=
case "$IP" in 0.0.0.0 | *[^0-9.]*) IP= ;; esac
if printf '%s\n' "$IP" | grep -Eq '^((25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])\.){3}(25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])$'; then MY_IP=$IP; echo "Your address is $MY_IP"; else echo "This is not an IPv4 address. Stop here."; fi
```

Look at the address before you go on. Without a correct one, the firewall commands below stop with an error, because of `:?`.

## 1. The bucket

```bash
aws s3api create-bucket --bucket $BUCKET --region $AWS_REGION
```

Outside `us-east-1`, add `--create-bucket-configuration LocationConstraint=$AWS_REGION`
([create-bucket](https://docs.aws.amazon.com/cli/latest/reference/s3api/create-bucket.html)). S3 encrypts
all new objects, and a new bucket is closed to the public. This makes it explicit
([put-public-access-block](https://docs.aws.amazon.com/cli/latest/reference/s3api/put-public-access-block.html)):

```bash
aws s3api put-public-access-block --bucket $BUCKET --public-access-block-configuration "BlockPublicAcls=true,IgnorePublicAcls=true,BlockPublicPolicy=true,RestrictPublicBuckets=true"
```

With versions, someone who takes over the machine cannot destroy an old backup by writing over it
([put-bucket-versioning](https://docs.aws.amazon.com/cli/latest/reference/s3api/put-bucket-versioning.html)):

```bash
aws s3api put-bucket-versioning --bucket $BUCKET --versioning-configuration Status=Enabled
```

Delete backups after 30 days
([lifecycle](https://docs.aws.amazon.com/cli/latest/reference/s3api/put-bucket-lifecycle-configuration.html)).
Save this as `lifecycle.json`:

```json
{"Rules": [{"ID": "old-backups", "Status": "Enabled", "Filter": {"Prefix": "backups/"},
  "Expiration": {"Days": 30}, "NoncurrentVersionExpiration": {"NoncurrentDays": 7},
  "AbortIncompleteMultipartUpload": {"DaysAfterInitiation": 7}}]}
```

```bash
aws s3api put-bucket-lifecycle-configuration --bucket $BUCKET --lifecycle-configuration file://lifecycle.json
```

## 2. The identity of the machine

The machine gets a role, so there is no key to steal or to change. It can add backups, but it cannot
read, list or delete them. Large files go up in parts, which needs only these two permissions
([multipart upload](https://docs.aws.amazon.com/AmazonS3/latest/userguide/mpuoverview.html)). Save as
`trust.json` ([source](https://repost.aws/knowledge-center/iam-role-not-in-list)):

```json
{"Version": "2012-10-17", "Statement": [{"Effect": "Allow",
  "Principal": {"Service": "ec2.amazonaws.com"}, "Action": "sts:AssumeRole"}]}
```

Save as `upload.json`, with the name of your bucket:

```json
{"Version": "2012-10-17", "Statement": [{"Effect": "Allow",
  "Action": ["s3:PutObject", "s3:AbortMultipartUpload"],
  "Resource": "arn:aws:s3:::my-lobster-backups-4711/backups/*"}]}
```

```bash
aws iam create-role --role-name lobster --assume-role-policy-document file://trust.json
```

```bash
aws iam put-role-policy --role-name lobster --policy-name upload --policy-document file://upload.json
```

```bash
aws iam create-instance-profile --instance-profile-name lobster && aws iam add-role-to-instance-profile --role-name lobster --instance-profile-name lobster && aws iam wait instance-profile-exists --instance-profile-name lobster
```

## 3. The firewall and the SSH key

A new security group has no inbound rules
([rules](https://docs.aws.amazon.com/vpc/latest/userguide/security-group-rules.html)). This opens SSH only
for your address:

```bash
SG=$(aws ec2 create-security-group --group-name lobster --description "LobsterDB" --query GroupId --output text)
```

```bash
aws ec2 authorize-security-group-ingress --group-id $SG --protocol tcp --port 22 --cidr "${MY_IP:?}/32"
```

```bash
aws ec2 import-key-pair --key-name lobster --public-key-material fileb://$HOME/.ssh/id_ed25519.pub
```

## 4. The machine

Canonical publishes the newest image of Ubuntu as a parameter
([Ubuntu](https://ubuntu.com/aws/docs/aws-how-to/instances/find-ubuntu-images/)):

```bash
AMI=$(aws ssm get-parameters --names /aws/service/canonical/ubuntu/server/24.04/stable/current/arm64/hvm/ebs-gp3/ami-id --query 'Parameters[0].Value' --output text)
```

The system disk will hold the token for the backups and the key of the certificate, so it must be encrypted too. The
next command needs the name that this disk has in the image
([name](https://repost.aws/knowledge-center/cloudformation-root-volume-property)). With another name, AWS adds one
more disk, and the system disk stays without encryption:

```bash
ROOT=$(aws ec2 describe-images --image-ids $AMI --query 'Images[0].RootDeviceName' --output text) && echo "$ROOT"
```

It must show a name such as `/dev/sda1`. If it shows nothing or `None`, stop here.

`t4g.small` has 2 processors and 2 GiB. `Encrypted=true` without a key uses the default key of your account
([encryption](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/AMIEncryption.html)). The data disk stays when the
machine goes away: without `DeleteOnTermination=false`, a disk from this command is deleted too
([volumes](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/preserving-volumes-on-termination.html)).
`HttpTokens=required` refuses the older kind of request for the role, which is easier to misuse
([metadata](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/configuring-IMDS-new-instances.html)).

```bash
VM=$(aws ec2 run-instances --image-id $AMI --instance-type t4g.small --key-name lobster --security-group-ids $SG --associate-public-ip-address --iam-instance-profile Name=lobster --metadata-options "HttpEndpoint=enabled,HttpTokens=required,HttpPutResponseHopLimit=1" --block-device-mappings "DeviceName=${ROOT:?},Ebs={Encrypted=true}" "DeviceName=/dev/sdf,Ebs={VolumeSize=20,VolumeType=gp3,Encrypted=true,DeleteOnTermination=false}" --query 'Instances[0].InstanceId' --output text)
```

If the answer is `Invalid IAM Instance Profile`, wait some seconds and try again: the new role is not
everywhere in AWS yet.

```bash
aws ec2 wait instance-running --instance-ids $VM && aws ec2 describe-instances --instance-ids $VM --query 'Reservations[0].Instances[0].PublicIpAddress' --output text
```

The SSH name is `ubuntu@` and this address. The address changes when the machine stops and starts.

Look at the disks before you put anything on the machine
([describe-volumes](https://docs.aws.amazon.com/cli/latest/reference/ec2/describe-volumes.html)):

```bash
aws ec2 describe-volumes --filters Name=attachment.instance-id,Values=$VM --query 'Volumes[].[VolumeId,Size,Encrypted,Attachments[0].Device]' --output table
```

There must be **exactly two disks, and both must show `True`**: the system disk with the name from above, and the data
disk `/dev/sdf` with 20 GiB. If so, continue with step 5.

If not, do not use this machine. Delete only the machine and its data disk, and keep all others. This finds the data
disk of this machine, and shows both ids:

```bash
DATA=$(aws ec2 describe-volumes --filters Name=attachment.instance-id,Values="${VM:?}" Name=attachment.device,Values=/dev/sdf --query 'Volumes[0].VolumeId' --output text) && echo "$VM $DATA"
```

The second id must be the one beside `/dev/sdf` in the table. Then delete the machine, and with it its system disk:

```bash
aws ec2 terminate-instances --instance-ids "${VM:?}" && aws ec2 wait instance-terminated --instance-ids "${VM:?}"
```

Delete the data disk, which is still empty. If the second id was `None`, there is no such disk, so leave this out:

```bash
aws ec2 wait volume-available --volume-ids "${DATA:?}" && aws ec2 delete-volume --volume-id "${DATA:?}"
```

Then start again at the top of step 4.

## 5. The data disk

On the machine, find the disk of 20 GiB without a file system. The names can change at each start
([NVMe](https://docs.aws.amazon.com/ebs/latest/userguide/identify-nvme-ebs-device.html)):

```bash
lsblk -o NAME,SIZE,SERIAL,FSTYPE,MOUNTPOINT
```

It is usually `/dev/nvme1n1`. **`mkfs` deletes all data on a disk, so look twice**
([source](https://docs.aws.amazon.com/ebs/latest/userguide/ebs-using-volumes.html)):

```bash
sudo mkfs.ext4 /dev/nvme1n1 && sudo mkdir -p /srv/lobster
```

```bash
echo "UUID=$(sudo blkid -s UUID -o value /dev/nvme1n1) /srv/lobster ext4 defaults,nofail 0 2" | sudo tee -a /etc/fstab && sudo systemctl daemon-reload && sudo mount -a
```

Now do steps 1 to 3 of [deploy.md](deploy.md).

**A limit of this guide:** each program on the machine can use the role of the machine. So someone who takes over such a program can add backups, and
read the key of step 8. The settings of the server in [Back up each hour](install.md#back-up-each-hour) close the address of the role for LobsterDB.
Run no other programs on this machine.

## 6. The upload

Install the AWS CLI on the machine with the script of AWS. Do not use the snap: the backup runs as `lobsterdb`, whose home folder is not in `/home`, and
snaps [do not start for such a user](https://snapcraft.io/docs/home-outside-home) without a change of the system.

AWS signs the script. Its [install guide](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html) shows the public key under "Verify the
install script". Copy this text into the file `aws-cli-key.asc` on the machine, and look at it:

```bash
sudo apt-get install -y gnupg unzip && gpg --show-keys --with-fingerprint aws-cli-key.asc
```

It must show exactly one key, with the fingerprint `FB5D B77F D5C1 18B8 0511 ADA8 A631 0ACC 4672 475C`. Then get the script and its signature:

```bash
curl -fsSL https://awscli.amazonaws.com/v2/install.sh -o install.sh && curl -fsSL https://awscli.amazonaws.com/v2/install.sh.sig -o install.sh.sig
```

```bash
gpg --import aws-cli-key.asc && gpg --verify install.sh.sig install.sh
```

Go on only when it says `Good signature from "AWS CLI Team <aws-cli@amazon.com>"`. The warning that nobody certified the key is normal:

```bash
sudo bash install.sh --system
```

It does not update itself. To update it, get the script again, check it in the same way and run it.

Make the folder for the settings, which only root can open:

```bash
sudo install -d -o root -g root -m 700 /etc/lobster
```

Write `/etc/lobster/backup.conf` as root, for example with `sudo nano`, and with the name of your bucket and your region:

```sh
BACKUP_DIR=/srv/lobster/backups
export AWS_DEFAULT_REGION=us-east-1
upload() { aws s3 cp --only-show-errors "$1" s3://my-lobster-backups-4711/backups/; }
```

Continue with step 4 of [deploy.md](deploy.md). To restore, copy a backup with your own account, not with
the machine: `aws s3 cp s3://$BUCKET/backups/NAME .`

## Open it to other computers

Only for step 6 of [deploy.md](deploy.md). An
[Elastic IP](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/elastic-ip-addresses-eip.html) is a fixed
address. Port 80 is open to all addresses, but only for the certificate. Port 7600 is open only for your own address. For
each other computer that needs the server, run the second command with its address. Do not open port 7600 with `0.0.0.0/0`:

```bash
aws ec2 authorize-security-group-ingress --group-id $SG --protocol tcp --port 80 --cidr 0.0.0.0/0
```

Your address can have changed since the start of this page, so run the step that asks for it again just before you open
port 7600.

```bash
aws ec2 authorize-security-group-ingress --group-id $SG --protocol tcp --port 7600 --cidr "${MY_IP:?}/32"
```

## Encrypt the database

Only for step 8 of [deploy.md](deploy.md#8-encrypt-the-database). On your computer, put the key in
[Secrets Manager](https://docs.aws.amazon.com/secretsmanager/latest/userguide/create_secret.html). Look at its
[price](https://aws.amazon.com/secrets-manager/pricing/):

```bash
KEY=$(aws secretsmanager create-secret --name lobster-key --secret-string file://lobster.key --query ARN --output text)
```

The role of the machine can read only this secret
([policies](https://docs.aws.amazon.com/secretsmanager/latest/userguide/auth-and-access_iam-policies.html)):

```bash
aws iam put-role-policy --role-name lobster --policy-name key --policy-document "{\"Version\":\"2012-10-17\",\"Statement\":[{\"Effect\":\"Allow\",\"Action\":\"secretsmanager:GetSecretValue\",\"Resource\":\"$KEY\"}]}"
```

On the machine, write `/etc/lobster/key.conf` as root, with your region
([get the value](https://docs.aws.amazon.com/secretsmanager/latest/userguide/retrieving-secrets_cli.html)). The
AWS CLI is from step 6:

```sh
load() { aws secretsmanager get-secret-value --region us-east-1 --secret-id lobster-key --query SecretString --output text; }
```

## A larger disk

A disk can grow while the server runs, but it cannot become smaller
([modify](https://docs.aws.amazon.com/ebs/latest/userguide/ebs-modify-volume.html)):

```bash
aws ec2 modify-volume --volume-id vol-... --size 40
```

When `aws ec2 describe-volumes-modifications` shows `optimizing`, run on the machine:

```bash
sudo resize2fs /dev/nvme1n1
```

## Cost

Prices for US East (N. Virginia), read on 2026-12-23. Look at the pages before you start:

| Part | Price |
| --- | --- |
| `t4g.small` | [EC2 prices](https://aws.amazon.com/ec2/pricing/on-demand/). AWS has a [free trial](https://aws.amazon.com/ec2/instance-types/t4/) of 750 hours each month until 2027-12-31 |
| Public IPv4 address | $0.005 each hour, about $3.65 each month ([AWS](https://aws.amazon.com/vpc/pricing/)) |
| gp3 disk of 20 GiB | $0.08 for each GiB and month, thus $1.60 ([EBS](https://aws.amazon.com/ebs/pricing/)), and the system disk |
| Backups | from $0.023 for each GB and month ([S3](https://aws.amazon.com/s3/pricing/)). With one copy each hour for 30 days, and 7 more days as an [old version](https://docs.aws.amazon.com/AmazonS3/latest/userguide/intro-lifecycle-rules.html), S3 holds about 890 copies |

For a large database, these copies are the main cost: 1 GB of data is about $20 each month. Set
`OnCalendar=daily` in the timer, or fewer days in `lifecycle.json`.

## Delete everything

**This deletes the database and all backups.** Keep a copy first.

```bash
aws ec2 terminate-instances --instance-ids $VM && aws ec2 wait instance-terminated --instance-ids $VM
```

The data disk still exists and costs money. Find it, and delete it by its id:

```bash
aws ec2 describe-volumes --filters Name=status,Values=available --query 'Volumes[].[VolumeId,Size,CreateTime]' --output table
```

```bash
aws ec2 delete-volume --volume-id vol-...
```

```bash
aws ec2 delete-security-group --group-id $SG && aws ec2 delete-key-pair --key-name lobster
```

If you encrypted the database, first delete the policy and the secret. AWS keeps the secret for 30 more
days:

```bash
aws iam delete-role-policy --role-name lobster --policy-name key && aws secretsmanager delete-secret --secret-id lobster-key
```

```bash
aws iam remove-role-from-instance-profile --instance-profile-name lobster --role-name lobster && aws iam delete-instance-profile --instance-profile-name lobster && aws iam delete-role-policy --role-name lobster --policy-name upload && aws iam delete-role --role-name lobster
```

A bucket with versions must lose all versions first
([delete-bucket](https://docs.aws.amazon.com/cli/latest/reference/s3api/delete-bucket.html)). The easiest way
is "Empty" and then "Delete" in the S3 console.
