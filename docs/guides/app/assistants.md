# Use an Assistant

You can ask an artificial intelligence assistant to run a test and explain the result. The desktop app offers its functions
through the [Model Context Protocol](https://modelcontextprotocol.io) (MCP), which most assistants understand.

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

Try something like this:

> Run Thermal Soak at 60, 85 and 105 °C. Which one crossed the limit, and when?

The assistant uses the same host as your app. Its runs appear in the app like your own, and you can stop them there.

## What It Can Do

It can browse suites, create cases and cycles, start and stop runs, answer prompts, read samples, records and statistics,
and write notes. Public [operations](../plugins/operations.md) of your plugins become tools too.

It cannot read secrets, change settings, install plugins, share access or delete anything.
[Assistant Tools](../../reference/assistant-tools.md) lists every tool.

:::caution
A test moves real hardware. Connect only an assistant you would trust to press **Start**.
:::

## Who Can Reach It

Only programs on this PC, and only with the key. Requests from web pages are refused.
