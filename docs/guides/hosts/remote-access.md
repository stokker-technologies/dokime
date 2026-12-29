# Reach a Bench From Another PC

The instruments are in the lab, and you are at your desk. Let the PC in the lab run the tests, and connect to it over the
network.

For that you create an **access file** on the lab PC. It ends in `.pair` and holds the address, a key and the certificate of the
host. Whoever has the file can connect.

## Share From the App

On the bench PC, open **Settings > Sharing**:

1. Set **Listener Address** to the address other PCs reach this one at, such as `192.168.1.20:7443`.
2. Turn on **Remote Listener**. On Windows, **Allow Access** opens the firewall.
3. Click **Create Access File** and give the file to one person.

On your PC, open **Settings > Connection > Import Pairing** and choose the file. From now on your app shows the tests and
results of the lab PC. **Connect Locally** takes you back to your own.

## Share From a PC Without a Screen

Start a host with the [`dokime` command](../../getting-started/installation.md#command-only):

```sh
dokime server --endpoint 127.0.0.1:7000 --storage ./data
```

So far it accepts connections from its own PC only. In a second terminal, open it to the network and create an access file:

```sh
dokime --endpoint http://127.0.0.1:7000 access listen 192.168.1.20:7443
dokime --endpoint http://127.0.0.1:7000 access pairing export --label Lab --out lab.pair
```

:::note
If you change the address later, existing access files stop working. Create new ones.
:::

## Use the Access File

In a terminal:

```sh
dokime --remote lab.pair cycle list
dokime --remote lab.pair execution start <execution>
```

In a script, pass the file when you [connect](../automation/scripts.md#connect).

You can also set `DOKIME_REMOTE=lab.pair` in the environment. Then the command and your scripts use it without being told.

## Take Access Away

**Settings > Sharing > Access Files** lists each file by its label. **Revoke** ends one of them, and **Rotate Certificate** ends all.

## Keep It Safe

The connection is encrypted, and a client accepts only the certificate in its file. But anyone who has the file can run your
tests and read your results. Treat it like a password, give each person their own, and open the host only to networks you
trust, never to the internet.
