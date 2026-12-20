import { CursorHelpError } from "@/components/cursor/CursorHelp";
import { useCursorConnectText } from "@/i18n/cursorConnect";
import { useRef, useState } from "react";
import { useForm } from "react-hook-form";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Form } from "@/components/ui/form";
import { fieldClass } from "@/components/ui/input";
import {
  cursorConnectionMode,
  cursorNativeEndpoints,
  cursorUpstreamProtocol,
  type CursorConnectionMode,
} from "@/lib/api/cursor";
import type { ProviderFormData } from "@/lib/schemas/provider";
import { cn } from "@/lib/utils";
import type { FetchedModel } from "@/lib/api/model-fetch";
import { BasicFormFields, REQUIRED_LABEL } from "./BasicFormFields";
import type { ProviderFormProps } from "./ProviderForm";
import {
  useCloudRelayEditor,
  useProviderModelFetch,
} from "./hooks/useCloudRelayEditor";
import { ApiKeySection, EndpointField, ModelInputWithFetch } from "./shared";

function isBaseUrl(value: string) {
  try {
    const url = new URL(value);
    return (
      ["https:", "http:"].includes(url.protocol) &&
      !url.username &&
      !url.password &&
      !url.search &&
      !url.hash
    );
  } catch {
    return false;
  }
}

export function CursorProviderForm({
  initialData,
  onSubmit,
  onCancel,
  onSubmittingChange,
  submitLabel,
  showButtons = true,
}: ProviderFormProps) {
  const { t } = useTranslation();
  const ui = useCursorConnectText();
  const cloudRelay = useCloudRelayEditor();
  const fetchProviderModels = useProviderModelFetch();
  const initialConfig = initialData?.settingsConfig;
  const [protocol, setProtocol] = useState(
    cursorUpstreamProtocol(initialConfig?.upstreamProtocol),
  );
  const [catalog, setCatalog] = useState<FetchedModel[]>([]);
  const [fetching, setFetching] = useState(false);
  const [catalogMessage, setCatalogMessage] = useState("");
  const [mode, setMode] = useState<CursorConnectionMode>(
    cursorConnectionMode(initialConfig?.connectionMode),
  );
  const [customBaseUrl, setCustomBaseUrl] = useState(
    mode === "openai-compatible" && typeof initialConfig?.baseUrl === "string"
      ? initialConfig.baseUrl
      : "",
  );
  const [model, setModel] = useState(
    typeof initialConfig?.model === "string" ? initialConfig.model : "",
  );
  const [apiKey, setApiKey] = useState("");
  const [error, setError] = useState("");
  const saving = useRef(false);
  const [busy, setBusy] = useState(false);
  const form = useForm<ProviderFormData>({
    defaultValues: {
      name: initialData?.name ?? "",
      notes: initialData?.notes ?? "",
      websiteUrl: initialData?.websiteUrl ?? "",
      icon: initialData?.icon,
      iconColor: initialData?.iconColor,
    },
  });
  const baseUrl =
    mode === "openai-compatible"
      ? customBaseUrl.trim()
      : cursorNativeEndpoints[mode];

  const fetchManagedCatalog = async () => {
    if (!cloudRelay || fetching) return;
    setFetching(true);
    setCatalogMessage("");
    try {
      const models = await fetchProviderModels(baseUrl, "");
      setCatalog(models);
      setCatalogMessage(
        models.length
          ? t("providerForm.fetchModelsSuccess", { count: models.length })
          : t("providerForm.fetchModelsEmpty"),
      );
    } catch (failure) {
      if (!(failure instanceof DOMException && failure.name === "AbortError"))
        setCatalogMessage(t("providerForm.fetchModelsFailed"));
    } finally {
      setFetching(false);
    }
  };

  const submit = form.handleSubmit(async (fields) => {
    if (saving.current) return;
    if (!fields.name.trim() || (cloudRelay && !model.trim())) {
      setError(t("cursor.fieldsRequired"));
      return;
    }
    if (!isBaseUrl(baseUrl)) {
      setError(t("cursor.invalidBaseUrl"));
      return;
    }
    saving.current = true;
    setBusy(true);
    onSubmittingChange?.(true);
    setError("");
    try {
      const values = {
        ...fields,
        name: fields.name.trim(),
        presetCategory: initialData?.category ?? ("custom" as const),
        meta: initialData?.meta,
        settingsConfig: JSON.stringify({
          connectionMode: mode,
          ...(mode === "openai-compatible"
            ? { upstreamProtocol: protocol }
            : {}),
          baseUrl,
          model: model.trim(),
          ...(initialConfig?.credentialRef
            ? { credentialRef: initialConfig.credentialRef }
            : {}),
          ...(Array.isArray(initialConfig?.credentialSlots)
            ? { credentialSlots: initialConfig.credentialSlots }
            : {}),
        }),
        ...(cloudRelay ? { nativeModelId: model.trim() } : {}),
      };
      if (cloudRelay) await onSubmit(values);
      else await onSubmit(values, apiKey.trim() || null);
      setApiKey("");
    } catch {
      setError(t("cursor.saveFailed"));
    } finally {
      saving.current = false;
      setBusy(false);
      onSubmittingChange?.(false);
    }
  });

  return (
    <Form {...form}>
      <form id="provider-form" onSubmit={submit} className="space-y-5">
        <BasicFormFields form={form} />
        <div className="space-y-2">
          <label
            htmlFor="cursor-mode"
            className="block text-caption font-medium text-fg-1"
          >
            {t("cursor.connectionMode")}
          </label>
          <select
            id="cursor-mode"
            className={cn(fieldClass, "h-control")}
            value={mode}
            disabled={Boolean(cloudRelay)}
            onChange={(e) => setMode(cursorConnectionMode(e.target.value))}
          >
            <option value="openai-compatible">{t("cursor.customChat")}</option>
            <option value="openai">OpenAI</option>
            <option value="anthropic">Anthropic</option>
            <option value="gemini">Google Gemini</option>
          </select>
        </div>
        {mode === "openai-compatible" && (
          <>
            <div className="space-y-2">
              <label
                htmlFor="cursor-protocol"
                className="block text-caption font-medium text-fg-1"
              >
                {t("cursor.upstreamProtocol")}
              </label>
              <select
                id="cursor-protocol"
                className={cn(fieldClass, "h-control")}
                value={protocol}
                disabled={Boolean(cloudRelay)}
                onChange={(event) =>
                  setProtocol(cursorUpstreamProtocol(event.target.value))
                }
              >
                <option value="chat_completions">
                  OpenAI Chat Completions
                </option>
                <option value="responses">OpenAI Responses</option>
              </select>
              {protocol === "responses" && (
                <p className="text-caption text-fg-2">
                  {t("cursor.setup.responsesGateway")}
                </p>
              )}
            </div>
            <EndpointField
              id="cursor-endpoint"
              label={t("cursor.baseUrl")}
              value={customBaseUrl}
              onChange={setCustomBaseUrl}
              placeholder="https://api.example.com/v1"
              showManageButton={false}
            />
          </>
        )}
        <ApiKeySection
          id="cursor-api-key"
          allowCopy={false}
          value={apiKey}
          onChange={setApiKey}
          shouldShowLink={false}
          websiteUrl=""
          placeholder={{
            official: "",
            thirdParty: t(
              initialConfig?.credentialRef
                ? "cursor.keepKey"
                : "cursor.draftKey",
            ),
          }}
        />
        <div className="space-y-2">
          <label
            htmlFor="cursor-model"
            className={cn(
              "block text-caption font-medium text-fg-1",
              cloudRelay && REQUIRED_LABEL,
            )}
          >
            {t("cursor.model")}
          </label>
          <ModelInputWithFetch
            id="cursor-model"
            value={model}
            onChange={setModel}
            fetchedModels={catalog}
            isLoading={fetching}
            onFetch={cloudRelay ? fetchManagedCatalog : undefined}
          />
          {catalogMessage && (
            <p role="status" className="text-caption text-fg-2">
              {catalogMessage}
            </p>
          )}
          <p className="text-caption text-fg-2">
            {cloudRelay || model.trim()
              ? t("cursor.unverifiedModel")
              : ui.discover}
          </p>
        </div>
        {error && (
          <CursorHelpError topic="setup" className="text-body text-danger-text">
            {error}
          </CursorHelpError>
        )}
        {showButtons && (
          <div className="flex justify-end gap-2">
            <Button type="button" variant="neutral" onClick={onCancel}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" variant="solid" disabled={busy}>
              {submitLabel}
            </Button>
          </div>
        )}
      </form>
    </Form>
  );
}
