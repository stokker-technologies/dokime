# Use an Assistant

Let an artificial intelligence assistant plan cases, start runs and read results. The desktop app is an
[MCP](https://modelcontextprotocol.io) server, so any assistant that speaks MCP over HTTP can connect.

## Connect

1. Open **Settings > Assistants** and check that it is switched on.
2. Click **Copy Setup**.
3. Paste the result into your assistant's MCP configuration.

![The Assistants page in Settings](../../screenshots/assistants-light.png)

What you paste looks like this, with your own key in it:

```json
{
  "mcpServers": {
    "dokime": {
      "type": "http",
      "url": "http://127.0.0.1:7338/mcp",
      "headers": { "Authorization": "Bearer <key>" }
    }
  }
}
```

## Ask

> Run Thermal Soak at 60, 85 and 105 °C. Which one crossed the limit, and when?

The assistant works on the host the app is connected to, local or remote. You see its runs appear in the app like your own.

## What It Can Do

It can browse suites, create cases and cycles, start and stop runs, answer prompts, read samples, records and statistics,
and write notes. Public [operations](../plugins/operations.md) of your plugins become tools too.

It cannot read secrets, change settings, install plugins, share access or delete anything.
[Assistant Tools](../../reference/assistant-tools.md) lists every tool.

:::caution
A started test moves real hardware. Give the key only to an assistant you would let press **Start**.
:::

## Security

The server listens on this PC only, needs the key on every request and refuses requests from web pages.
