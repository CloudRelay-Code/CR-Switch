# CR-Switch

用 CR-Switch 把 CloudRelay 的 API Key 接到 Codex、Claude Code、OpenCode 等工具。登录后就能选 Key，CR-Switch 会填写连接所需的设置。

## 连接第一条线路

如果首页是 **代理组**，请按以下步骤连接。使用高级模式的用户可以从下方的「下载和安装」开始。

1. 打开 **代理**，点 **登录 / 注册**。按提示完成 CloudRelay 授权，返回后等待线路同步。
2. 展开要使用的工具，点一条可用线路。首次接入时，如果只看到 **自动配置** 和 **直连**，点 **自动配置**，让 CR-Switch 准备所需的密钥和分组。
3. 确认线路旁出现勾选标记，再打开编程工具。若工具已经在运行，按提示重启它。

使用代理期间，请保持 CR-Switch 运行。选择 **直连** 即可让这个工具恢复原来的连接方式。

## 切换和同步线路

- **切换一个工具**　展开对应的代理组，点目标线路。组标题会显示当前选择。
- **批量切换**　用右上角的 **全部代理** 或 **全部直连**。切换后可逐组核对结果。
- **更新线路**　在网页上调整密钥或分组后，回到 **代理** 页，点右上角的刷新图标同步线路。

## 余额、邀请与工单

- 打开 **钱包余额** 查看可用积分。充值后可在 **充值订单** 核对结果，也可以点刷新图标重新读取余额。查看实际消耗请打开 **用量与账单**。
- 打开 **邀请好友**，点 **复制邀请链接**。同一页可以查看邀请记录和返利，转入余额前请核对账户。
- 打开 **客服**，点 **新建工单**。填写问题、发生时间和工具名称，预览后再发送。请勿粘贴完整密钥、密码或会话内容。

需要管理客户端、分组或密钥时，点 **高级模式**。选择 **返回代理组** 可以回到简洁模式。

## 下载和安装

1. 打开[下载中心](/downloads)，选择与你的 Windows、macOS 或 Linux 设备匹配的 CR-Switch 安装包。
2. 安装并打开 CR-Switch。还没有装编程工具的话，可以在 CR-Switch 左侧的 **应用** 页面安装 Codex、Claude Code 或 OpenCode。

## 登录并同步 API Key

1. 在 CR-Switch 左侧点 **CloudRelay**，再点 **登录 CloudRelay**。
2. 点 **在浏览器中继续**，登录 CloudRelay 并确认授权。界面提供 **用密码登录** 时，也可以直接使用 CloudRelay 的邮箱和密码。
3. 回到 CR-Switch，等待 Key 列表出现。如果刚在网页上创建或修改了 Key，点 **同步 Key**。还没有 Key 时，可以去 [API 密钥](/keys) 创建一把并为它选择分组。

## 在工具里使用 Key

1. 在 **CloudRelay** 页面找到这把 Key，看看 **兼容的客户端** 里有没有你要用的工具。
2. 在左侧选中该工具，找到同名的 CloudRelay 供应商卡片。按卡片提示启用、切换或添加。同步 Key 后需要做这一步，工具才会使用它。
3. 如果工具仍使用旧配置，关闭后重新打开。OpenCode 等允许同时添加多家供应商的工具，还要在工具里选用刚添加的模型。

## 添加服务商

也可以手动接入。先从 [API 密钥](/keys) 复制 Key。在 CR-Switch 左侧选中目标工具，点右上角 **+**，选择 **自定义配置**，填写供应商名称、Key 和下表对应的设置。

### 各工具填写什么

| 工具 | API 地址 | 还要填写 |
| --- | --- | --- |
| Claude Code | `https://vpsairobot.com` | 用 Anthropic Messages，选好默认模型。 |
| Codex | `https://vpsairobot.com/v1` | 上游格式选 **Responses（原生）**，填写模型 ID。 |
| OpenCode | `https://vpsairobot.com/v1` | 使用 **OpenAI Compatible**，添加要用的模型 ID。 |

添加后，回到供应商列表启用这张卡。模型 ID 可以按[查询可用模型](/docs/api/models)里的方法获取。

## 用深度链接导入

如果需要用链接导入 Codex 的服务商配置，把示例中的 `sk-YOUR_KEY` 和 `YOUR_MODEL_ID` 换成自己的值。在本机打开链接，在 CR-Switch 弹窗中核对并确认导入。链接里含有完整的 Key，请在本机使用。

```text
crswitch://v1/import?resource=provider&app=codex&name=CloudRelay&endpoint=https%3A%2F%2Fvpsairobot.com%2Fv1&apiKey=sk-YOUR_KEY&model=YOUR_MODEL_ID
```

## 选择模型和显示推理

在编程工具里选择模型。推理能否显示取决于模型和工具所用的接口。具体配置见 [Claude Code](/docs/tools/claude-code)、[Codex](/docs/tools/codex) 和 [OpenCode](/docs/tools/opencode) 的教程。

## 常见问题

| 遇到的问题 | 可以怎么做 |
| --- | --- |
| 找不到刚创建的 Key | 在 CR-Switch 的 **CloudRelay** 页面点 **同步 Key**。 |
| Key 有显示，但当前工具用不了 | 展开 **不可用的客户端** 查看原因。确认 Key 仍有效、已绑定分组，且分组有该工具能用的模型。 |
| Key 显示需要路由模式 | 在目标工具页打开 **路由**，点 **开始路由**，再启用卡片。使用路由时保持 CR-Switch 运行。 |
