// The native read-only listing is paginated by Codex app-server.
const nativeFeatureStageOrder = ["stable", "beta", "underDevelopment", "deprecated", "removed"];
function nativeFeatureNormalizeFeature(raw) {
  if (!raw || typeof raw.name !== "string" || !/^[a-z][a-z0-9_]{0,127}$/.test(raw.name)) return null;
  const stage=nativeFeatureStageOrder.includes(raw.stage)?raw.stage:"underDevelopment";
  return {name:raw.name, title:String(raw.displayName || raw.title || raw.name).slice(0,180),stage,
    description:String(raw.description || raw.announcement || "").slice(0,500),
    enabled:raw.enabled===true,defaultEnabled:raw.defaultEnabled===true};
}
  function nativeFeatureCompare(left, right) {
    const stage = nativeFeatureStageOrder.indexOf(left.stage) - nativeFeatureStageOrder.indexOf(right.stage);
    if (stage) return stage;
    return left.title.localeCompare(right.title) || left.name.localeCompare(right.name);
  }

  /** 拉全量 feature（分页），按 stage / 名称排序。同一个客户端可以重复调用。 */
  async function nativeFeatureFetch(client) {
    if (!client || typeof client.sendRequest !== "function") {
      throw new Error("还没有连上 Codex 的 app-server");
    }
    const features = new Map();
    let cursor = null;
    for (let page = 0; page < 20; page += 1) {
      const result = await client.sendRequest("experimentalFeature/list", { cursor, limit: 100 });
      const data = Array.isArray(result?.data) ? result.data : Array.isArray(result) ? result : [];
      for (const raw of data) {
        const feature = nativeFeatureNormalizeFeature(raw);
        if (feature && !features.has(feature.name)) features.set(feature.name, feature);
      }
      const next = typeof result?.nextCursor === "string" && result.nextCursor ? result.nextCursor : null;
      if (!next || next === cursor) break;
      cursor = next;
    }
    return [...features.values()].sort(nativeFeatureCompare);
  }
