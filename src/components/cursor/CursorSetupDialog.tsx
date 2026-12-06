import { CursorHelpError } from "./CursorHelp";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Copy, ExternalLink } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  copyCursorCloudRelayKey,
  cursorApi,
  cursorConnectionMode,
  cursorUpstreamProtocol,
} from "@/lib/api/cursor";
import { settingsApi } from "@/lib/api/settings";
import { copyText } from "@/lib/clipboard";
import type { Provider } from "@/types";

const PROVIDER_LABEL = {
  "openai-compatible": "OpenAI",
  openai: "OpenAI",
  anthropic: "Anthropic",
  gemini: "Google Gemini",
} as const;

const DOCS = [
  {
    label: "cursor.setup.releaseNotes",
    url: "https://cursor.com/docs/release-notes/agents-window",
  },
  {
    label: "cursor.setup.byokDocs",
    url: "https://docs.grok.com/build/agents-window/help/models-and-usage/api-keys",
  },
];

type CopyField = "url" | "model" | "key";
const COPY_LABEL = {
  url: "cursor.setup.copyUrl",
  model: "cursor.setup.copyModel",
  key: "cursor.setup.copyKey",
} as const;

export function CursorSetupDialog({
  provider,
  onClose,
}: {
  provider: Provider;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const config = provider.settingsConfig;
  const mode = cursorConnectionMode(config.connectionMode);
  const custom = mode === "openai-compatible";
  const gateway =
    custom && cursorUpstreamProtocol(config.upstreamProtocol) === "responses";
  const baseUrl =
    typeof config.baseUrl === "string" ? config.baseUrl.trim() : "";
  const model = typeof config.model === "string" ? config.model.trim() : "";
  const managed = provider.meta?.cloudrelay;
  const hasKey = managed ? !managed.detached : Boolean(config.credentialRef);
  const [pending, setPending] = useState<CopyField | null>(null);
  const [copied, setCopied] = useState<CopyField | null>(null);
  const [error, setError] = useState("");
  const session = useRef<AbortController | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    session.current = controller;
    setPending(null);
    setCopied(null);
    setError("");
    return () => controller.abort();
  }, [
    provider.id,
    mode,
    gateway,
    baseUrl,
    model,
    config.credentialRef,
    managed?.detached,
  ]);

  const copy = async (field: CopyField) => {
    const signal = session.current?.signal;
    if (!signal || signal.aborted || pending) return;
    setCopied(null);
    setPending(field);
    setError("");
    try {
      if (field === "key") {
        if (managed) {
          if (!(await copyCursorCloudRelayKey(provider.id, signal))) {
            if (!signal.aborted)
              setError(t("cursor.setup.managedKeyUnavailable"));
            return;
          }
        } else {
          await cursorApi.copyProviderKey(provider.id);
        }
      } else {
        await copyText(field === "url" ? baseUrl : model);
      }
      if (!signal.aborted) setCopied(field);
    } catch {
      if (!signal.aborted) setError(t("cursor.setup.copyFailed"));
    } finally {
      if (!signal.aborted) setPending(null);
    }
  };

  const copyRow = (
    field: CopyField,
    label: string,
    value: string,
    enabled: boolean,
  ) => (
    <div className="flex items-center justify-between gap-3 px-3 py-2">
      <div className="min-w-0">
        <dt className="text-caption font-medium text-fg-2">{label}</dt>
        <dd className="break-all text-body text-fg-1">{value}</dd>
      </div>
      <Button
        type="button"
        size="compact"
        variant="neutral"
        className="shrink-0"
        aria-label={t(COPY_LABEL[field])}
        aria-busy={pending === field}
        disabled={!enabled || pending !== null}
        onClick={() => void copy(field)}
      >
        {copied === field ? (
          <Check className="size-3.5" />
        ) : (
          <Copy className="size-3.5" />
        )}
        <span aria-live="polite">
          {t(copied === field ? "cursor.setup.copied" : "common.copy")}
        </span>
      </Button>
    </div>
  );

  const keyDescription = managed
    ? t(
        hasKey
          ? "cloudrelay.managedKeyPlaceholder"
          : "cursor.setup.managedKeyUnavailable",
      )
    : t(hasKey ? "cursor.setup.storedKey" : "cursor.setup.keyMissing");

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent className="max-w-xl">
        <DialogHeader>
          <DialogTitle>{t("cursor.setup.title")}</DialogTitle>
          <DialogDescription>{provider.name}</DialogDescription>
        </DialogHeader>
        <div className="min-h-0 space-y-4 overflow-y-auto px-6 py-2 text-body">
          <ol className="ms-5 list-decimal space-y-2">
            {gateway && <li>{t("cursor.setup.responsesGateway")}</li>}
            <li>{t("cursor.setup.openModels")}</li>
            {gateway ? (
              <li>{t("cursor.setup.gatewayFields")}</li>
            ) : (
              <>
                <li>
                  {custom
                    ? t("cursor.setup.overrideUrl")
                    : t("cursor.setup.nativeField", {
                        provider: PROVIDER_LABEL[mode],
                      })}
                </li>
                {mode === "openai" && (
                  <li>{t("cursor.setup.resetOverride")}</li>
                )}
                <li>{t("cursor.setup.saveKey")}</li>
              </>
            )}
            <li>{t("cursor.setup.selectModel", { model })}</li>
          </ol>
          <dl className="divide-y divide-border rounded-panel border border-border">
            {custom &&
              !gateway &&
              copyRow("url", t("cursor.baseUrl"), baseUrl, Boolean(baseUrl))}
            {!gateway && copyRow("key", "API Key", keyDescription, hasKey)}
            {copyRow("model", t("cursor.model"), model, Boolean(model))}
          </dl>
          {error && (
            <CursorHelpError
              topic="setup"
              className="text-body text-danger-text"
            >
              {error}
            </CursorHelpError>
          )}
          <div className="space-y-1 rounded-panel bg-subtle px-3 py-2 text-caption text-fg-2">
            <p>{t("cursor.setup.reachability")}</p>
            <p>
              {t(
                gateway
                  ? "cursor.setup.gatewayObservation"
                  : "cursor.directObservation",
              )}
            </p>
          </div>
          <details className="text-caption text-fg-2">
            <summary className="cursor-pointer font-medium">
              {t("cursor.setup.sources")}
            </summary>
            <p className="mt-2">
              {t("cursor.setup.evidence", { date: "2026-12-07" })}
            </p>
            <div className="mt-1 flex flex-wrap gap-3">
              {DOCS.map(({ label, url }) => (
                <button
                  type="button"
                  key={url}
                  className="inline-flex items-center gap-1 underline underline-offset-2"
                  onClick={() =>
                    void settingsApi
                      .openExternal(url)
                      .catch(() => setError(t("notifications.openLinkFailed")))
                  }
                >
                  {t(label)}
                  <ExternalLink className="size-3" aria-hidden="true" />
                </button>
              ))}
            </div>
          </details>
        </div>
        <DialogFooter>
          <Button variant="neutral" onClick={onClose}>
            {t("common.close")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
