# CR-Switch

Connect CloudRelay API keys to Codex, Claude Code, OpenCode, and other tools with CR-Switch. Sign in, choose a key, and CR-Switch fills in the connection settings.

## Connect a tool

If your home page shows **Proxy groups**, follow these steps. For the advanced interface, start with “Download and install” below.

1. Open **Proxy** and choose **Sign in / Register**. Authorize CloudRelay and wait for your routes to sync.
2. Expand the tool you want to use and select a route. If you see only **Auto setup** and **Direct**, select **Auto setup** to prepare the key and group for that tool.
3. Check that a checkmark appears next to your route, then open the tool. Restart it if prompted.

Keep CR-Switch running while using the proxy. Select **Direct** to restore the tool’s original connection.

## Switch and sync routes

- **One tool** — Expand its group and choose a route. The group header shows your selection.
- **All tools** — Select **Proxy all** or **Direct all** in the upper right, then check each group.
- **Refresh routes** — After editing keys or groups on the website, return to **Proxy** and use the refresh button in the upper right.

## Wallet, invites and support

- Open **Wallet balance** to check your credits. After a top-up, check **Orders** or refresh your balance. Open **Usage & billing** to review charges.
- Open **Invite friends** and choose **Copy invitation link**. You can also review referrals and rebates. Check the account before transferring rebates to your balance.
- Open **Support** and choose **New ticket**. Describe the problem, the tool and when it happened. Preview the ticket before sending it. Leave out passwords, complete keys and conversation content.

Choose **Advanced mode** to manage clients, groups and keys. Select **Back to proxy groups** to return to the simple interface.

## Download and install

1. Open [Downloads](/downloads) and pick the CR-Switch installer for your Windows, macOS, or Linux device.
2. Install and open CR-Switch. If you still need a coding tool, you can install Codex, Claude Code, or OpenCode from **Apps** in the CR-Switch sidebar.

## Sign in and sync API keys

1. Select **CloudRelay** in the CR-Switch sidebar, then select **Sign in to CloudRelay**.
2. Choose **Continue in browser**, sign in to CloudRelay, and approve access. When **Sign in with password** is available, you can also use your CloudRelay email and password in the app.
3. Return to CR-Switch and wait for your keys to appear. Select **Sync keys** after creating or editing a key on the website. If you need a key, create one and pick a group on the [API Keys](/keys) page.

## Use a key in your coding tool

1. Find your key on the **CloudRelay** page and look for your tool under **Compatible clients**.
2. Select the tool in the sidebar, find the CloudRelay provider card with the same name, and use the card's action to enable, switch to, or add it. This is the step that puts the synced key to use.
3. Restart the tool if it still uses the previous settings. In tools that can use several providers, such as OpenCode, select the model you just added.

## Add a provider

You can also connect manually. Copy a key from the [API Keys](/keys) page. In CR-Switch, select your tool, click **+** in the top right, and choose **Custom Configuration**. Enter a provider name, the key, and the settings below.

### What to enter for each tool

| Tool | API URL | Other settings |
| --- | --- | --- |
| Claude Code | `https://vpsairobot.com` | Use Anthropic Messages and select a default model. |
| Codex | `https://vpsairobot.com/v1` | Select **Responses (native)** as the upstream format and enter a model ID. |
| OpenCode | `https://vpsairobot.com/v1` | Use **OpenAI Compatible** and add the model IDs you want. |

After adding the provider, enable its card in the provider list. See [Models](/docs/api/models) to look up model IDs.

## Import with a deep link

To import a Codex provider from a link, replace `sk-YOUR_KEY` and `YOUR_MODEL_ID` with your own values. Open the link and review the settings in the CR-Switch dialog before confirming the import. Use the link on your own computer because it contains the full key.

```text
crswitch://v1/import?resource=provider&app=codex&name=CloudRelay&endpoint=https%3A%2F%2Fvpsairobot.com%2Fv1&apiKey=sk-YOUR_KEY&model=YOUR_MODEL_ID
```

## Model selection and reasoning display

Select the model in your coding tool. Whether the tool shows reasoning depends on the model and API format. See the guides for [Claude Code](/docs/tools/claude-code), [Codex](/docs/tools/codex), or [OpenCode](/docs/tools/opencode).

## Troubleshooting

| Problem | What to do |
| --- | --- |
| A new key is missing | Open **CloudRelay** in CR-Switch and select **Sync keys**. |
| The key appears but is unavailable for your tool | Expand **Unavailable clients** to see why. Check that the key is active, belongs to a group, and has access to a model that works with your tool. |
| The key requires routing mode | Open **Routing** on the tool's page, select **Start routing**, and enable the card. Keep CR-Switch open while routing. |
