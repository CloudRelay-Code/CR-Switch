// Links that shipped in CC-Switch presets. Exact matches protect user-defined
// portals, query parameters and API endpoints when opening an existing card.
const legacyWebsites: ReadonlyMap<string, string> = new Map([
  ["88api.ai/sign-up?aff=HSGY", "https://88api.ai/sign-up"],
  ["9527.codes/register?aff=e5zI", "https://9527.codes/register"],
  ["9527.codes/register?channel=ccs", "https://9527.codes/register"],
  ["a6api.com/register?aff=AqNr", "https://a6api.com/register"],
  ["a6api.vip/register?aff=AqNr", "https://a6api.vip/register"],
  ["aicoding.inc/i/CCSWITCH", "https://aicoding.inc"],
  ["aicoding.sh/i/CCSWITCH", "https://aicoding.inc"],
  ["aigocode.app/invite/CC-SWITCH", "https://aigocode.net"],
  ["aigocode.com/invite/CC-SWITCH", "https://aigocode.net"],
  ["aigocode.net/invite/CC-SWITCH", "https://aigocode.net"],
  ["anyrouter.top/register?aff=PCel", "https://anyrouter.top/register"],
  [
    "api.fenno.ai/register?aff=P9MR3D3PLCNL&redirect=%2Fpurchase%3Ftab%3Dsubscription%26group%3D16",
    "https://api.fenno.ai/register",
  ],
  ["apikey.fan/register?aff=CCSwitch", "https://apikey.fan/register"],
  ["apikey.fun/register?aff=CCSwitch", "https://apikey.fun/register"],
  ["apinebula.ai/VjM74M", "https://apinebula.ai"],
  ["apinebula.com/02rw5X", "https://apinebula.ai"],
  ["apinebula.com/VjM74M", "https://apinebula.ai"],
  ["apione.ai/zh?source=ccswitch", "https://apione.ai/zh"],
  [
    "app.everyapi.ai/signin?aff=FqlMa2eVVY&utm_medium=invite&utm_source=ccswitch",
    "https://app.everyapi.ai/signin",
  ],
  ["buytoken.work/sign-up?aff=cc-switch", "https://buytoken.work/sign-up"],
  ["claudecn.ai/register?aff=HEL9", "https://claudecn.ai/register"],
  ["claudecn.top/register?aff=ccswitch", "https://claudecn.top/register"],
  [
    "cloud.siliconflow.cn/i/YflgU2Ve",
    "https://cloud.siliconflow.cn/account/ak",
  ],
  [
    "cloud.siliconflow.cn/i/drGuwc9k",
    "https://cloud.siliconflow.cn/account/ak",
  ],
  ["code.pipellm.ai/login?ref=uvw650za", "https://code.pipellm.ai/login"],
  ["code0.ai/?source=ccswitch", "https://code0.ai"],
  ["code0.ai/agent/register/B2XHxGjGmRvqgznY", "https://code0.ai"],
  ["console.apito.ai/agent/register/pQBql2buaqiX3dDS", "https://www.apito.ai"],
  [
    "console.claudeapi.com/register?aff=pCLD",
    "https://console.claudeapi.com/register",
  ],
  [
    "console.streamlake.ai/console/api-key?channel=ccswitch",
    "https://console.streamlake.ai/console/api-key",
  ],
  [
    "console.streamlake.com/console/wanqing/api-key?channel=ccswitch",
    "https://console.streamlake.com/console/wanqing/api-key",
  ],
  [
    "console.volcengine.com/ark/region:ark+cn-beijing/apiKey?apikey=%7B%7D&utm_campaign=hw&utm_content=ccswitch&utm_medium=devrel_tool_web&utm_source=OWO&utm_term=ccswitch",
    "https://console.volcengine.com/ark/region:ark+cn-beijing/apiKey?apikey=%7B%7D",
  ],
  ["cubence.com/signup?code=CCSWITCH&source=ccs", "https://cubence.com/signup"],
  ["ddshub.short.gy/ccswitch", "https://www.ddshub.cc"],
  ["dit.ai/?utm_source=ccswitch", "https://dit.ai"],
  ["gpt.ge/signup?aff=URNP", "https://gpt.ge/signup"],
  ["grooroute.pro/sign-up?aff=qqm9", "https://grooroute.pro/sign-up"],
  ["grooroute.xyz/sign-up?aff=qqm9", "https://grooroute.xyz/sign-up"],
  ["hao.ai/invite/DTBZS3OR", "https://hao.ai"],
  [
    "home.qwencloud.com/?utm_content=g_20000002974",
    "https://home.qwencloud.com",
  ],
  [
    "home.qwencloud.com/api-keys?utm_content=g_20000002975",
    "https://home.qwencloud.com/api-keys",
  ],
  [
    "home.qwencloud.com/api-keys?utm_content=g_20000002981",
    "https://home.qwencloud.com/api-keys",
  ],
  ["lemondata.cc/r/FFX1ZDUP", "https://lemondata.cc"],
  [
    "modelflare.dev/sign-up?utm_medium=referral&utm_source=ccswitch",
    "https://modelflare.dev/sign-up",
  ],
  ["nekocode.ai/?aff=CCSWITCH", "https://nekocode.ai"],
  ["opencode.ai/go?ref=2YTRG2NGTX", "https://opencode.ai/go"],
  ["pateway.ai/?aff=WB6M6F67&ch=etzpm8#/", "https://pateway.ai/#/"],
  ["platform.kimi.ai/?aff=cc-switch", "https://platform.kimi.ai"],
  [
    "platform.kimi.ai/?aff=cc-switch&track_id=track-674ed6e2af924a5682a87421f7cf753a",
    "https://platform.kimi.ai",
  ],
  [
    "platform.kimi.ai/console/api-keys?aff=cc-switch",
    "https://platform.kimi.ai/console/api-keys",
  ],
  ["platform.kimi.com/?aff=cc-switch", "https://platform.kimi.com"],
  [
    "platform.kimi.com/?aff=cc-switch&track_id=track-7cf2b91dcde043eda6ef9a95951a042c",
    "https://platform.kimi.com",
  ],
  [
    "platform.kimi.com/console/api-keys?aff=cc-switch",
    "https://platform.kimi.com/console/api-keys",
  ],
  [
    "platform.moonshot.cn/console/api-keys?aff=cc-switch",
    "https://platform.moonshot.cn/console/api-keys",
  ],
  [
    "platform.moonshot.cn/console?aff=cc-switch",
    "https://platform.moonshot.cn/console",
  ],
  [
    "platform.qianwenai.com/?utm_content=g_20000002971",
    "https://platform.qianwenai.com",
  ],
  [
    "platform.qianwenai.com/home/api-keys?utm_content=g_20000002972",
    "https://platform.qianwenai.com/home/api-keys",
  ],
  [
    "platform.qianwenai.com/home/api-keys?utm_content=g_20000002978",
    "https://platform.qianwenai.com/home/api-keys",
  ],
  [
    "platform.qianwenai.com/pricing/token-plan?utm_content=g_20000002977",
    "https://platform.qianwenai.com/pricing/token-plan",
  ],
  ["ppio.com/activity/ccswitch", "https://ppio.com/settings/key-management"],
  ["runapi.co/register?aff=iOKB", "https://runapi.co/register"],
  ["runapi.host/register?aff=iOKB", "https://runapi.host/register"],
  ["s.qiniu.com/nMvAvy", "https://www.qiniu.com"],
  ["soleapi.com/r/ccswitch", "https://soleapi.com"],
  ["sssaicodeapi.com/register?ref=DCP0SM", "https://sssaicodeapi.com/register"],
  ["subrouter.ai/register?aff=l3ri", "https://subrouter.ai/console/token"],
  [
    "sudocode.chat/register?utm_medium=partner&utm_source=ccswitch",
    "https://sudocode.chat/register",
  ],
  [
    "sudocode.chat/sign-up?aff=CC-SWITCH&utm_campaign=ccswitch&utm_medium=sponsor&utm_source=cc-switch",
    "https://sudocode.chat/sign-up",
  ],
  [
    "teamorouter.cn/?utm_campaign=ai_directory&utm_medium=referral&utm_source=cc_switch",
    "https://teamorouter.cn",
  ],
  [
    "teamorouter.com/?utm_campaign=ai_directory&utm_medium=referral&utm_source=cc_switch",
    "https://teamorouter.com",
  ],
  ["unity2.ai/register?source=ccs", "https://unity2.ai/register"],
  [
    "www.aicodemirror.ai/register?invitecode=9915W3",
    "https://www.aicodemirror.ai/register",
  ],
  [
    "www.aicodemirror.com/register?invitecode=9915W3",
    "https://www.aicodemirror.com/register",
  ],
  ["www.aicoding.sh/i/CCSWITCH", "https://aicoding.inc"],
  [
    "www.bigmodel.cn/claude-code?ic=RRVJPB5SII",
    "https://www.bigmodel.cn/claude-code",
  ],
  [
    "www.byteplus.com/en/product/modelark?utm_campaign=hw&utm_content=ccswitch&utm_medium=devrel_tool_web&utm_source=OWO&utm_term=ccswitch",
    "https://www.byteplus.com/en/product/modelark",
  ],
  ["www.ccsub.net/register?ref=Y6Z8DXEA", "https://www.ccsub.net/register"],
  [
    "www.compshare.cn/coding-plan?ytag=GPU_YY_YX_git_cc-switch",
    "https://www.compshare.cn/coding-plan",
  ],
  [
    "www.crazyrouter.com/register?aff=OZcm&ref=cc-switch",
    "https://www.crazyrouter.com/register",
  ],
  [
    "www.fastaitoken.com/register?promo=CC-SWITCH&utm=ccs",
    "https://www.fastaitoken.com/register",
  ],
  ["www.kimi.ai/code?aff=cc-switch", "https://www.kimi.ai/code"],
  ["www.kimi.com/code/?aff=cc-switch", "https://www.kimi.com/code/"],
  ["www.kimi.com/code/docs/?aff=cc-switch", "https://www.kimi.com/code/docs/"],
  ["www.micuapi.ai/register?aff=aOYQ", "https://www.micuapi.ai/register"],
  [
    "www.openclaudecode.cn/register?aff=aOYQ",
    "https://www.openclaudecode.cn/register",
  ],
  ["www.openmodel.ai/?ref=cc-switch", "https://www.openmodel.ai"],
  ["www.openmodel.ai/campaigns/client-benefits", "https://www.openmodel.ai"],
  [
    "www.packyapi.ai/register?aff=cc-switch",
    "https://www.packyapi.ai/register",
  ],
  [
    "www.packyapi.com/register?aff=cc-switch",
    "https://www.packyapi.com/register",
  ],
  [
    "www.qwencloud.com/pricing/token-plan?utm_content=g_20000002980",
    "https://www.qwencloud.com/pricing/token-plan",
  ],
  ["www.right.codes/register?aff=0bdf9bfa", "https://www.right.codes/register"],
  ["www.right.codes/register?aff=CCSWITCH", "https://www.right.codes/register"],
  ["www.rightapi.ai/register?aff=CCSWITCH", "https://www.rightapi.ai/register"],
  ["www.shengsuanyun.com/?from=CH_4HHXMRYF", "https://www.shengsuanyun.com"],
  [
    "www.sssaicode.com/register?ref=DCP0SM",
    "https://www.sssaicode.com/register",
  ],
  [
    "www.string.ink/register?ref=661AE533A60AF110",
    "https://www.string.ink/register",
  ],
  [
    "www.volcengine.com/activity/agentplan?ac=MMAP8JTTCAQ2&rc=6J6FV5N2&utm_campaign=hw&utm_content=hw&utm_medium=devrel-1&utm_source=OWO&utm_term=ccswitch",
    "https://console.volcengine.com/ark/region:ark+cn-beijing/apiKey",
  ],
  [
    "www.volcengine.com/activity/agentplan?utm_campaign=hw&utm_content=ccswitch&utm_medium=devrel_tool_web&utm_source=OWO&utm_term=ccswitch",
    "https://console.volcengine.com/ark/region:ark+cn-beijing/apiKey",
  ],
  [
    "www.volcengine.com/activity/codingplan?ac=MMAP8JTTCAQ2&rc=6J6FV5N2&utm_campaign=hw&utm_content=ccswitch&utm_medium=devrel_tool_web&utm_source=OWO&utm_term=ccswitch",
    "https://console.volcengine.com/ark/region:ark+cn-beijing/apiKey",
  ],
  ["xycai.us/register?aff=Uhu9", "https://xycai.us/register"],
  ["z.ai/subscribe?ic=8JVLJQFSKB", "https://z.ai/subscribe"],
  ["zetaapi.ai/go/ccs", "https://zetaapi.ai"],
  ["zetaapi.ai/go/u117", "https://zetaapi.ai"],
]);

export function neutralProviderLink(value: string): string {
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    return value;
  }
  if (
    !["http:", "https:"].includes(url.protocol) ||
    url.username ||
    url.password
  )
    return value;
  url.searchParams.sort();
  const key = url.host + url.pathname + url.search + url.hash;
  return legacyWebsites.get(key) ?? value;
}
