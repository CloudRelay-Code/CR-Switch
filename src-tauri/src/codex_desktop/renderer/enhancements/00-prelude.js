
  const threadIdBadgeClass = "codex-thread-id-badge";

  const conversationViewMinWidth = 320;

  // 模型容量错误自动重试的次数上下限。放在 prelude 是因为默认设置
  // （10-style.js 的 defaultCrsSettings）和运行逻辑（81-capacity-auto-retry.js）
  // 都要用，而后者的 const 在 IIFE 里初始化得更晚。
  const capacityAutoRetryDefaultMaxAttempts = 15;

  const capacityAutoRetryMaxAttemptsCeiling = 200;

  // 默认 0 秒 = 上一轮失败后立刻重试（与手动点击的手感一致），
  // 运行逻辑里另有 1 秒地板值防热循环。
  const capacityAutoRetryDefaultIntervalSeconds = 0;

  const capacityAutoRetryIntervalCeilingSeconds = 600;

  const codexThreadScrollVersion = "1";

  const codexThreadIdBadgeVersion = "1";

  const codexThreadScrollKey = "codexThreadScroll";

  const codexThreadScrollMaxEntries = 120;

  const codexThreadScrollAnchorBlocks = "p, pre, li, h1, h2, h3, h4, h5, h6, table, blockquote";

  const codexThreadScrollSaveThrottleMs = 120;

  const codexThreadScrollRestoreWindowMs = 3200;

  const codexThreadScrollRestoreDelaysMs = [0, 80, 220, 500, 1000, 1800, 2800];

  const codexThreadScrollUserIntentWindowMs = 1200;

  const codexThreadScrollProgrammaticGuardVersion = "dispatcher:3";

  const codexThreadScrollRouteHooksVersion = "dispatcher:3";

  const codexThreadScrollListenerVersion = "6";

  const codexThreadScrollUserIntentVersion = "dispatcher:2";
