import { ArrowRightToLine, Cloud, Laptop } from "lucide-react";
import { ProviderIcon } from "@/components/ProviderIcon";
import { iconList } from "@/icons/extracted";
import { isCustomIcon } from "@/utils/customIcon";
import crsLogo from "@/assets/icons/cloudrelay-logo.png";
import type { Line } from "./routes";

const builtins = new Set(iconList);
const aliases = new Map([
  ["anthropic", "claude"],
  ["gpt", "openai"],
  ["chatgpt", "openai"],
  ["codex", "openai"],
  ["通义千问", "qwen"],
  ["千问", "qwen"],
  ["智谱", "zhipu"],
  ["glm", "zhipu"],
  ["豆包", "doubao"],
  ["google", "gemini"],
  ["moonshot", "kimi"],
  ["xai", "grok"],
]);
const brands =
  /deepseek|ollama|moonshot|kimi|claude|anthropic|gemini|openai|gpt|codex|grok|qwen|千问|zhipu|智谱|glm|豆包|minimax/i;

function builtin(name?: string | null, infer = true) {
  if (!name) return;
  const token = name.trim().toLowerCase();
  const icon = infer ? (aliases.get(token) ?? token) : token;
  if (builtins.has(icon)) return icon;
}

export function lineIcon(line: Line) {
  if (isCustomIcon(line.icon)) return line.icon;
  const configured = builtin(line.icon, false) ?? builtin(line.icon);
  if (configured) return configured;
  const platform = builtin(line.key?.platform);
  if (platform) return platform;
  // Recognize exact catalog names before interpreting model families.
  for (const source of [line.title, line.key?.nativeModel]) {
    if (!source) continue;
    const match = builtin(source) ?? builtin(source.match(brands)?.[0]);
    if (match) return match;
  }
}

export function RouteIcon({
  line,
  setup = false,
  size = 19,
}: {
  line?: Line;
  setup?: boolean;
  size?: number;
}) {
  const icon = line && lineIcon(line);
  const Fallback = line?.key ? Cloud : Laptop;
  return (
    <span className="conn-route-icon" aria-hidden="true">
      {setup ? (
        <img width={size} height={size} src={crsLogo} alt="" />
      ) : !line ? (
        <ArrowRightToLine size={size} strokeWidth={1.9} />
      ) : icon ? (
        <ProviderIcon
          icon={icon}
          name={line.title}
          size={size}
          color={line.iconColor}
          fallbackClassName="!bg-transparent"
        />
      ) : (
        <Fallback size={size} strokeWidth={1.8} />
      )}
    </span>
  );
}
