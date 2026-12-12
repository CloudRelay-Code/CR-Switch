import { redactFrontendLogText } from "@/lib/frontendLogger";

export interface SupportSummary {
  enabled: boolean;
  unread_tickets: number;
}

// A prefill can also come from another console section. Drop credential lines
// entirely, including quoted fields, headers and query strings.
const sensitiveLine =
  /(?:authorization|(?:set-)?cookie|(?:api[-_ ]?)?key|(?:access|refresh|session|id|auth)?[-_ ]?token|credential|sid|session(?:[-_ ]?(?:id|key))?|conversation[-_ ]?id|password|secret|密钥|会话(?:编号|ID)?)\s*["']?\s*[:=：]|\b(?:bearer|basic|session[-_ ]?id|api[-_]?key)\s+\S+|(?:^|[^a-z0-9])(?:sk[-_]|sess[-_]|session[-_]|AIza)[\w.-]+/i;
const conversation =
  /\b(?:messages|conversation|transcript|session|prompt|request_body|input|instructions|role)\s*["']?\s*[:=]|^(?:user|assistant|system|用户|助手|对话|会话内容|会话记录|聊天记录)\s*[:：]|-----BEGIN .*PRIVATE KEY-----/i;

export function supportText(raw: string): string {
  const output: string[] = [];
  for (const line of raw.replace(/\r\n?/g, "\n").split("\n")) {
    const text = line.trim();
    // A pasted conversation or a multi-line payload may continue for many lines.
    if (conversation.test(text) || /^(?:\{|\[)\s*$/.test(text)) {
      output.push("[REDACTED]");
      break;
    }
    output.push(
      sensitiveLine.test(text) ? "[REDACTED]" : redactFrontendLogText(line),
    );
  }
  return output.join("\n").trim();
}
