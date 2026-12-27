# Azure: the machine, the disk and the backups

This guide makes one virtual machine with a managed disk, and a storage account for backups. Then
[deploy.md](deploy.md) installs the server directly on it, as a service. These commands cost money from the first hour, see
[Cost](#cost).

**Nobody has tried this guide on Azure yet.** The commands were compared with the official documents on 2026-12-23. The steps of
[deploy.md](deploy.md) ran on Ubuntu 24.04, but not on Azure. The upload with the Azure CLI as the user of the backup never ran.

Why not Container Apps or Container Instances: their only lasting storage is Azure Files, a network disk
([Container Apps](https://learn.microsoft.com/en-us/azure/container-apps/storage-mounts),
[Container Instances](https://learn.microsoft.com/en-us/azure/container-instances/container-instances-volume-azure-files)),
which the server refuses.

You need the [Azure CLI](https://learn.microsoft.com/en-us/cli/azure/install-azure-cli) after `az login`. Do
all steps in one terminal, because they use these names. The name of a storage account is unique in all
of Azure and has 3 to 24 small letters and digits, so choose your own:

```bash
export RG=lobster LOCATION=eastus ACCOUNT=mylobster4711
```

The firewall needs the IPv4 address of your internet connection. This asks for it, and accepts only one IPv4 address:

```bash
unset MY_IP
IP=$(curl -4fsS https://checkip.amazonaws.com) || IP=
case "$IP" in 0.0.0.0 | *[^0-9.]*) IP= ;; esac
if printf '%s\n' "$IP" | grep -Eq '^((25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])\.){3}(25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])$'; then MY_IP=$IP; echo "Your address is $MY_IP"; else echo "This is not an IPv4 address. Stop here."; fi
```

Look at the address before you go on. Without a correct one, the firewall commands below stop with an error, because of `:?`.

```bash
az group create --name $RG --location $LOCATION
```

## 1. The firewall

The rule opens SSH only for your address. The default rules of the group refuse all other traffic from the
internet ([overview](https://learn.microsoft.com/en-us/azure/virtual-network/network-security-groups-overview),
[rule](https://learn.microsoft.com/en-us/cli/azure/network/nsg/rule)):

```bash
az network nsg create --resource-group $RG --name lobster
```

```bash
az network nsg rule create --resource-group $RG --nsg-name lobster --name ssh --priority 100 --source-address-prefixes "${MY_IP:?}/32" --destination-port-ranges 22 --protocol Tcp --access Allow
```

## 2. The machine

`Standard_B2als_v2` has 2 processors and 4 GiB
([sizes](https://learn.microsoft.com/en-us/azure/virtual-machines/sizes/general-purpose/basv2-series)). The ARM
size `B2pls_v2` costs less, but the documents do not say that it has
[Trusted Launch](https://learn.microsoft.com/en-us/azure/virtual-machines/trusted-launch), which checks the start of
the system. Do not
use the older sizes such as `B1ms`: Azure retires them
([retirements](https://learn.microsoft.com/en-us/azure/virtual-machines/sizes/lifecycle/retirements-and-capacity-restrictions)).
Azure encrypts each disk
([encryption](https://learn.microsoft.com/en-us/azure/virtual-machines/disk-encryption)).

`--data-disk-caching None` is for disks with many writes. Never use `ReadWrite` for a database: "can lead to
data loss, if the VM crashes"
([Microsoft](https://learn.microsoft.com/en-us/azure/virtual-machines/premium-storage-performance)).

```bash
az vm create --resource-group $RG --name lobster --location $LOCATION --image Canonical:ubuntu-24_04-lts:server:latest --size Standard_B2als_v2 --admin-username ubuntu --generate-ssh-keys --nsg lobster --public-ip-sku Standard --assign-identity '[system]' --security-type TrustedLaunch --enable-secure-boot true --enable-vtpm true --storage-sku Premium_LRS --data-disk-sizes-gb 32 --data-disk-caching None --data-disk-delete-option Detach
```

([vm create](https://learn.microsoft.com/en-us/cli/azure/vm)). The answer has `publicIpAddress`. The SSH name is
`ubuntu@` and this address.

**A limit of this guide:** each program on the machine can use the
[identity of the machine](https://learn.microsoft.com/en-us/azure/virtual-machines/instance-metadata-service).
So someone who takes over such a program can read and replace the backups, and read the key of step 8. The settings of the server in
[Back up each hour](install.md#back-up-each-hour) close the address of the identity for LobsterDB. Azure has a
[second address](https://learn.microsoft.com/en-us/azure/virtual-network/what-is-ip-address-168-63-129-16) for its agent, so write
`IPAddressDeny=169.254.169.254 168.63.129.16` there. Do not close it for the complete machine, because the agent needs it. Run no other programs on
this machine.

## 3. The data disk

On the machine. A name such as `sdc` can change at each start, but this link always goes to the data disk
([source](https://learn.microsoft.com/en-us/azure/virtual-machines/linux/add-disk)). The disk must have 32 GiB
and no `FSTYPE`:

```bash
DISK=$(readlink -f /dev/disk/azure/scsi1/lun0); lsblk -o NAME,SIZE,FSTYPE,MOUNTPOINT $DISK
```

**`mkfs` deletes all data on a disk:**

```bash
sudo mkfs.ext4 $DISK && sudo mkdir -p /srv/lobster
```

```bash
echo "UUID=$(sudo blkid -s UUID -o value $DISK) /srv/lobster ext4 defaults,nofail 0 2" | sudo tee -a /etc/fstab && sudo systemctl daemon-reload && sudo mount -a
```

Now do steps 1 to 3 of [deploy.md](deploy.md). Build with `ONLY="linux-amd64"`, and write `amd64` for `arm64` in the command that copies the package.

## 4. The storage for backups

On your computer. The account has no public access and no shared keys, only identities
([account](https://learn.microsoft.com/en-us/cli/azure/storage/account)):

```bash
az storage account create --name $ACCOUNT --resource-group $RG --location $LOCATION --kind StorageV2 --sku Standard_LRS --allow-blob-public-access false --allow-shared-key-access false --min-tls-version TLS1_2 --https-only true
```

Azure has no ready role that can add blobs but not delete them. So keep versions and deleted blobs for 14
days, in case someone takes over the machine:

```bash
az storage account blob-service-properties update --account-name $ACCOUNT --resource-group $RG --enable-versioning true --enable-delete-retention true --delete-retention-days 14 --enable-container-delete-retention true --container-delete-retention-days 14
```

You need a role for the data yourself, also as the owner of the account. It can take 10 minutes until a
role works ([roles](https://learn.microsoft.com/en-us/azure/storage/blobs/assign-azure-role-data-access)):

```bash
SCOPE=$(az storage account show --name $ACCOUNT --resource-group $RG --query id --output tsv)
```

```bash
az role assignment create --role "Storage Blob Data Contributor" --assignee-object-id $(az ad signed-in-user show --query id --output tsv) --assignee-principal-type User --scope $SCOPE
```

```bash
az storage container create --account-name $ACCOUNT --name backups --auth-mode login
```

The machine gets the role only for this container:

```bash
az role assignment create --role "Storage Blob Data Contributor" --assignee-object-id $(az vm show --resource-group $RG --name lobster --query identity.principalId --output tsv) --assignee-principal-type ServicePrincipal --scope $SCOPE/blobServices/default/containers/backups
```

Delete backups after 30 days
([lifecycle](https://learn.microsoft.com/en-us/azure/storage/blobs/lifecycle-management-policy-delete)). Save this
as `policy.json`:

```json
{"rules": [{"name": "old-backups", "enabled": true, "type": "Lifecycle", "definition": {
  "filters": {"blobTypes": ["blockBlob"]},
  "actions": {"baseBlob": {"delete": {"daysAfterModificationGreaterThan": 30}},
    "version": {"delete": {"daysAfterCreationGreaterThan": 30}}}}}]}
```

```bash
az storage account management-policy create --account-name $ACCOUNT --resource-group $RG --policy @policy.json
```

## 5. The upload

On the machine, install the Azure CLI from the package source of Microsoft
([source](https://learn.microsoft.com/en-us/cli/azure/install-azure-cli-linux?pivots=apt)) and sign in with the
identity of the machine
([identity](https://learn.microsoft.com/en-us/cli/azure/authenticate-azure-cli-managed-identity)):

```bash
sudo install -d -m 755 /etc/apt/keyrings && sudo curl -fsSL https://packages.microsoft.com/keys/microsoft.asc -o /etc/apt/keyrings/microsoft.asc
```

Look at the key before you go on:

```bash
gpg --show-keys --with-fingerprint /etc/apt/keyrings/microsoft.asc
```

- **It must show exactly one key**, thus one line that starts with `pub`. A changed file can have the correct key and a
  second one, and `apt` would trust both.
- Its fingerprint must be `BC52 8686 B50D 79E3 39D3 721C EB3E 94AD BE12 29CF`.

If one of them is different, delete the file and stop.

Two pages of Microsoft are the source, and both were read on 2026-12-24. The install guide above uses the file
`microsoft.asc` for this package source, and its list has Ubuntu 24.04. The
[page about the keys](https://learn.microsoft.com/en-us/linux/packages) has the fingerprint of that file. It does not
name the Azure CLI. Microsoft also has a newer key for other package sources, so look at both pages again before you start.

```bash
printf 'Types: deb\nURIs: https://packages.microsoft.com/repos/azure-cli/\nSuites: noble\nComponents: main\nSigned-By: /etc/apt/keyrings/microsoft.asc\n' | sudo tee /etc/apt/sources.list.d/azure-cli.sources
```

```bash
sudo apt-get update && sudo apt-get install -y azure-cli
```

`noble` is Ubuntu 24.04. With `Signed-By`, `apt` accepts from this source only lists that this key signed, and it compares
each package with the checksum in the list. This does not protect you from a wrong key, so compare the fingerprint.

Make the folder for the settings, which only root can open:

```bash
sudo install -d -o root -g root -m 700 /etc/lobster
```

Write `/etc/lobster/backup.conf` as root, for example with `sudo nano`, and with the name of your account:

```sh
BACKUP_DIR=/srv/lobster/backups
export AZURE_CONFIG_DIR=/tmp/azure
upload() {
    az login --identity --output none
    az storage blob upload --account-name mylobster4711 --container-name backups \
        --name "${1##*/}" --file "$1" --auth-mode login --only-show-errors --output none
}
```

The Azure CLI writes its login into the home folder, which the backup cannot open.
[`AZURE_CONFIG_DIR`](https://learn.microsoft.com/en-us/cli/azure/azure-cli-configuration) gives it another folder, and `/tmp` belongs to this
service alone.

Without `--overwrite`, the command never replaces a backup
([upload](https://learn.microsoft.com/en-us/cli/azure/storage/blob)).

Continue with step 4 of [deploy.md](deploy.md). To restore, copy a backup with your own account:
`az storage blob download --account-name $ACCOUNT --container-name backups --name NAME --file NAME --auth-mode login`

## Open it to other computers

Only for step 6 of [deploy.md](deploy.md). The address of the machine is fixed, because it is of the type
Standard ([addresses](https://learn.microsoft.com/en-us/azure/virtual-network/ip-services/public-ip-addresses)).
Port 80 is open to all addresses, but only for the certificate. Port 7600 is open only for your own address. For more
computers, write their addresses after it, with a space between them. Do not open port 7600 with `'*'`:

```bash
az network nsg rule create --resource-group $RG --nsg-name lobster --name certificate --priority 110 --source-address-prefixes '*' --destination-port-ranges 80 --protocol Tcp --access Allow
```

Your address can have changed since the start of this page, so run the step that asks for it again just before you open
port 7600.

```bash
az network nsg rule create --resource-group $RG --nsg-name lobster --name tls --priority 120 --source-address-prefixes "${MY_IP:?}/32" --destination-port-ranges 7600 --protocol Tcp --access Allow
```

## Encrypt the database

Only for step 8 of [deploy.md](deploy.md#8-encrypt-the-database). On your computer, make a
[Key Vault](https://learn.microsoft.com/en-us/cli/azure/keyvault) for this one key. Its name must be free in
all of Azure. Look at its [price](https://azure.microsoft.com/pricing/details/key-vault/):

```bash
az keyvault create --name $ACCOUNT-key --resource-group $RG --location $LOCATION --enable-rbac-authorization true
```

```bash
VAULT=$(az keyvault show --name $ACCOUNT-key --query id --output tsv)
```

You need a role for the content yourself, and it can take some minutes until it works
([roles](https://learn.microsoft.com/en-us/azure/key-vault/general/rbac-guide)):

```bash
az role assignment create --role "Key Vault Secrets Officer" --assignee-object-id $(az ad signed-in-user show --query id --output tsv) --assignee-principal-type User --scope $VAULT
```

```bash
az keyvault secret set --vault-name $ACCOUNT-key --name lobster-key --file lobster.key --output none
```

The machine can only read:

```bash
az role assignment create --role "Key Vault Secrets User" --assignee-object-id $(az vm show --resource-group $RG --name lobster --query identity.principalId --output tsv) --assignee-principal-type ServicePrincipal --scope $VAULT
```

On the machine, write `/etc/lobster/key.conf` as root, with the name of your vault
([secret](https://learn.microsoft.com/en-us/cli/azure/keyvault/secret)). The Azure CLI is from step 5:

```sh
export AZURE_CONFIG_DIR=/tmp/azure
load() {
    az login --identity --output none &&
        az keyvault secret show --vault-name mylobster4711-key --name lobster-key --query value --output tsv
}
```

## A larger disk

A disk can grow while the server runs, but it cannot become smaller. The price goes up in steps: 32, 64,
128 GiB ([expand](https://learn.microsoft.com/en-us/azure/virtual-machines/linux/expand-disks)). Find its name with
`az disk list --resource-group $RG --output table`:

```bash
az disk update --resource-group $RG --name DISK_NAME --size-gb 64
```

On the machine:

```bash
DISK=$(readlink -f /dev/disk/azure/scsi1/lun0); echo 1 | sudo tee /sys/class/block/${DISK##*/}/device/rescan && sudo resize2fs $DISK
```

## Cost

Prices for East US from the
[price service of Azure](https://learn.microsoft.com/en-us/rest/api/cost-management/retail-prices/azure-retail-prices),
read on 2026-12-23. Look at the [calculator](https://azure.microsoft.com/pricing/calculator/) before you start:

| Part | Price |
| --- | --- |
| `Standard_B2als_v2` | $0.0376 each hour, about $27.50 each month |
| Premium SSD of 32 GiB | $5.28 each month, and the system disk |
| Public IPv4 address | [Prices](https://azure.microsoft.com/en-us/pricing/details/ip-addresses/) |
| Backups | $0.0208 for each GB and month. With one copy each hour for 30 days, and 14 more days for deleted ones, there are about 1,060 copies |

For a large database, these copies are the main cost: 1 GB of data is about $22 each month. Set
`OnCalendar=daily` in the timer, or fewer days in `policy.json`.

## Delete everything

**This deletes the machine, the database and all backups, and nobody can undo it**
([source](https://learn.microsoft.com/en-us/azure/azure-resource-manager/management/delete-resource-group)). Keep a
copy first. All parts of this guide are in one resource group:

```bash
az group delete --name $RG
```

A deleted key vault stays for some time, and its name is not free until then
([soft delete](https://learn.microsoft.com/en-us/azure/key-vault/general/soft-delete-overview)).
