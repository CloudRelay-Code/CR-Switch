
  const crsModelPickerPreviousView = window.__crsModelPickerGroupsRuntime?.viewState?.();

  /** 折叠分组 id 列表，跨重启/重注入持久化（issue #3073）。 */
  const crsModelPickerCollapsedListStoreKey = "crs.modelPicker.collapsedList.v1";


  const crsModelPickerGroupsState = {
    disposed: false,
    /** 已打补丁的列表根节点（WeakSet，不缓存 DOM 生命周期）。 */
    patchedLists: new WeakSet(),
    /** 上一次打补丁时列表的指纹，用来跳过多余重建。 */
    signature: "",
    /** 轮询用的菜单节点；菜单关闭后置空。 */
    activeList: null,
    timer: 0,
    rescanTimer: 0,
    observer: null,
    /** 当前选中的左侧导航项：空串自动落到当前模型所在供应商，`"__favorites__"` 表示收藏，其余为分组 id。 */
    activeGroupId: "",
    /** 聚合选择器里的实时搜索词（只在本次打开菜单期间有效）。 */
    searchQuery: "",
    /** 悬停预览推理档位时的模型 slug（空串时展示当前选中模型）。 */
    previewModelSlug: "",
    /** 推理档位面板上次渲染指纹，没变就不重建。 */
    reasoningSignature: "",
    /** 用户在右侧推理面板点击后的即时覆盖值（关闭菜单清空）。 */
    selectedEffortOverride: "",
    viewMode: crsModelPickerPreviousView?.mode === "list" ? "list" : "icons",
    viewLoaded: false,
    collapsed: new Set(crsModelPickerPreviousView?.collapsed || []),
    /** 会话内累积的"归一化模型名 -> 供应商"。目录快照会被整体替换，这里做加法不丢已知归属。 */
    providerNames: new Map(),
    /** 默认成员的分组 id（聚合的"默认供应商"），用于打「默认」标志。 */
    defaultGroupId: "",
    /** 上次从目录算出的默认供应商名：快照暂缺元数据时沿用（#2860）。 */
    defaultProviderName: "",
    /** 目录快照的单飞标记与冷却时间。 */
    catalogPending: false,
    catalogRetryAt: 0,
    /** 目录还没有价格字段时重拉目录的冷却时间。 */
    priceRetryAt: 0,
    /** 最近使用区块上次渲染的指纹，没变就不重建。 */
    recentsSignature: "",
    /** 归属表在本会话里新写过，退出补丁流程时落盘。 */
    providerDirty: false,
    stored: false,
  };


  /**
   * 恢复持久化的折叠分组 id（issue #3073）。
   *
   * 折叠状态过去只留在页面内存里（重注入交接的 viewState），Codex 重启后丢光，
   * 选择器就退回全部展开。这里与供应商归属缓存分开存一份 id 列表；分页注入后
   * 第一次打补丁时合并进来。不按当前分组裁剪：重启后目录可能晚于菜单出现，
   * 先裁剪会把「仍存在的组」也清掉。
   */
  function crsModelPickerLoadCollapsed() {
    const state = crsModelPickerGroupsState;
    if (state.collapsedLoaded) return;
    state.collapsedLoaded = true;
    try {
      const raw = window.localStorage?.getItem(crsModelPickerCollapsedListStoreKey);
      const parsed = raw ? JSON.parse(raw) : null;
      if (Array.isArray(parsed)) {
        for (const id of parsed) {
          if (typeof id === "string" && id) state.collapsed.add(id);
        }
      }
    } catch {}
  }


  function crsModelPickerPersistCollapsed() {
    try {
      window.localStorage?.setItem(
        crsModelPickerCollapsedListStoreKey,
        JSON.stringify([...crsModelPickerGroupsState.collapsed]),
      );
    } catch {}
  }
