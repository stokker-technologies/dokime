# Share Runs Through Microsoft Fabric

If your company uses Microsoft Fabric, several test stations can share their finished runs through a Lakehouse, and you can
build Power BI reports on them. The plugin for it comes with the app.

## What You Need

- A Fabric workspace with a Lakehouse.
- An app registration in Microsoft Entra, with its tenant and application ID.

## Set Up Each Station

Open **Settings > Plugins > Microsoft Fabric**:

| Setting | Value |
| --- | --- |
| **Shared Store** | The Lakehouse folder all stations use: `https://onelake.dfs.fabric.microsoft.com/<workspace>/<lakehouse>.Lakehouse/Files/dokime` |
| **Tenant**, **App ID** | From the app registration |

Then sign in:

- **Sign In** opens the browser.
- **Sign In With a Code** works from another device, when Dokime runs on a PC without a screen.
- A PC without a user can use the **App Secret** instead, stored under **Settings > Secrets**.

Finally choose **Microsoft Fabric** as the **Shared Store** under **Settings > Sync**, where you also set how often it runs.

## What Is Shared

Finished executions and sealed cycles. They appear on every station that uses the same folder, read-only like any other
finished run. Tests still run and store their data locally, so a lost connection does not stop them.

## Power BI

| Setting | Value |
| --- | --- |
| **Power BI Tables** | Landing zone of a mirrored database: `https://onelake.dfs.fabric.microsoft.com/<workspace>/<database>.MountedRelationalDatabase/Files/LandingZone` |
| **Power BI Model** | Name of the semantic model Dokime creates over the tables |

Dokime writes one row per execution this station ran and generates the model over them. Leave a field empty to publish
nothing there.

National clouds also need their own **Sign-In Endpoint** and **Fabric API Endpoint**.
