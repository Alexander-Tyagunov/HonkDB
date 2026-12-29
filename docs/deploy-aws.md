# AWS: the machine, the disk and the backups

One command makes a machine for HonkDB with its disk, network and backups: [One command](#one-command). You can also do
[the same steps by hand](#the-same-steps-by-hand). In both cases, the server runs directly on the machine, as a service. All of this costs money from
the first hour, see [Cost](#cost).

The commands were compared with the official documents of AWS. Start with sample data, and look at the plan of the one command first.

Why not ECS or Fargate: a task cannot attach an existing EBS disk, and the disk of a service goes away
with its task ([ECS](https://docs.aws.amazon.com/AmazonECS/latest/developerguide/ebs-volumes.html)). EFS
is a network disk, which the server refuses.

You need the [AWS CLI](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html) 2.12 or later, signed in, and an SSH key of the
kind ed25519 or RSA. **Use an account only for HonkDB, if you can.** Whoever can read all buckets of the account can read the backups. Without
[a key](#encrypt-the-database), the backups are not encrypted by HonkDB.

## One command

First [build the package](deploy.md#1-build-the-package-and-copy-it) with `ONLY="linux-arm64"`, but do not copy it: the script does that. Then look at
what it would make. With more than one build in `target`, write the full path of the package. This makes nothing:

```bash
packaging/cloud/create-aws.sh shop target/release-*/honkdb_*_arm64.deb --region us-east-1 --size medium --plan
```

`shop` is the name of the database. Run the command again without `--plan`. It shows the same and the number of your account, and starts only after
you write the name of the database:

```bash
packaging/cloud/create-aws.sh shop target/release-*/honkdb_*_arm64.deb --region us-east-1 --size medium
```

| Option | Without it | Values |
| --- | --- | --- |
| `--size` | `small` | `small`: `t4g.medium`, 2 processors, 4 GB. `medium`: `m7g.large`, 2 processors, 8 GB. `large`: `m7g.xlarge`, 4 processors, 16 GB |
| `--disk` | 20 | GB for the data, from 10 to 16384. Take at least five times the size of the database, because the machine keeps three backups |
| `--zone` | the first zone with this machine | a zone of the region, for example `us-east-1b` |
| `--key` | `~/.ssh/id_ed25519` | your SSH key, with its public part beside it in a file with `.pub` |

AWS makes all parts together, as one [stack](https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/stacks.html) with the name `shop`. At the
end, the server should run, with the first checked backup in the bucket and the next ones each hour. The script looks for this backup, and prints the
command to log in. It is good to know:

- Nobody can connect to the machine from the internet. SSH goes only through an
  [endpoint of AWS](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/connect-using-eice.html), which checks your AWS account first.
- **Did it stop in the middle?** Correct the cause, and run the same command with `--continue`. When AWS cannot make a part, it removes the others
  again, and you start without `--continue`. The script itself never deletes anything.
- The server gets half of the memory of the machine. It can connect only to programs on the same machine, so somebody who takes it over cannot send data
  out directly.
- Somebody who takes over the complete machine can write over old backups, and S3 keeps what was there before for only 7 more days. So look at your
  backups at least each week.

### Connect to it

The command to log in has the id of the machine. Put this id into `~/.ssh/config` on your computer, with your region and your key. `%h` stands for the id:

```text
Host shop
    HostName i-0123456789abcdef0
    User admin
    IdentityFile ~/.ssh/id_ed25519
    IdentitiesOnly yes
    ProxyCommand aws ec2-instance-connect open-tunnel --region us-east-1 --instance-id %h
```

The desktop app, the web interface and `honk connection` need no such entry. There, save the connection one time with **Custom tunnel command**: the id of the
machine as the SSH host, `admin` as the SSH user, your key, and this command, with your region:

```text
aws ec2-instance-connect open-tunnel --region us-east-1 --instance-id %h
```

For the other commands, `shop` is now the `HOST` in [deploy.md](deploy.md). Make a token and connect, with [step 3](deploy.md#3-make-a-token-and-connect) there. Steps 1, 2
and 4 are done, and the other steps there are for you too. AWS closes each connection through the endpoint
[after one hour](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/permissions-for-ec2-instance-connect-endpoint.html), so start the tunnel again then.

The later parts of this page use the names of the steps by hand. For [Open it to other computers](#open-it-to-other-computers) and
[Encrypt the database](#encrypt-the-database), first set your region and get the names of your firewall and role:

```bash
export AWS_REGION=us-east-1
SG=$(aws cloudformation describe-stack-resource --stack-name shop --logical-resource-id MachineRules --query StackResourceDetail.PhysicalResourceId --output text) && echo "$SG"
ROLE=$(aws cloudformation describe-stack-resource --stack-name shop --logical-resource-id Role --query StackResourceDetail.PhysicalResourceId --output text) && echo "$ROLE"
```

### Remove it

**These steps delete the machine, the database and all backups for good.** Keep a copy first.

**A copy of an encrypted database opens only with its key.** So before you delete the secret, look for the key in your password manager.

If you gave the machine an Elastic IP, release it first. If you encrypted the database, first delete the policy and the secret, with the names from
[above](#connect-to-it). AWS keeps the secret for 30 more days. The stack does not know these parts, and can fail to remove its own because of them:

```bash
aws iam delete-role-policy --role-name $ROLE --policy-name key && aws secretsmanager delete-secret --secret-id honk-key
```

Write down the ids of the machine and of its data disk, and the name of the bucket. When the stack is gone, it does not show them any more:

```bash
aws cloudformation describe-stacks --region us-east-1 --stack-name shop --query 'Stacks[0].Outputs[].[OutputKey,OutputValue]' --output table
```

Stop the machine first. AWS can damage a disk that is still in use when it takes it away:

```bash
aws ec2 stop-instances --region us-east-1 --instance-ids i-... && aws ec2 wait instance-stopped --region us-east-1 --instance-ids i-...
```

```bash
aws cloudformation update-termination-protection --region us-east-1 --no-enable-termination-protection --stack-name shop
```

```bash
aws cloudformation delete-stack --region us-east-1 --stack-name shop && aws cloudformation wait stack-delete-complete --region us-east-1 --stack-name shop
```

**The data disk and the bucket are still there, and cost money.** This deletes the disk with the database:

```bash
aws ec2 delete-volume --region us-east-1 --volume-id vol-...
```

For the bucket, use "Empty" and then "Delete" in the S3 console.

## The same steps by hand

These steps use a smaller machine, `t4g.small`, with Ubuntu 24.04. SSH is open for the address of your internet connection. The commands were compared with
the official documents on 2026-12-23, and those for the AWS CLI on the machine on 2026-12-27. The steps of [deploy.md](deploy.md) ran on Ubuntu 24.04, but
not on AWS and not on an ARM machine. For step 6, we installed the AWS CLI on Ubuntu 24.04 for Intel, and copied a file to a program that takes the place
of S3. The check of the signature ran there too.

Do all steps in one terminal, because they use these names. Bucket names are unique in all of AWS, so choose your own:

```bash
export AWS_REGION=us-east-1 BUCKET=my-honk-backups-4711 ROLE=honk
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

Someone who takes over the machine can write over old backups. With versions, S3 keeps what was there before for 7 more days, with the rule below, and
then deletes it. So look at your backups at least each week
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
  "Resource": "arn:aws:s3:::my-honk-backups-4711/backups/*"}]}
```

```bash
aws iam create-role --role-name honk --assume-role-policy-document file://trust.json
```

```bash
aws iam put-role-policy --role-name honk --policy-name upload --policy-document file://upload.json
```

```bash
aws iam create-instance-profile --instance-profile-name honk && aws iam add-role-to-instance-profile --role-name honk --instance-profile-name honk && aws iam wait instance-profile-exists --instance-profile-name honk
```

## 3. The firewall and the SSH key

A new security group has no inbound rules
([rules](https://docs.aws.amazon.com/vpc/latest/userguide/security-group-rules.html)). This opens SSH only
for your address:

```bash
SG=$(aws ec2 create-security-group --group-name honk --description "HonkDB" --query GroupId --output text)
```

```bash
aws ec2 authorize-security-group-ingress --group-id $SG --protocol tcp --port 22 --cidr "${MY_IP:?}/32"
```

```bash
aws ec2 import-key-pair --key-name honk --public-key-material fileb://$HOME/.ssh/id_ed25519.pub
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
VM=$(aws ec2 run-instances --image-id $AMI --instance-type t4g.small --key-name honk --security-group-ids $SG --associate-public-ip-address --iam-instance-profile Name=honk --metadata-options "HttpEndpoint=enabled,HttpTokens=required,HttpPutResponseHopLimit=1" --block-device-mappings "DeviceName=${ROOT:?},Ebs={Encrypted=true}" "DeviceName=/dev/sdf,Ebs={VolumeSize=20,VolumeType=gp3,Encrypted=true,DeleteOnTermination=false}" --query 'Instances[0].InstanceId' --output text)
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
sudo mkfs.ext4 /dev/nvme1n1 && sudo mkdir -p /srv/honk
```

```bash
echo "UUID=$(sudo blkid -s UUID -o value /dev/nvme1n1) /srv/honk ext4 defaults,nofail 0 2" | sudo tee -a /etc/fstab && sudo systemctl daemon-reload && sudo mount -a
```

Now do steps 1 to 3 of [deploy.md](deploy.md).

**A limit of this guide:** each program on the machine can use the role of the machine. So someone who takes over such a program can add backups, and
read the key of step 8. The package closes the address of the role for the server of HonkDB.
Run no other programs on this machine.

## 6. The upload

Install the AWS CLI on the machine with the script of AWS. Do not use the snap: it does not start
with the limits of the backup.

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

Write `/etc/honkdb/backup.conf` as root, for example with `sudo nano`, and with the name of your bucket and your region:

```sh
export AWS_DEFAULT_REGION=us-east-1
upload() { aws s3 cp --only-show-errors "$1" s3://my-honk-backups-4711/backups/; }
```

Continue with step 4 of [deploy.md](deploy.md). To restore, copy a backup with your own account, not with
the machine: `aws s3 cp s3://$BUCKET/backups/NAME .`

## Open it to other computers

For charts that people read without an account, do not open port 7600. Use the port for live views, see
[Show live views to other people](deploy.md#show-live-views-to-other-people).

Only for step 6 of [deploy.md](deploy.md#6-open-it-to-other-computers). For a machine from [one command](#one-command), first get
[its names](#connect-to-it). An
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

Only for step 8 of [deploy.md](deploy.md#8-encrypt-the-database). For a machine from [one command](#one-command), first get
[its names](#connect-to-it). On your computer, put the key in
[Secrets Manager](https://docs.aws.amazon.com/secretsmanager/latest/userguide/create_secret.html). Look at its
[price](https://aws.amazon.com/secrets-manager/pricing/):

```bash
KEY=$(aws secretsmanager create-secret --name honk-key --secret-string file://honk.key --query ARN --output text)
```

The role of the machine can read only this secret
([policies](https://docs.aws.amazon.com/secretsmanager/latest/userguide/auth-and-access_iam-policies.html)):

```bash
aws iam put-role-policy --role-name $ROLE --policy-name key --policy-document "{\"Version\":\"2012-10-17\",\"Statement\":[{\"Effect\":\"Allow\",\"Action\":\"secretsmanager:GetSecretValue\",\"Resource\":\"$KEY\"}]}"
```

On the machine, write `/etc/honkdb/key.conf` as root, with your region
([get the value](https://docs.aws.amazon.com/secretsmanager/latest/userguide/retrieving-secrets_cli.html)). The
AWS CLI is from step 6, or the one command installed it:

```sh
load() { aws secretsmanager get-secret-value --region us-east-1 --secret-id honk-key --query SecretString --output text; }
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
| One command: `t4g.medium`, `m7g.large`, `m7g.xlarge` | [EC2 prices](https://aws.amazon.com/ec2/pricing/on-demand/). The free trial is only for `t4g.small` |
| Public IPv4 address | $0.005 each hour, about $3.65 each month ([AWS](https://aws.amazon.com/vpc/pricing/)) |
| gp3 disk of 20 GiB | $0.08 for each GiB and month, thus $1.60 ([EBS](https://aws.amazon.com/ebs/pricing/)), and the system disk |
| Backups | from $0.023 for each GB and month ([S3](https://aws.amazon.com/s3/pricing/)). With one copy each hour for 30 days, and 7 more days as an [old version](https://docs.aws.amazon.com/AmazonS3/latest/userguide/intro-lifecycle-rules.html), S3 holds about 890 copies |

For a large database, these copies are the main cost: 1 GB of data is about $20 each month. Set
[another time](install.md#back-up-each-hour) in the timer, or fewer days in `lifecycle.json`.

## Delete everything

For a machine from [one command](#one-command), use [its own commands](#remove-it). **This deletes the database and all backups.** Keep a copy first.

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
aws ec2 delete-security-group --group-id $SG && aws ec2 delete-key-pair --key-name honk
```

**A copy of an encrypted database opens only with its key.** So before you delete the secret, look for the key in your password manager.
If you encrypted the database, first delete the policy and the secret. AWS keeps the secret for 30 more days:

```bash
aws iam delete-role-policy --role-name honk --policy-name key && aws secretsmanager delete-secret --secret-id honk-key
```

```bash
aws iam remove-role-from-instance-profile --instance-profile-name honk --role-name honk && aws iam delete-instance-profile --instance-profile-name honk && aws iam delete-role-policy --role-name honk --policy-name upload && aws iam delete-role --role-name honk
```

A bucket with versions must lose all versions first
([delete-bucket](https://docs.aws.amazon.com/cli/latest/reference/s3api/delete-bucket.html)). The easiest way
is "Empty" and then "Delete" in the S3 console.
