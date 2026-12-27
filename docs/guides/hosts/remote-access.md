# Remote Access

Leave Dokime at the bench and work from any PC on the network. An **access file** (`.pair`) holds everything a client needs:
the address, a key and the host's certificate.

## Share From the App

On the bench PC, open **Settings > Sharing**:

1. Set **Listener Address** to the address other PCs reach this one at, such as `192.168.1.20:7443`.
2. Turn on **Remote Listener**. On Windows, **Allow Access** opens the firewall.
3. Click **Create Access File** and give the file to one person.

On the other PC, open **Settings > Connection > Import Pairing** and choose the file. **Connect Locally** goes back to its own
host.

## Share From a PC Without a Screen

Start a host with the [`dokime` command](../../getting-started/installation.md#command-only):

```sh
dokime server --endpoint 127.0.0.1:7000 --storage ./data
```

It accepts connections from that PC only. In a second terminal, open it to the network and create an access file:

```sh
dokime --endpoint http://127.0.0.1:7000 access listen 192.168.1.20:7443
dokime --endpoint http://127.0.0.1:7000 access pairing export --label Lab --out lab.pair
```

:::note
A new listener address or name makes existing access files useless. Create new ones after a change.
:::

## Use the Access File

In a terminal:

```sh
dokime --remote lab.pair cycle list
dokime --remote lab.pair execution start <execution>
```

In Python:

```python
client = await connect("lab.pair")
```

Or set `DOKIME_REMOTE=lab.pair` in the environment and leave it out everywhere. The SDKs also read it from a `.env` file.

## Withdraw Access

**Settings > Sharing > Access Files** lists each file by its label. **Revoke** ends one. **Rotate Certificate** ends all of them.

## Security

The connection is encrypted, and the client accepts only the certificate in its file. Anyone with the file can run tests and
read results, so send it like a password, one per person. Open the listener on networks you trust, not on the internet.
