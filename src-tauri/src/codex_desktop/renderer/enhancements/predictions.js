  const maxSuggestionLength=360;
  const responseSchema = JSON.stringify({
    type: "object",
    properties: { suggestion: { type: ["string", "null"] } },
    required: ["suggestion"],
    additionalProperties: false,
  });

  // 自行编写的提示词：只要求模型给出用户下一句可能输入的话，不调用工具、不回答问题。
  const prompt = [
    "Predict the next message the user is most likely to type into the composer of this conversation.",
    "Base it on the whole conversation, especially the assistant's latest reply.",
    "Write it in the user's own voice and in the same language the user has been using.",
    "Keep it to one short, concrete sentence the user could send as-is.",
    "Do not answer, explain, greet, or speak as the assistant; do not repeat the assistant's text; do not call tools.",
    "If there is no confident prediction, use null.",
    "",
    `Return only JSON matching this schema: ${responseSchema}`,
  ].join("\n");

  function parseSuggestion(text) {
    if (typeof text !== "string") return { ok: false };
    let body = text.trim();
    const fenced = /^```(?:json)?\s*([\s\S]*?)\s*```$/i.exec(body);
    if (fenced) body = fenced[1];
    let value;
    try {
      value = JSON.parse(body);
    } catch {
      const start = body.indexOf("{");
      const end = body.lastIndexOf("}");
      if (start < 0 || end <= start) return { ok: false };
      try { value = JSON.parse(body.slice(start, end + 1)); } catch { return { ok: false }; }
    }
    if (!value || typeof value !== "object" || !("suggestion" in value)) return { ok: false };
    if (value.suggestion == null) return { ok: true, suggestion: null };
    if (typeof value.suggestion !== "string") return { ok: false };
    const suggestion = value.suggestion.trim();
    if (!suggestion) return { ok: true, suggestion: null };
    return { ok: true, suggestion: suggestion.length > maxSuggestionLength ? suggestion.slice(0, maxSuggestionLength).trimEnd() : suggestion };
  }
