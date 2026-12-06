  // 只保存结构化缓存，不读取虚拟列表里的 DOM 文本。数据跨热重注入保留，DOM 每次现取。
  const sideChatSaveState = window.__crsSideChatSaveState
    || (window.__crsSideChatSaveState = { entries: new Map(), manager: null, resolving: null, scanning: false });
  const sideChatSaveSelector = '[data-crs-ext="side-chat-save"]';

  document.querySelectorAll(sideChatSaveSelector).forEach(button => button.remove());

  function sideChatTurns(conversation) {
    const history = conversation.turnHistory;
    if (history?.kind === "canonical" && history.history.isComplete !== true) {
      throw Error("旁支历史尚未完整加载，暂不能保存");
    }
    if (conversation.turnsPagination?.hasLoadedOldest === false) {
      throw Error("旁支历史尚未完整加载，暂不能保存");
    }
    const canonical = history?.kind === "canonical" ? history.history : null;
    const cached = canonical
      ? canonical.islands.flatMap(island => island.entries.map(entry => canonical.entitiesByKey[entry.value]).filter(Boolean))
      : [];
    return [...new Map([...cached, ...(conversation.turns || [])]
      .filter(turn => turn.turnId).map(turn => [turn.turnId, turn])).values()];
  }

  function sideChatSaveReady(conversation) {
    if (conversation?.ephemeral !== true || conversation.sideConversation !== true || conversation.hostId !== "local") {
      throw Error("目前只支持保存本地临时旁支");
    }
    const turns = sideChatTurns(conversation);
    if (!turns.length) throw Error("旁支还没有可保存的对话");
    if (conversation.requests?.length || turns.some(turn => turn.status === "inProgress"
      || turn.items.some(item => item.status === "inProgress"))) {
      throw Error("请等待旁支本轮回复和工具执行结束后再保存");
    }
    return turns.map(({ turnId, status, error, items }) => ({ turnId, status, error, items }));
  }

  async function sideChatManager() {
    const cached = sideChatSaveState.manager?.deref();
    if (cached && cached.requestClient?.disposed !== true) return cached;
    if (sideChatSaveState.resolving) return sideChatSaveState.resolving;
    sideChatSaveState.resolving = (async () => {
      const module = await loadNativeModule("app-shared-");
      const exports = module ? Object.values(module) : await nativeModernExports();
      const direct=exports.find(value=>typeof value?.getConversation==="function" && typeof value?.sendRequest==="function" && typeof value?.getHostId==="function" && value.getHostId()==="local");
      if(direct){sideChatSaveState.manager=new WeakRef(direct);return direct;}
      const registries = exports.filter(value =>
        typeof value === "function" && typeof value.prototype?.getForHostId === "function");
      const stack = [nativeRoot()], seen = new Set();
      while (stack.length && seen.size < 50000) {
        const fiber = stack.pop();
        if (!fiber || seen.has(fiber)) continue;
        seen.add(fiber);
        if (fiber.sibling) stack.push(fiber.sibling);
        if (fiber.tag === 22 && fiber.memoizedState !== null) continue;
        if (fiber.child) stack.push(fiber.child);
        for (let hook = fiber.memoizedState, count = 0; hook && count++ < 2000; hook = hook.next) {
          const scope = Array.isArray(hook.memoizedState) ? hook.memoizedState[0] : hook.memoizedState?.current;
          if (typeof scope?.get !== "function" || !scope.scope) continue;
          for (const Registry of registries) {
            try {
              const manager = new Registry(scope).getForHostId("local");
              if (typeof manager?.getConversation === "function" && typeof manager.sendRequest === "function" && manager.getHostId() === "local") {
                sideChatSaveState.manager = new WeakRef(manager);
                return manager;
              }
            } catch {}
          }
        }
      }
      throw Error("当前 Codex 版本的旁支接口尚未就绪");
    })().finally(() => { sideChatSaveState.resolving = null; });
    return sideChatSaveState.resolving;
  }

  function verifySavedSideChat(thread, expectedId, turns) {
    if (thread?.id !== expectedId || thread.ephemeral !== false || !thread.path) {
      throw Error("新会话恢复校验失败，原旁支已保留");
    }
    for (const turn of turns) {
      const actual = thread.turns?.find(value => value.id === turn.turnId);
      if (!actual || actual.status !== turn.status
        || turn.items.some(item => !actual.items.some(value => value.id === item.id))) {
        throw Error("新会话历史不完整，原旁支已保留");
      }
    }
  }

  async function openSavedSideChat(id) {
    const module = await loadNativeModule("app-shared-");
    const dispatcher = dispatcherFromModule(module);
    if (typeof dispatcher?.dispatchHostMessage !== "function") return false;
    await dispatcher.dispatchHostMessage({ type: "navigate-to-route", path: `/local/${id}` });
    return true;
  }

  async function assignSavedSideChat(manager, id, assignment) {
    if (assignment == null) return;
    // 原生 fork 同时登记项目归属；cwd 和显示名称都不能替代项目 ID。
    if (typeof manager.runtimeSettings?.saveThreadProjectAssignment === "function") {
      await manager.runtimeSettings.saveThreadProjectAssignment({ threadId: id, assignment });
    } else if (typeof manager.threadWorkspaceStorage?.setProjectAssignment === "function") {
      await manager.threadWorkspaceStorage.setProjectAssignment(id, assignment);
    } else {
      throw Error("当前 Codex 版本无法登记项目归属，原旁支已保留");
    }
    const actual = await manager.getThreadProjectAssignment(id);
    if (actual?.projectKind !== assignment.projectKind || actual?.projectId !== assignment.projectId) {
      throw Error("新会话的项目归属校验失败，原旁支已保留");
    }
  }

  function sideChatTabs() {
    // 标签头、外层 controller 和内容区都可能有 data-tab-id，只认标签头直属的原生关闭按钮。
    return [...document.querySelectorAll('[data-tab-id^="sidechat:"]')]
      .filter(tab => tab.querySelector(':scope > [data-app-shell-tab-close-button]'));
  }

  function sideChatForkTitle(source, conversations) {
    const title = source?.title?.trim();
    if (!title) return null;
    // 与原生分叉一致：同一分叉链递增编号，标题连同后缀最多 60 字符。
    const threads = new Map([...conversations, source].map(thread => [thread.id, thread]));
    const parse = value => {
      const match = value?.trim().match(/^(.*) \((\d+)\)$/u);
      return match && Number(match[2]) >= 2 ? { base: match[1], number: Number(match[2]) } : null;
    };
    const numbered = (base, number) => {
      const suffix = ` (${number})`, limit = 60 - suffix.length;
      return `${base.length > limit ? `${base.slice(0, limit - 1).trimEnd()}…` : base}${suffix}`;
    };
    const ordinal = (value, base) => {
      const clean = value?.trim() || "", parsed = parse(clean);
      return clean === base ? 1 : parsed && numbered(base, parsed.number) === clean ? parsed.number : null;
    };
    const lineage = id => {
      const result = [], seen = new Set();
      for (let thread = threads.get(id); thread && !seen.has(thread.id); thread = threads.get(thread.forkedFromId)) {
        seen.add(thread.id); result.push(thread);
      }
      return result;
    };
    let base = title, root = source.id;
    const parsed = parse(title);
    if (parsed && source.forkedFromId) {
      const parents = lineage(source.forkedFromId);
      if (!parents.length) base = parsed.base;
      findRoot: for (const parent of parents) {
        for (const candidate of [parent.title?.trim() || "", parse(parent.title)?.base || ""]) {
          if (!candidate || numbered(candidate, parsed.number) !== title) continue;
          base = candidate; root = parent.id;
          for (const ancestor of lineage(parent.forkedFromId)) {
            if (ordinal(ancestor.title, base) == null) break;
            root = ancestor.id;
          }
          break findRoot;
        }
      }
    }
    let highest = 1;
    for (const thread of threads.values()) {
      if (lineage(thread.id).some(ancestor => ancestor.id === root)) {
        highest = Math.max(highest, ordinal(thread.title, base) || 0);
      }
    }
    return numbered(base, highest + 1);
  }
